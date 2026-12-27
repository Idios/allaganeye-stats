use crate::collector::{FilterTab, FrameObservation, ObservedRow, ScrollState, TextOcrProvider};
use crate::digit_templates::{BUILTIN_SCORECARD_TEMPLATES, BUILTIN_SCORECARD_WIDTHS};
use crate::digits::{parse_mm_ss, parse_score_ratio, DigitRecognizer, OcrWord};
use crate::icons::{classify_gc_from_rgb, normalize_home_world, IconMatcher};
use crate::layout::{
    detect_breakdown_modal, detect_breakdown_modal_on_screen_fallback, detect_result_window,
    detect_scrollbar_position, detect_table_rows, Rect, RowBand,
};
use crate::model::{GrandCompany, JobId, RuleId, TeamBreakdown, TeamScore, UiTheme};
use crate::theme::{detect_ui_theme, normalize_panel_to_dark_on_light};
use image::{imageops::FilterType, GrayImage, RgbImage};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedFrameMeta {
    pub window_rect: Rect,
    pub modal_rect: Option<Rect>,
    pub modal_theme: Option<UiTheme>,
    pub detected_row_bands: usize,
    pub parsed_rows: usize,
}

fn breakdown_checksum_ok(bd: &TeamBreakdown) -> bool {
    bd.pts_occupation + bd.pts_kills + bd.pts_objectives.unwrap_or(0) + bd.pts_ko_loss
        == bd.breakdown_total
}

fn ocr_breakdown_gray(
    gray_modal: &GrayImage,
    ocr: &dyn TextOcrProvider,
) -> HashMap<GrandCompany, TeamBreakdown> {
    let target_scale = (1600.0 / gray_modal.width().max(1) as f32).clamp(1.0, 3.0);
    let up_w = ((gray_modal.width() as f32) * target_scale)
        .round()
        .max(1.0) as u32;
    let up_h = ((gray_modal.height() as f32) * target_scale)
        .round()
        .max(1.0) as u32;
    // Use Triangle (bilinear) scaling to avoid CatmullRom ringing on thin digits.
    let m_up_raw = image::imageops::resize(gray_modal, up_w, up_h, FilterType::Triangle);
    // Add clean white margin so WinRT OCR never clips edge digits
    let pad = 24u32;
    let mut m_up = GrayImage::from_pixel(
        m_up_raw.width() + pad * 2,
        m_up_raw.height() + pad * 2,
        image::Luma([255]),
    );
    image::imageops::overlay(&mut m_up, &m_up_raw, pad as i64, pad as i64);
    if let Ok(mwords) = ocr.recognize_words(&m_up) {
        parse_breakdown_words_in_box(&mwords, m_up.width() as f32, m_up.height() as f32)
    } else {
        HashMap::new()
    }
}

fn ocr_breakdown_rect(
    rgb: &RgbImage,
    mrect: Rect,
    ocr: &dyn TextOcrProvider,
) -> (UiTheme, HashMap<GrandCompany, TeamBreakdown>) {
    let mcrop = image::imageops::crop_imm(rgb, mrect.x, mrect.y, mrect.w, mrect.h).to_image();
    let theme = detect_ui_theme(&mcrop);
    let invert = matches!(theme, UiTheme::Dark | UiTheme::Classic | UiTheme::ClearBlue);
    // Pass 1: preserve smooth anti-aliasing with plain polarity inversion (avoids 2–95% clipping).
    let mut plain_gray = GrayImage::new(mcrop.width(), mcrop.height());
    for (x, y, p) in mcrop.enumerate_pixels() {
        let l = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
        let v = if invert { 255u8.saturating_sub(l) } else { l };
        plain_gray.put_pixel(x, y, image::Luma([v]));
    }
    let mut parsed_bd = ocr_breakdown_gray(&plain_gray, ocr);

    // Pass 2: contrast-stretched fallback for high-transparency/washed-out modals.
    let all_three_ok = GrandCompany::ALL
        .iter()
        .all(|gc| parsed_bd.get(gc).is_some_and(breakdown_checksum_ok));
    if !all_three_ok {
        let (_, stretched_gray) = normalize_panel_to_dark_on_light(&mcrop);
        let fallback_bd = ocr_breakdown_gray(&stretched_gray, ocr);
        for (gc, bd) in fallback_bd {
            let take_fallback = match parsed_bd.get(&gc) {
                None => true,
                Some(existing) => breakdown_checksum_ok(&bd) && !breakdown_checksum_ok(existing),
            };
            if take_fallback {
                parsed_bd.insert(gc, bd);
            }
        }
    }
    (theme, parsed_bd)
}

/// Parse a complete live FF14 Frontline result frame into a `FrameObservation`.
/// Combines pure-Rust layout/scrollbar/GC/digit-NCC with `TextOcrProvider` for
/// header scores, elapsed time, in-memory character+world strip, and breakdown modal.
pub fn parse_result_frame(
    rgb: &RgbImage,
    ocr: &dyn TextOcrProvider,
    digits: &DigitRecognizer,
) -> Option<(FrameObservation, ParsedFrameMeta)> {
    let win = detect_result_window(rgb)?;
    let bands = detect_table_rows(rgb, win);
    let mut modal_rect = detect_breakdown_modal(rgb, win);
    let gray = image::imageops::colorops::grayscale(rgb);
    let scale = (win.w as f32 / 760.0).clamp(0.5, 4.0);

    // 1. Parse top header: 3 GC scorecards (`SCORE/MAX`, pure Rust) + elapsed time (`MM:SS`)
    let (mut team_cards, score_max_opt, parsed_card_count) = parse_score_cards(&gray, win);
    let duration_sec = parse_elapsed_time(&gray, win, digits, ocr);

    // 2. Parse optional `内訳項目` modal across all 4 UI themes
    let mut modal_theme = None;
    let mut team_breakdowns = None;
    if let Some(mrect) = modal_rect {
        let (theme, parsed_bd) = ocr_breakdown_rect(rgb, mrect, ocr);
        modal_theme = Some(theme);
        if !parsed_bd.is_empty() {
            team_breakdowns = Some(parsed_bd);
        }
    }

    let ok_bd_count = team_breakdowns.as_ref().map_or(0, |b| {
        b.values().filter(|bd| breakdown_checksum_ok(bd)).count()
    });
    if ok_bd_count < 2 {
        if let Some(fb_rect) = detect_breakdown_modal_on_screen_fallback(rgb, win) {
            let (fb_theme, fb_bd) = ocr_breakdown_rect(rgb, fb_rect, ocr);
            let fb_ok_count = fb_bd
                .values()
                .filter(|bd| breakdown_checksum_ok(bd))
                .count();
            let card_matches_ok = if team_cards.len() >= 2 {
                let matched = fb_bd
                    .iter()
                    .filter(|(gc, bd)| {
                        breakdown_checksum_ok(bd)
                            && team_cards
                                .iter()
                                .any(|c| c.gc == **gc && c.score as i32 == bd.breakdown_total)
                    })
                    .count();
                matched >= 2
            } else {
                true
            };
            if fb_ok_count >= 2 && card_matches_ok {
                modal_rect = Some(fb_rect);
                modal_theme = Some(fb_theme);
                team_breakdowns = Some(fb_bd);
            }
        }
    }

    // 3. Parse table data rows: parse every band and let numeric column validation filter out
    // the Japanese text header automatically so Row 0 (pinned self) is never skipped if header shifts.
    let data_bands: &[RowBand] = &bands;
    let mut row_numeric_tokens: Vec<Vec<(String, f32)>> = Vec::with_capacity(data_bands.len());
    let num_x0 = (win.x + (win.w as f32 * 0.37) as u32).min(gray.width().saturating_sub(2));
    // Stop cleanly before the right scrollbar track (~0.982) while capturing 7th-column digits (`0`, `4`, `0:48`).
    let num_x1 = (win.x + (win.w as f32 * 0.978) as u32).min(gray.width());
    let min_gap = (7.2 * scale).round().max(6.0) as usize;

    let mut max_num_cols = 0usize;
    let mut saw_colon_in_last_col = false;
    for band in data_bands {
        if band.occluded || num_x1 <= num_x0 {
            row_numeric_tokens.push(Vec::new());
            continue;
        }
        let spans = split_numeric_tokens(&gray, num_x0, num_x1, band.y, band.h, min_gap);
        let mut parsed_toks = Vec::with_capacity(spans.len());
        for (tx, tw) in spans {
            let cell = Rect {
                x: tx.saturating_sub(2),
                y: band.y,
                w: (tw + 4).min(gray.width().saturating_sub(tx.saturating_sub(2))),
                h: band.h,
            };
            let (s, conf) = digits.recognize_cell(&gray, cell);
            if !s.is_empty() {
                parsed_toks.push((s, conf));
            }
        }
        if parsed_toks.len() >= 6 && parsed_toks.len() <= 7 {
            max_num_cols = max_num_cols.max(parsed_toks.len());
            if parsed_toks.len() == 7 && parsed_toks[6].0.contains(':') {
                saw_colon_in_last_col = true;
            }
        }
        row_numeric_tokens.push(parsed_toks);
    }

    // Determine RuleId from score_max + column count + colon presence
    let score_max = score_max_opt.unwrap_or(1400);
    let rule_id = if score_max == 1400 && saw_colon_in_last_col {
        RuleId::Naadam
    } else {
        RuleId::from_score_max_and_columns(score_max, if max_num_cols >= 7 { 10 } else { 9 })
            .unwrap_or(RuleId::Triumph)
    };

    // Ensure team_cards have consistent score_max
    for card in &mut team_cards {
        card.score_max = rule_id.score_max();
    }

    // 4. OCR character name + home world strip in ONE batched call
    let mut name_world_per_row: Vec<(String, String)> =
        vec![(String::new(), String::new()); data_bands.len()];
    if let (Some(first_b), Some(last_b)) = (data_bands.first(), data_bands.last()) {
        let strip_x = (win.x + (win.w as f32 * 0.068) as u32).min(gray.width().saturating_sub(4));
        let strip_w = ((win.w as f32 * 0.315) as u32).min(gray.width().saturating_sub(strip_x));
        let strip_y = first_b.y.saturating_sub(2);
        let strip_h = (last_b.y + last_b.h + 2)
            .saturating_sub(strip_y)
            .min(gray.height().saturating_sub(strip_y));
        if strip_w >= 40 && strip_h >= 12 {
            let strip =
                image::imageops::crop_imm(&gray, strip_x, strip_y, strip_w, strip_h).to_image();
            let up = image::imageops::resize(
                &strip,
                (strip.width() as f32 * 1.5).round() as u32,
                (strip.height() as f32 * 1.5).round() as u32,
                FilterType::CatmullRom,
            );
            if let Ok(words) = ocr.recognize_words(&up) {
                let world_split_x = up.width() as f32 * 0.56;
                let mut row_name_parts: Vec<Vec<(f32, String)>> =
                    vec![Vec::new(); data_bands.len()];
                let mut row_world_parts: Vec<Vec<(f32, String)>> =
                    vec![Vec::new(); data_bands.len()];
                for w in words {
                    let cy = strip_y as f32 + (w.y + w.h * 0.5) / 1.5;
                    if let Some((idx, _)) =
                        data_bands.iter().enumerate().min_by(|(_, a), (_, b)| {
                            let da = ((a.y as f32 + a.h as f32 * 0.5) - cy).abs();
                            let db = ((b.y as f32 + b.h as f32 * 0.5) - cy).abs();
                            da.total_cmp(&db)
                        })
                    {
                        let band = data_bands[idx];
                        let dist = ((band.y as f32 + band.h as f32 * 0.5) - cy).abs();
                        if dist <= band.h as f32 * 0.85 {
                            if w.x + w.w * 0.5 >= world_split_x {
                                row_world_parts[idx].push((w.x, w.text));
                            } else {
                                row_name_parts[idx].push((w.x, w.text));
                            }
                        }
                    }
                }
                for idx in 0..data_bands.len() {
                    row_name_parts[idx].sort_by(|a, b| a.0.total_cmp(&b.0));
                    row_world_parts[idx].sort_by(|a, b| a.0.total_cmp(&b.0));
                    let name = row_name_parts[idx]
                        .iter()
                        .map(|(_, s)| s.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let world_raw = row_world_parts[idx]
                        .iter()
                        .map(|(_, s)| s.as_str())
                        .collect::<Vec<_>>()
                        .join("");
                    name_world_per_row[idx] = (name, normalize_home_world(&world_raw));
                }
            }
        }
    }

    // 5. Assemble ObservedRow entries (with built-in 21-job icon recognition)
    let job_matcher = IconMatcher::builtin();
    let mut rows = Vec::new();
    let mut own_gc = GrandCompany::Maelstrom;
    for (idx, band) in data_bands.iter().enumerate() {
        if band.occluded {
            continue;
        }
        let toks = &row_numeric_tokens[idx];
        let Some(parsed_nums) = map_numeric_tokens(rule_id, toks) else {
            continue;
        };
        let is_first_data_row = rows.is_empty();
        let gc = sample_row_gc(rgb, win, *band).unwrap_or(own_gc);
        if is_first_data_row {
            own_gc = gc;
        }
        let job_id = recognize_row_job(rgb, win, *band, &job_matcher);
        let (char_name, home_world) = &name_world_per_row[idx];
        rows.push(ObservedRow {
            is_pinned_self_row: is_first_data_row,
            character_name: char_name.clone(),
            home_world: home_world.clone(),
            gc,
            alliance: None,
            job_id,
            kills: parsed_nums.kills,
            deaths: parsed_nums.deaths,
            assists: parsed_nums.assists,
            damage_to_players: parsed_nums.damage_to_players,
            damage_to_objects: parsed_nums.damage_to_objects,
            damage_taken: parsed_nums.damage_taken,
            healing: parsed_nums.healing,
            occupations: parsed_nums.occupations,
            hold_time_sec: parsed_nums.hold_time_sec,
            confidence: parsed_nums.min_conf,
            occluded: false,
        });
    }

    // Hard false-positive gate: require real player rows (or verified breakdown modal plus card/row)
    // so terrain/UI noise can never produce empty 0-participant matches from bogus scorecards.
    let valid_rows = rows
        .iter()
        .filter(|r| !r.occluded && r.confidence >= 0.55)
        .count();
    let has_valid_breakdown = team_breakdowns.as_ref().is_some_and(|b| b.len() >= 2);
    let has_result_evidence = (valid_rows >= 1 && (parsed_card_count >= 2 || valid_rows >= 3))
        || (has_valid_breakdown && (parsed_card_count >= 1 || valid_rows >= 1));
    if !has_result_evidence {
        return None;
    }

    // 6. Scrollbar reading (dynamically anchored between detected up/down arrows)
    let sb_rect = detect_scrollbar_track_rect(&gray, win);
    let scroll = detect_scrollbar_position(&gray, sb_rect).map(|r| ScrollState {
        tab: FilterTab::All,
        sort_signature: 1,
        position: r.position,
        thumb_ratio: r.thumb_ratio,
    });

    let meta = ParsedFrameMeta {
        window_rect: win,
        modal_rect,
        modal_theme,
        detected_row_bands: bands.len(),
        parsed_rows: rows.len(),
    };

    let obs = FrameObservation {
        rule_id,
        own_gc,
        duration_sec,
        team_cards,
        team_breakdowns,
        scroll,
        rows,
    };

    Some((obs, meta))
}

struct ParsedRowNumbers {
    kills: u32,
    deaths: u32,
    assists: u32,
    damage_to_players: u64,
    damage_to_objects: Option<u64>,
    damage_taken: u64,
    healing: u64,
    occupations: Option<u32>,
    hold_time_sec: Option<u32>,
    min_conf: f32,
}

fn map_numeric_tokens(rule: RuleId, toks: &[(String, f32)]) -> Option<ParsedRowNumbers> {
    let min_conf = toks.iter().map(|(_, c)| *c).fold(1.0f32, f32::min);
    let parse_u32 = |s: &str| s.parse::<u32>().ok();
    let parse_u64 = |s: &str| s.parse::<u64>().ok();

    let parsed = match rule {
        RuleId::Triumph if toks.len() == 6 => Some(ParsedRowNumbers {
            kills: parse_u32(&toks[0].0)?,
            deaths: parse_u32(&toks[1].0)?,
            assists: parse_u32(&toks[2].0)?,
            damage_to_players: parse_u64(&toks[3].0)?,
            damage_to_objects: None,
            damage_taken: parse_u64(&toks[4].0)?,
            healing: parse_u64(&toks[5].0)?,
            occupations: None,
            hold_time_sec: None,
            min_conf,
        }),
        RuleId::Secure | RuleId::Seize if toks.len() == 7 => Some(ParsedRowNumbers {
            kills: parse_u32(&toks[0].0)?,
            deaths: parse_u32(&toks[1].0)?,
            assists: parse_u32(&toks[2].0)?,
            damage_to_players: parse_u64(&toks[3].0)?,
            damage_to_objects: None,
            damage_taken: parse_u64(&toks[4].0)?,
            healing: parse_u64(&toks[5].0)?,
            occupations: Some(parse_u32(&toks[6].0)?),
            hold_time_sec: None,
            min_conf,
        }),
        RuleId::Shatter if toks.len() == 7 => Some(ParsedRowNumbers {
            kills: parse_u32(&toks[0].0)?,
            deaths: parse_u32(&toks[1].0)?,
            assists: parse_u32(&toks[2].0)?,
            damage_to_players: parse_u64(&toks[3].0)?,
            damage_to_objects: Some(parse_u64(&toks[4].0)?),
            damage_taken: parse_u64(&toks[5].0)?,
            healing: parse_u64(&toks[6].0)?,
            occupations: None,
            hold_time_sec: None,
            min_conf,
        }),
        RuleId::Naadam if toks.len() == 7 => Some(ParsedRowNumbers {
            kills: parse_u32(&toks[0].0)?,
            deaths: parse_u32(&toks[1].0)?,
            assists: parse_u32(&toks[2].0)?,
            damage_to_players: parse_u64(&toks[3].0)?,
            damage_to_objects: None,
            damage_taken: parse_u64(&toks[4].0)?,
            healing: parse_u64(&toks[5].0)?,
            occupations: None,
            hold_time_sec: Some(parse_mm_ss(&toks[6].0)?),
            min_conf,
        }),
        _ => None,
    }?;

    // Reject physically impossible numeric hallucinations from non-result frames.
    if parsed.kills <= 80
        && parsed.deaths <= 60
        && parsed.assists <= 200
        && parsed.damage_to_players <= 20_000_000
        && parsed.damage_to_objects.unwrap_or(0) <= 20_000_000
        && parsed.damage_taken <= 20_000_000
        && parsed.healing <= 20_000_000
    {
        Some(parsed)
    } else {
        None
    }
}

fn split_numeric_tokens(
    gray: &GrayImage,
    x0: u32,
    x1: u32,
    ry: u32,
    rh: u32,
    min_gap: usize,
) -> Vec<(u32, u32)> {
    let w = (x1 - x0) as usize;
    let y1 = (ry + rh).min(gray.height());
    let mut vals = Vec::new();
    for y in (ry..y1).step_by(2) {
        for dx in (0..w).step_by(4) {
            vals.push(gray.get_pixel(x0 + dx as u32, y)[0]);
        }
    }
    vals.sort_unstable();
    let bg = if vals.is_empty() {
        215u8
    } else {
        vals[(vals.len() * 85) / 100]
    };
    let thresh = bg.saturating_sub(65).max(120);

    let mut col = vec![0u32; w];
    for (dx, slot) in col.iter_mut().enumerate() {
        for y in ry..y1 {
            if gray.get_pixel(x0 + dx as u32, y)[0] < thresh {
                *slot += 1;
            }
        }
    }
    let mut out = Vec::new();
    let mut ts = None;
    let mut blank = 0usize;
    for (dx, &c) in col.iter().enumerate() {
        if c > 0 {
            if ts.is_none() {
                ts = Some(dx);
            }
            blank = 0;
        } else if ts.is_some() {
            blank += 1;
            if blank >= min_gap {
                let s = ts.unwrap();
                out.push((x0 + s as u32, (dx - blank + 1 - s) as u32));
                ts = None;
            }
        }
    }
    if let Some(s) = ts {
        out.push((x0 + s as u32, (w - s) as u32));
    }
    out
}

fn sample_row_gc(rgb: &RgbImage, win: Rect, band: RowBand) -> Option<GrandCompany> {
    let (iw, ih) = rgb.dimensions();
    let x0 = (win.x + (win.w as f32 * 0.040) as u32).min(iw);
    let x1 = (win.x + (win.w as f32 * 0.075) as u32).min(iw);
    let y0 = band.y.min(ih);
    let y1 = (band.y + band.h).min(ih);
    let mut counts = [0u32; 3];
    for y in y0..y1 {
        for x in x0..x1 {
            let p = rgb.get_pixel(x, y);
            if let Some(gc) = classify_gc_from_rgb(p[0], p[1], p[2]) {
                match gc {
                    GrandCompany::Maelstrom => counts[0] += 1,
                    GrandCompany::Adder => counts[1] += 1,
                    GrandCompany::Flames => counts[2] += 1,
                }
            }
        }
    }
    let (best_idx, &best_cnt) = counts.iter().enumerate().max_by_key(|(_, &c)| c)?;
    if best_cnt >= 6 {
        Some(GrandCompany::ALL[best_idx])
    } else {
        None
    }
}

/// Locate the square job icon box to the left of the GC alliance badge and classify via `IconMatcher`.
fn recognize_row_job(rgb: &RgbImage, win: Rect, band: RowBand, matcher: &IconMatcher) -> JobId {
    let (iw, ih) = rgb.dimensions();
    let expected = ((win.w as f32 * 0.0295).round() as u32).max(14);
    let cy = band.y + band.h / 2;
    // Stay inside row pitch (~1.18 * expected) so adjacent row icons do not bridge together.
    let half = ((expected as f32 * 0.62).round() as u32).max(10);
    let sy0 = cy.saturating_sub(half);
    let sy1 = (cy + half).min(ih);
    let sx0 = (win.x as i32 - (win.w as f32 * 0.015).round() as i32).max(0) as u32;
    let sx1 = (win.x + (win.w as f32 * 0.043).round() as u32).min(iw);

    if sx1 > sx0 + expected && sy1 > sy0 + expected {
        let sw = (sx1 - sx0) as usize;
        let sh = (sy1 - sy0) as usize;
        let mut non_bg = vec![false; sw * sh];
        for dy in 0..sh {
            for dx in 0..sw {
                let p = rgb.get_pixel(sx0 + dx as u32, sy0 + dy as u32);
                let l = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
                // Exclude warm parchment (~215-235) and pale-orange self highlight (~210).
                if l < 165 {
                    non_bg[dy * sw + dx] = true;
                }
            }
        }
        let min_col = (expected as f32 * 0.45) as usize;
        let mut col_ok = vec![false; sw];
        for dx in 0..sw {
            let mut cnt = 0usize;
            for dy in 0..sh {
                if non_bg[dy * sw + dx] {
                    cnt += 1;
                }
            }
            col_ok[dx] = cnt >= min_col;
        }
        // Find contiguous horizontal groups (bridging 1-2px gaps) matching icon width.
        let mut gx = 0usize;
        while gx < sw {
            if !col_ok[gx] {
                gx += 1;
                continue;
            }
            let start = gx;
            let mut end = gx;
            let mut gap = 0usize;
            gx += 1;
            while gx < sw {
                if col_ok[gx] {
                    end = gx;
                    gap = 0;
                } else {
                    gap += 1;
                    if gap > 2 {
                        break;
                    }
                }
                gx += 1;
            }
            let cw = end - start + 1;
            if (cw as f32) >= expected as f32 * 0.72 && (cw as f32) <= expected as f32 * 1.30 {
                let min_row = (cw as f32 * 0.45) as usize;
                let mut row_ok = vec![false; sh];
                for dy in 0..sh {
                    let mut cnt = 0usize;
                    for dx in start..=end {
                        if non_bg[dy * sw + dx] {
                            cnt += 1;
                        }
                    }
                    row_ok[dy] = cnt >= min_row;
                }
                // Pick the contiguous vertical run closest to the band center.
                let target_y = cy.saturating_sub(sy0) as f32;
                let min_run_h = (expected as f32 * 0.55) as usize;
                let mut best_run: Option<(f32, usize, usize)> = None;
                let mut ry = 0usize;
                while ry < sh {
                    if !row_ok[ry] {
                        ry += 1;
                        continue;
                    }
                    let rs = ry;
                    let mut re = ry;
                    let mut rgap = 0usize;
                    ry += 1;
                    while ry < sh {
                        if row_ok[ry] {
                            re = ry;
                            rgap = 0;
                        } else {
                            rgap += 1;
                            if rgap > 1 {
                                break;
                            }
                        }
                        ry += 1;
                    }
                    if re - rs + 1 >= min_run_h {
                        let mid = (rs + re) as f32 * 0.5;
                        let dist = (mid - target_y).abs();
                        if best_run.is_none_or(|(bd, _, _)| dist < bd) {
                            best_run = Some((dist, rs, re));
                        }
                    }
                }
                if let Some((_, gy0, gy1)) = best_run {
                    let gh = gy1 - gy0 + 1;
                    if (gh as f32) >= expected as f32 * 0.62 && (cw as f32 / gh as f32) <= 1.45 {
                        let cx0 = sx0 + start as u32;
                        let cy0 = sy0 + gy0 as u32;
                        let sq_h = (cw as u32).min(ih.saturating_sub(cy0));
                        let mut best_job = JobId::Unknown;
                        let mut best_score = -1.0f32;
                        // Test both tight box and canonical square (restoring bright bottom gold bevel).
                        for cand_h in [gh as u32, sq_h] {
                            if cx0 + cw as u32 <= iw && cy0 + cand_h <= ih {
                                let crop =
                                    image::imageops::crop_imm(rgb, cx0, cy0, cw as u32, cand_h)
                                        .to_image();
                                let (job, sc) = matcher.match_job(&crop);
                                if job != JobId::Unknown && sc > best_score {
                                    best_score = sc;
                                    best_job = job;
                                }
                            }
                        }
                        if best_job != JobId::Unknown {
                            return best_job;
                        }
                    }
                }
            }
        }
    }

    // Fallback to canonical column anchor (`win.x + 0.006 * win.w`) with shift search
    // (handles partially viewport-clipped bottom rows and subpixel scaling shifts).
    let base_x = win.x as i32 + (win.w as f32 * 0.006).round() as i32;
    let base_y = cy as i32 - (expected / 2) as i32;
    let step_px = (win.w as f32 / 760.0).round().max(1.0) as i32;
    let mut best_job = JobId::Unknown;
    let mut best_score = 0.0f32;
    for dy_s in [-3i32, -2, -1, 0, 1, 2, 3] {
        for dx_s in [-3i32, -2, -1, 0, 1, 2, 3] {
            let fx = (base_x + dx_s * step_px).clamp(0, iw.saturating_sub(expected) as i32) as u32;
            let fy = (base_y + dy_s * step_px).clamp(0, ih.saturating_sub(expected) as i32) as u32;
            if fx + expected <= iw && fy + expected <= ih {
                let crop = image::imageops::crop_imm(rgb, fx, fy, expected, expected).to_image();
                let (job, sc) = matcher.match_job(&crop);
                if job != JobId::Unknown && sc > best_score {
                    best_score = sc;
                    best_job = job;
                }
            }
        }
    }
    best_job
}

struct PrecomputedTopHat {
    x0: u32,
    y0: u32,
    w: usize,
    h: usize,
    buf: Vec<u8>,
}

impl PrecomputedTopHat {
    /// Separable 2-pass 1D max-filter producing bit-identical `(lmax - v).max(0)` values
    /// to a `(2*rad+1)^2` 2D box dilation in `O(W * H * rad)` time.
    fn new(gray: &GrayImage, roi: Rect, rad: i32) -> Self {
        let (iw, ih) = gray.dimensions();
        let x0 = roi.x.min(iw);
        let y0 = roi.y.min(ih);
        let x1 = (roi.x + roi.w).min(iw);
        let y1 = (roi.y + roi.h).min(ih);
        let w = x1.saturating_sub(x0) as usize;
        let h = y1.saturating_sub(y0) as usize;
        if w == 0 || h == 0 {
            return Self {
                x0,
                y0,
                w: 0,
                h: 0,
                buf: Vec::new(),
            };
        }

        let r_u = rad.max(0) as u32;
        let y0_pad = y0.saturating_sub(r_u);
        let y1_pad = (y1 + r_u).min(ih);
        let h_pad = (y1_pad - y0_pad) as usize;
        let mut hmax = vec![0u8; w * h_pad];

        for dy in 0..h_pad {
            let py = y0_pad + dy as u32;
            let row_off = dy * w;
            for dx in 0..w {
                let px = x0 + dx as u32;
                let lx0 = px.saturating_sub(r_u);
                let lx1 = (px + r_u).min(iw - 1);
                let mut m = 0u8;
                for nx in lx0..=lx1 {
                    let pv = gray.get_pixel(nx, py)[0];
                    if pv > m {
                        m = pv;
                    }
                }
                hmax[row_off + dx] = m;
            }
        }

        let mut buf = vec![0u8; w * h];
        for dy in 0..h {
            let py = y0 + dy as u32;
            let ly0 = py.saturating_sub(r_u) - y0_pad;
            let ly1 = (py + r_u).min(ih - 1) - y0_pad;
            let out_off = dy * w;
            for dx in 0..w {
                let mut lmax = 0u8;
                for ry in ly0..=ly1 {
                    let hv = hmax[ry as usize * w + dx];
                    if hv > lmax {
                        lmax = hv;
                    }
                }
                let v = gray.get_pixel(x0 + dx as u32, py)[0];
                buf[out_off + dx] = lmax.saturating_sub(v);
            }
        }

        Self { x0, y0, w, h, buf }
    }

    #[inline]
    fn get(&self, x: u32, y: u32) -> f32 {
        if self.w == 0 || self.h == 0 {
            return 0.0;
        }
        let cx = x.clamp(self.x0, self.x0 + self.w as u32 - 1) - self.x0;
        let cy = y.clamp(self.y0, self.y0 + self.h as u32 - 1) - self.y0;
        self.buf[cy as usize * self.w + cx as usize] as f32
    }

    fn sample_vec(&self, r: Rect) -> Vec<f32> {
        let tw = DigitRecognizer::TW;
        let th = DigitRecognizer::TH;
        let mut vec = vec![0.0f32; (tw * th) as usize];
        if self.w == 0 || self.h == 0 {
            return vec;
        }
        let gw = r.w.max(1) as f32;
        let gh = r.h.max(1) as f32;
        let max_x = (self.x0 + self.w as u32 - 1) as f32;
        let max_y = (self.y0 + self.h as u32 - 1) as f32;
        let min_x = self.x0 as f32;
        let min_y = self.y0 as f32;

        for ty in 0..th {
            let sy = r.y as f32 + (ty as f32 + 0.5) * gh / th as f32 - 0.5;
            let y0 = sy.floor().clamp(min_y, max_y) as u32;
            let y1 = (y0 + 1).min(self.y0 + self.h as u32 - 1);
            let fy = (sy - y0 as f32).clamp(0.0, 1.0);
            for tx in 0..tw {
                let sx = r.x as f32 + (tx as f32 + 0.5) * gw / tw as f32 - 0.5;
                let x0 = sx.floor().clamp(min_x, max_x) as u32;
                let x1 = (x0 + 1).min(self.x0 + self.w as u32 - 1);
                let fx = (sx - x0 as f32).clamp(0.0, 1.0);
                let p00 = self.get(x0, y0);
                let p10 = self.get(x1, y0);
                let p01 = self.get(x0, y1);
                let p11 = self.get(x1, y1);
                vec[(ty * tw + tx) as usize] =
                    (p00 * (1.0 - fx) + p10 * fx) * (1.0 - fy) + (p01 * (1.0 - fx) + p11 * fx) * fy;
            }
        }
        let mean = vec.iter().sum::<f32>() / vec.len() as f32;
        let mut n2 = 0.0f32;
        for v in &mut vec {
            *v -= mean;
            n2 += *v * *v;
        }
        let n = n2.sqrt().max(1e-6);
        for v in &mut vec {
            *v /= n;
        }
        vec
    }
}

fn segment_scorecard_cc(
    gray: &GrayImage,
    tophat: &PrecomputedTopHat,
    cell: Rect,
    scale: f32,
) -> Vec<Rect> {
    let (iw, ih) = gray.dimensions();
    let x1 = (cell.x + cell.w).min(iw);
    let y1 = (cell.y + cell.h).min(ih);
    if x1 <= cell.x || y1 <= cell.y {
        return Vec::new();
    }
    let rw = (x1 - cell.x) as usize;
    let rh = (y1 - cell.y) as usize;

    let mut card_vals = Vec::with_capacity((rw * rh) / 4 + 1);
    for dy in (0..rh).step_by(2) {
        for dx in (0..rw).step_by(2) {
            card_vals.push(gray.get_pixel(cell.x + dx as u32, cell.y + dy as u32)[0]);
        }
    }
    card_vals.sort_unstable();
    let card_bg = if card_vals.is_empty() {
        215i32
    } else {
        card_vals[(card_vals.len() * 90) / 100] as i32
    };
    // On SDR parchment (bg~215) this equals 165; on HDR-brightened frames (bg~235+) it adapts upward.
    let card_v_max = (card_bg - 50).clamp(160, 195);

    let mut ink = vec![false; rw * rh];
    for dy in 0..rh {
        let py = cell.y + dy as u32;
        for dx in 0..rw {
            let px = cell.x + dx as u32;
            let v = gray.get_pixel(px, py)[0] as i32;
            if v < card_v_max && tophat.get(px, py) >= 28.0 {
                ink[dy * rw + dx] = true;
            }
        }
    }

    let mut visited = vec![false; rw * rh];
    let mut comps: Vec<Rect> = Vec::new();
    let min_h = (6.0 * scale).round().max(6.0) as u32;
    let max_h = (22.0 * scale).round().max(18.0) as u32;
    let single_max_w = (14.5 * scale).round().max(13.0) as u32;

    for sy in 0..rh {
        for sx in 0..rw {
            if !ink[sy * rw + sx] || visited[sy * rw + sx] {
                continue;
            }
            let mut q = VecDeque::new();
            q.push_back((sx, sy));
            visited[sy * rw + sx] = true;
            let (mut x0, mut x1b, mut y0, mut y1b) = (sx, sx, sy, sy);
            let mut px_cnt = 0usize;
            while let Some((cx, cy)) = q.pop_front() {
                px_cnt += 1;
                x0 = x0.min(cx);
                x1b = x1b.max(cx);
                y0 = y0.min(cy);
                y1b = y1b.max(cy);
                for oy in -1i32..=1 {
                    for ox in -1i32..=1 {
                        if ox == 0 && oy == 0 {
                            continue;
                        }
                        let nx = cx as i32 + ox;
                        let ny = cy as i32 + oy;
                        if nx >= 0 && nx < rw as i32 && ny >= 0 && ny < rh as i32 {
                            let (nxu, nyu) = (nx as usize, ny as usize);
                            if ink[nyu * rw + nxu] && !visited[nyu * rw + nxu] {
                                visited[nyu * rw + nxu] = true;
                                q.push_back((nxu, nyu));
                            }
                        }
                    }
                }
            }
            let bw = (x1b - x0 + 1) as u32;
            let bh = (y1b - y0 + 1) as u32;
            let cy_rel = (y0 + y1b) as f32 * 0.5 / rh as f32;
            if px_cnt >= 6
                && bw >= 2
                && bh >= min_h
                && bh <= max_h
                && (0.18..=0.84).contains(&cy_rel)
            {
                if bw <= single_max_w {
                    comps.push(Rect {
                        x: cell.x + x0 as u32,
                        y: cell.y + y0 as u32,
                        w: bw,
                        h: bh,
                    });
                } else if bw <= single_max_w * 4 {
                    let avg_glyph_w = (9.2 * scale).max(7.5);
                    let pieces = (bw as f32 / avg_glyph_w).round().max(2.0) as u32;
                    let step = bw as f32 / pieces as f32;
                    for p in 0..pieces {
                        let px0 = x0 as u32 + (p as f32 * step).floor() as u32;
                        let px1 =
                            x0 as u32 + (((p + 1) as f32) * step).ceil().min(bw as f32) as u32;
                        if px1 > px0 + 2 {
                            let mut st = y1b;
                            let mut sb = y0;
                            for yy in y0..=y1b {
                                for xx in (px0 as usize)..(px1 as usize).min(rw) {
                                    if ink[yy * rw + xx] {
                                        st = st.min(yy);
                                        sb = sb.max(yy);
                                    }
                                }
                            }
                            if sb >= st && (sb - st + 1) as u32 >= min_h {
                                comps.push(Rect {
                                    x: cell.x + px0,
                                    y: cell.y + st as u32,
                                    w: px1 - px0,
                                    h: (sb - st + 1) as u32,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    comps.sort_by_key(|r| r.x * 2 + r.w);

    let mut merged: Vec<Rect> = Vec::with_capacity(comps.len());
    for c in comps {
        if let Some(last) = merged.last_mut() {
            let ox0 = last.x.max(c.x);
            let ox1 = (last.x + last.w).min(c.x + c.w);
            let overlap = ox1.saturating_sub(ox0);
            let min_w = last.w.min(c.w).max(1);
            let comb_w = (last.x + last.w).max(c.x + c.w) - last.x.min(c.x);
            if overlap * 100 >= min_w * 45 && comb_w <= single_max_w {
                let nx0 = last.x.min(c.x);
                let ny0 = last.y.min(c.y);
                let nx1 = (last.x + last.w).max(c.x + c.w);
                let ny1 = (last.y + last.h).max(c.y + c.h);
                *last = Rect {
                    x: nx0,
                    y: ny0,
                    w: nx1 - nx0,
                    h: ny1 - ny0,
                };
                continue;
            }
        }
        merged.push(c);
    }
    let comps = merged;

    if comps.is_empty() {
        return comps;
    }
    let max_gap = (13.0 * scale).round().max(10.0) as u32;
    let mut keep_start = 0usize;
    for i in (1..comps.len()).rev() {
        let prev_r = comps[i - 1].x + comps[i - 1].w;
        if comps[i].x.saturating_sub(prev_r) > max_gap {
            keep_start = i;
            break;
        }
    }
    comps[keep_start..].to_vec()
}

fn classify_scorecard_box(
    tophat: &PrecomputedTopHat,
    b: Rect,
    line_y: u32,
    line_h: u32,
    min_ncc: f32,
) -> Option<char> {
    let mut best_c = '?';
    let mut best_s = -1.0f32;
    for dx in [-1i32, 0, 1] {
        for dy in [-1i32, 0, 1] {
            let v = tophat.sample_vec(Rect {
                x: (b.x as i32 + dx).max(0) as u32,
                y: (line_y as i32 + dy).max(0) as u32,
                w: b.w,
                h: line_h,
            });
            for (tc, tv) in BUILTIN_SCORECARD_TEMPLATES {
                if *tc == '/' {
                    continue;
                }
                let sc: f32 = v.iter().zip(tv.iter()).map(|(a, b)| a * b).sum();
                if sc > best_s {
                    best_s = sc;
                    best_c = *tc;
                }
            }
        }
    }
    if best_s >= min_ncc {
        Some(best_c)
    } else {
        None
    }
}

fn read_scorecard_left_of_slash(
    tophat: &PrecomputedTopHat,
    sb: Rect,
    scale: f32,
    cap: u32,
) -> String {
    let line_y = sb.y.saturating_sub(1);
    let line_h = sb.h + (2.5 * scale).round() as u32;
    let mut cursor_right = sb.x as f32 + 1.5 * scale;
    let mut rev_digits: Vec<char> = Vec::new();
    let max_slots = if cap < 1000 { 3 } else { 4 };
    for slot in 0..max_slots {
        let mut allowed_thousands: Option<Vec<char>> = None;
        if slot == 3 {
            let tail_str: String = rev_digits.iter().rev().collect();
            let tail_val = tail_str.parse::<u32>().unwrap_or(9999);
            let mut opts = Vec::new();
            for d in ['1', '2'] {
                let v = (d as u32 - '0' as u32) * 1000 + tail_val;
                if v <= cap {
                    opts.push(d);
                }
            }
            if opts.is_empty() {
                break;
            }
            allowed_thousands = Some(opts);
        }

        let mut best_score = -1.0f32;
        let mut best_ch = '?';
        let mut best_left = cursor_right;
        for &(ch, gw_s) in BUILTIN_SCORECARD_WIDTHS {
            if ch == '/' {
                continue;
            }
            if let Some(ref opts) = allowed_thousands {
                if !opts.contains(&ch) {
                    continue;
                }
            }
            let Some((_, tv)) = BUILTIN_SCORECARD_TEMPLATES.iter().find(|(tc, _)| *tc == ch) else {
                continue;
            };
            let gw = (gw_s * scale).round().max(4.0) as u32;
            let step_lo = if slot == 0 {
                (-4.0 * scale).floor() as i32
            } else {
                (-3.0 * scale).floor() as i32
            };
            let step_hi = (2.5 * scale).ceil() as i32;
            for dx in step_lo..=step_hi {
                let rx = (cursor_right.round() as i32 + dx - gw as i32).max(0) as u32;
                for dy in -1i32..=1 {
                    let ry = (line_y as i32 + dy).max(0) as u32;
                    let v = tophat.sample_vec(Rect {
                        x: rx,
                        y: ry,
                        w: gw,
                        h: line_h,
                    });
                    let sc: f32 = v.iter().zip(tv.iter()).map(|(a, b)| a * b).sum();
                    if sc > best_score {
                        best_score = sc;
                        best_ch = ch;
                        best_left = rx as f32;
                    }
                }
            }
        }
        let min_thresh = if slot == 3 {
            if rev_digits.last() == Some(&'0') {
                0.28
            } else {
                0.34
            }
        } else {
            0.50
        };
        if best_score < min_thresh {
            break;
        }
        rev_digits.push(best_ch);
        cursor_right = best_left - 0.5 * scale;
    }
    rev_digits.into_iter().rev().collect()
}

/// Detect the scrollbar groove between the up (`^`) and down (`v`) arrow buttons,
/// falling back to calibrated proportions if an arrow is occluded.
fn detect_scrollbar_track_rect(gray: &GrayImage, win: Rect) -> Rect {
    let (iw, ih) = gray.dimensions();
    let sb_x = (win.x + (win.w as f32 * 0.987).round() as u32).min(iw.saturating_sub(3));
    let sb_w = ((win.w as f32 * 0.007).round() as u32)
        .max(3)
        .min(iw.saturating_sub(sb_x));
    let def_y0 = (win.y + (win.h as f32 * 0.454).round() as u32).min(ih.saturating_sub(24));
    let def_y1 = (win.y + (win.h as f32 * 0.836).round() as u32).min(ih);

    let min_arrow_h = (win.w / 250).max(3);
    let max_arrow_h = ((win.h as f32 * 0.040).round() as u32).max(min_arrow_h + 2);
    let pad = ((win.w as f32 / 760.0) * 2.0).round().max(1.0) as u32;

    let find_arrow_run = |fy0: f32, fy1: f32| -> Option<(u32, u32)> {
        let sy0 = (win.y + (win.h as f32 * fy0).round() as u32).min(ih);
        let sy1 = (win.y + (win.h as f32 * fy1).round() as u32).min(ih);
        if sy1 <= sy0 + min_arrow_h {
            return None;
        }
        let mut best: Option<(u32, u32)> = None;
        let mut run_start: Option<u32> = None;
        for py in sy0..sy1 {
            let mut min_v = 255u8;
            for px in sb_x..(sb_x + sb_w).min(iw) {
                min_v = min_v.min(gray.get_pixel(px, py)[0]);
            }
            if min_v < 155 {
                if run_start.is_none() {
                    run_start = Some(py);
                }
            } else if let Some(rs) = run_start.take() {
                let rh = py - rs;
                if rh >= min_arrow_h && rh <= max_arrow_h {
                    best = Some((rs, py - 1));
                }
            }
        }
        if let Some(rs) = run_start {
            let rh = sy1 - rs;
            if rh >= min_arrow_h && rh <= max_arrow_h {
                best = Some((rs, sy1 - 1));
            }
        }
        best
    };

    let top = find_arrow_run(0.40, 0.48)
        .map(|(_, y1)| (y1 + pad).min(ih.saturating_sub(24)))
        .unwrap_or(def_y0);
    let bot = find_arrow_run(0.80, 0.88)
        .map(|(y0, _)| y0.saturating_sub(pad))
        .unwrap_or(def_y1);

    let (use_y0, use_y1) = if bot > top + (win.h as f32 * 0.30) as u32
        && bot.saturating_sub(top) <= (win.h as f32 * 0.42) as u32
    {
        (top, bot)
    } else {
        (def_y0, def_y1)
    };
    Rect {
        x: sb_x,
        y: use_y0,
        w: sb_w,
        h: use_y1
            .saturating_sub(use_y0)
            .max(24)
            .min(ih.saturating_sub(use_y0)),
    }
}

/// Pure-Rust scorecard (`SCORE/MAX`) reader using 2D connected components + full-line-height top-hat NCC.
/// Returns `(team_scores, score_max_opt, parsed_card_count)`.
fn parse_score_cards(gray: &GrayImage, win: Rect) -> (Vec<TeamScore>, Option<u32>, usize) {
    let primary = parse_score_cards_at(gray, win, 0.156);
    if primary.2 >= 2 {
        return primary;
    }
    let mut best = primary;
    for fy0 in [0.148f32, 0.164f32] {
        let cand = parse_score_cards_at(gray, win, fy0);
        if cand.2 > best.2 {
            best = cand;
        }
    }
    best
}

fn parse_score_cards_at(
    gray: &GrayImage,
    win: Rect,
    fy0: f32,
) -> (Vec<TeamScore>, Option<u32>, usize) {
    let scale = (win.w as f32 / 760.0).clamp(0.5, 4.0);
    let y0 = win.y + (win.h as f32 * fy0) as u32;
    let ch = ((win.h as f32 * 0.052) as u32).max(20);
    let x_ranges = [(0.195f32, 0.335f32), (0.515, 0.655), (0.835, 0.975)];
    let slash_tmpl = &BUILTIN_SCORECARD_TEMPLATES
        .iter()
        .find(|(c, _)| *c == '/')
        .expect("builtin '/' template")
        .1;

    let mut card_scores: [Option<(u32, u32)>; 3] = [None, None, None];

    let rad = (3.0 * scale).round().clamp(3.0, 9.0) as i32;
    let pad_left = (24.0 * scale).ceil() as u32;
    let pad_other = (10.0 * scale).ceil() as u32;

    for (ci, (fx0, fx1)) in x_ranges.iter().enumerate() {
        let r = Rect {
            x: win.x + (win.w as f32 * fx0) as u32,
            y: y0,
            w: ((win.w as f32 * (fx1 - fx0)) as u32).max(24),
            h: ch,
        };
        let roi_x0 = r.x.saturating_sub(pad_left);
        let roi_y0 = r.y.saturating_sub(pad_other);
        let tophat = PrecomputedTopHat::new(
            gray,
            Rect {
                x: roi_x0,
                y: roi_y0,
                w: (r.x + r.w + pad_other).saturating_sub(roi_x0),
                h: (r.y + r.h + pad_other).saturating_sub(roi_y0),
            },
            rad,
        );
        let boxes = segment_scorecard_cc(gray, &tophat, r, scale);
        let mut best_slash: Option<(usize, f32)> = None;
        for (bi, b) in boxes.iter().enumerate() {
            if (b.h as f32) < 13.5 * scale {
                continue;
            }
            let line_y = b.y.saturating_sub(1);
            let line_h = b.h + (2.5 * scale).round() as u32;
            let v = tophat.sample_vec(Rect {
                x: b.x,
                y: line_y,
                w: b.w,
                h: line_h,
            });
            let sc: f32 = v.iter().zip(slash_tmpl.iter()).map(|(a, b)| a * b).sum();
            if sc >= 0.45 && best_slash.is_none_or(|(_, bs)| sc > bs) {
                best_slash = Some((bi, sc));
            }
        }
        if let Some((si, _)) = best_slash {
            let sb = boxes[si];
            let line_y = sb.y.saturating_sub(1);
            let line_h = sb.h + (2.5 * scale).round() as u32;
            let Some(denom): Option<String> = boxes[si + 1..]
                .iter()
                .map(|b| classify_scorecard_box(&tophat, *b, line_y, line_h, 0.42))
                .collect()
            else {
                continue;
            };
            let Ok(cap_val) = denom.parse::<u32>() else {
                continue;
            };
            if !matches!(cap_val, 700 | 1400 | 1600 | 2400) {
                continue;
            }
            let num_opt: Option<String> = if ci == 2 || si == 0 || si > 4 {
                let s = read_scorecard_left_of_slash(&tophat, sb, scale, cap_val);
                (!s.is_empty()).then_some(s)
            } else {
                boxes[..si]
                    .iter()
                    .map(|b| classify_scorecard_box(&tophat, *b, line_y, line_h, 0.40))
                    .collect()
            };
            let Some(num) = num_opt else {
                continue;
            };
            if let Some((score, mx)) = parse_score_ratio(&format!("{num}/{denom}")) {
                if matches!(mx, 700 | 1400 | 1600 | 2400) && score <= mx {
                    card_scores[ci] = Some((score, mx));
                }
            }
        }
    }

    // Consensus score_max filtering: discard outlier cards whose denominator disagrees with the majority.
    let mut max_counts: HashMap<u32, usize> = HashMap::new();
    for (_, mx) in card_scores.iter().flatten() {
        *max_counts.entry(*mx).or_insert(0) += 1;
    }
    let consensus_max = max_counts
        .into_iter()
        .max_by_key(|&(_, cnt)| cnt)
        .map(|(mx, _)| mx);
    if let Some(cmx) = consensus_max {
        for slot in &mut card_scores {
            if let Some((sc, mx)) = *slot {
                if mx != cmx || sc > cmx {
                    *slot = None;
                }
            }
        }
    }

    let parsed_card_count = card_scores.iter().flatten().count();
    let mut scores_vec = Vec::new();
    for (idx, gc) in GrandCompany::ALL.iter().enumerate() {
        if let Some((sc, mx)) = card_scores[idx] {
            scores_vec.push(TeamScore {
                gc: *gc,
                rank: 3,
                score: sc,
                score_max: mx,
                breakdown: None,
            });
        }
    }
    let mut order: Vec<usize> = (0..scores_vec.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(scores_vec[i].score));
    for pos in 0..order.len() {
        let idx = order[pos];
        if pos > 0 && scores_vec[idx].score == scores_vec[order[pos - 1]].score {
            scores_vec[idx].rank = scores_vec[order[pos - 1]].rank;
        } else {
            scores_vec[idx].rank = (pos + 1) as u8;
        }
    }
    (scores_vec, consensus_max, parsed_card_count)
}

fn normalize_ocr_digits(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '\u{FF10}'..='\u{FF19}' => ((c as u32 - 0xFF10) as u8 + b'0') as char,
            'ロ' | 'O' | 'o' | '〇' | 'D' => '0',
            'l' | 'I' | '|' | 'T' => '1',
            'S' | 's' => '5',
            'B' => '8',
            '／' => '/',
            '：' => ':',
            other => other,
        })
        .collect()
}

fn normalize_elapsed_time_ocr(raw: &str) -> String {
    normalize_ocr_digits(raw)
        .chars()
        .map(|c| match c {
            '日' | '目' => '8',
            ';' => ':',
            other => other,
        })
        .collect()
}

fn parse_elapsed_time(
    gray: &GrayImage,
    win: Rect,
    digits: &DigitRecognizer,
    ocr: &dyn TextOcrProvider,
) -> Option<u32> {
    // Elapsed time (`MM:SS`) uses a blocky digital font distinct from table digits.
    // Frontline matches have a hard 20:00 (1200s) time limit.
    let (iw, ih) = gray.dimensions();

    // Primary path: unclipped WinRT OCR (digit-only band first, then wider band for drift resilience).
    for (fx, fw, fy, fh) in [
        (0.835f32, 0.120f32, 0.252f32, 0.056f32),
        (0.830, 0.130, 0.210, 0.110),
    ] {
        let tx = (win.x + (win.w as f32 * fx) as u32).min(iw.saturating_sub(4));
        let ty = (win.y + (win.h as f32 * fy) as u32).min(ih.saturating_sub(4));
        let tw = ((win.w as f32 * fw) as u32)
            .max(24)
            .min(iw.saturating_sub(tx));
        let th = ((win.h as f32 * fh) as u32)
            .max(16)
            .min(ih.saturating_sub(ty));
        if tw < 16 || th < 12 {
            continue;
        }
        let tcrop = image::imageops::crop_imm(gray, tx, ty, tw, th).to_image();
        let s = (320.0 / tw.max(1) as f32).clamp(1.0, 3.0);
        let up_w = (tw as f32 * s).round().max(1.0) as u32;
        let up_h = (th as f32 * s).round().max(1.0) as u32;
        let tup = image::imageops::resize(&tcrop, up_w, up_h, FilterType::Triangle);
        if let Ok(mut words) = ocr.recognize_words(&tup) {
            words.sort_by(|a, b| a.y.total_cmp(&b.y));
            let mut lines: Vec<(f32, f32, Vec<OcrWord>)> = Vec::new();
            for w in words {
                let cy = w.y + w.h * 0.5;
                if let Some((ly, lh, lwords)) = lines
                    .iter_mut()
                    .find(|(ly, lh, _)| (cy - *ly).abs() <= (*lh).max(w.h) * 0.6)
                {
                    *lh = (*lh).max(w.h);
                    *ly = (*ly + cy) * 0.5;
                    lwords.push(w);
                } else {
                    lines.push((cy, w.h.max(8.0), vec![w]));
                }
            }
            for (_, _, mut lwords) in lines {
                lwords.sort_by(|a, b| a.x.total_cmp(&b.x));
                let joined: String = lwords.iter().map(|w| w.text.as_str()).collect();
                let norm = normalize_elapsed_time_ocr(&joined);
                if let Some(sec) = extract_mm_ss(&norm) {
                    if (60..=1260).contains(&sec) {
                        return Some(sec);
                    }
                }
            }
        }
    }

    // Fallback path: pure-Rust DigitRecognizer (used when OCR provider returns no result).
    let mut best_digit: Option<(u32, f32)> = None;
    for fy in [0.258f32, 0.264, 0.252, 0.244, 0.270] {
        let rect = Rect {
            x: (win.x + (win.w as f32 * 0.845) as u32).min(iw.saturating_sub(4)),
            y: (win.y + (win.h as f32 * fy) as u32).min(ih.saturating_sub(4)),
            w: ((win.w as f32 * 0.098) as u32).max(20).min(iw),
            h: ((win.h as f32 * 0.048) as u32).max(12).min(ih),
        };
        let (tok, conf) = digits.recognize_cell(gray, rect);
        let has_two_sec_digits = tok
            .split_once(':')
            .is_some_and(|(_, s)| s.len() == 2 && s.chars().all(|c| c.is_ascii_digit()));
        if has_two_sec_digits {
            if let Some(sec) = parse_mm_ss(&tok) {
                if (60..=1260).contains(&sec)
                    && best_digit.is_none_or(|(_, best_conf)| conf > best_conf)
                {
                    best_digit = Some((sec, conf));
                }
            }
        }
    }
    if let Some((sec, conf)) = best_digit {
        if conf >= 0.65 {
            return Some(sec);
        }
    }
    None
}

fn extract_mm_ss(text: &str) -> Option<u32> {
    let compact: String = text
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == ':')
        .collect();
    let colon = compact.find(':')?;
    let mins: String = compact[..colon]
        .chars()
        .rev()
        .take(2)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let secs: String = compact[colon + 1..].chars().take(2).collect();
    parse_mm_ss(&format!("{}:{}", mins, secs))
}

/// Parse numeric values from the 3 GC columns inside the polarity-normalized `内訳項目` modal.
pub fn parse_breakdown_words(
    words: &[OcrWord],
    crop_w: f32,
) -> HashMap<GrandCompany, TeamBreakdown> {
    parse_breakdown_words_in_box(words, crop_w, crop_w * 0.42)
}

/// Parse numeric values from the 3 GC columns inside the polarity-normalized `内訳項目` modal
/// with proportional vertical row clustering and top/bottom chrome exclusion.
pub fn parse_breakdown_words_in_box(
    words: &[OcrWord],
    crop_w: f32,
    crop_h: f32,
) -> HashMap<GrandCompany, TeamBreakdown> {
    let mut out = HashMap::new();
    // Filter to numeric tokens in the right 52% of the modal and inside the data band
    // (excluding left Japanese labels, top GC emblems, and bottom `閉じる` button).
    let mut raw_tokens: Vec<(f32, f32, String)> = Vec::new();
    for w in words {
        let cx = w.x + w.w * 0.5;
        let cy = w.y + w.h * 0.5;
        if cx < crop_w * 0.48 || cy < crop_h * 0.12 || cy > crop_h * 0.83 {
            continue;
        }
        let has_jp_text = w.text != "〇"
            && w.text
                .chars()
                .any(|c| ('\u{3040}'..='\u{9FFF}').contains(&c));
        if has_jp_text {
            continue;
        }
        let norm = normalize_ocr_digits(&w.text);
        let cleaned: String = norm.chars().filter(|c| c.is_ascii_digit()).collect();
        if !cleaned.is_empty() && cleaned.len() <= 4 {
            raw_tokens.push((cx, cy, cleaned));
        }
    }
    if raw_tokens.len() < 8 {
        return out;
    }

    // Partition into 3 GC columns by equal thirds of the numeric x-range, merging split same-line tokens (e.g. `23` + `44` -> `2344`)
    let min_x = raw_tokens.iter().map(|t| t.0).fold(f32::MAX, f32::min);
    let max_x = raw_tokens.iter().map(|t| t.0).fold(f32::MIN, f32::max);
    let span = (max_x - min_x).max(1.0);
    let mut col_toks: [Vec<(f32, f32, String)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (cx, cy, s) in raw_tokens {
        let rel = (cx - min_x) / span;
        let cidx = if rel < 0.34 {
            0
        } else if rel < 0.67 {
            1
        } else {
            2
        };
        col_toks[cidx].push((cy, cx, s));
    }

    let y_tol = (crop_h * 0.035).max(16.0);
    let mut cols: [Vec<(f32, i32)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for cidx in 0..3 {
        col_toks[cidx].sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut lines: Vec<Vec<(f32, f32, String)>> = Vec::new();
        for tok in col_toks[cidx].drain(..) {
            if let Some(last_line) = lines.last_mut() {
                if (tok.0 - last_line[0].0).abs() <= y_tol {
                    last_line.push(tok);
                    continue;
                }
            }
            lines.push(vec![tok]);
        }
        for mut line in lines {
            line.sort_by(|a, b| a.1.total_cmp(&b.1));
            let y_avg = line.iter().map(|t| t.0).sum::<f32>() / line.len() as f32;
            let joined: String = line.iter().map(|t| t.2.as_str()).collect();
            if let Ok(val) = joined.parse::<i32>() {
                if val.abs() <= 5000 {
                    cols[cidx].push((y_avg, val));
                }
            }
        }
    }

    for (idx, gc) in GrandCompany::ALL.iter().enumerate() {
        cols[idx].sort_by(|a, b| a.0.total_cmp(&b.0));
        let vals: Vec<i32> = cols[idx].iter().map(|(_, v)| *v).collect();
        if vals.len() == 5 {
            out.insert(
                *gc,
                TeamBreakdown {
                    pts_occupation: vals[0].abs(),
                    pts_kills: vals[1].abs(),
                    pts_objectives: Some(vals[2].abs()),
                    pts_ko_loss: -vals[3].abs(),
                    breakdown_total: vals[4].abs(),
                },
            );
        } else if vals.len() == 4 {
            out.insert(
                *gc,
                TeamBreakdown {
                    pts_occupation: vals[0].abs(),
                    pts_kills: vals[1].abs(),
                    pts_objectives: None,
                    pts_ko_loss: -vals[2].abs(),
                    breakdown_total: vals[3].abs(),
                },
            );
        }
    }

    out
}
