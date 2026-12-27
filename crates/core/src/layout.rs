use image::{GrayImage, RgbImage};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowBand {
    pub y: u32,
    pub h: u32,
    pub occluded: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScrollbarReading {
    /// Normalized thumb position in `[0.0, 1.0]` (`0.0` = top, `1.0` = bottom).
    pub position: f32,
    /// Thumb coverage ratio of the track (`>= 0.95` implies `<= 10` rows total).
    pub thumb_ratio: f32,
}

/// Pure-Rust parchment Frontline Result Window detector (resolution, HDR, & UI-scale independent).
pub fn detect_result_window(rgb: &RgbImage) -> Option<Rect> {
    let (w, h) = rgb.dimensions();
    if w < 640 || h < 360 {
        return None;
    }
    // Keep stride capped at 4 so 100%-scale windows (~752px wide) on 4K (3840x2160) still exceed
    // minimum width/run thresholds, while scaling gap tolerances proportionally for 150%-200% 4K UI.
    let step = (h / 270).clamp(2, 4) as usize;
    let dw = (w as usize) / step;
    let dh = (h as usize) / step;
    let mut is_parchment = vec![false; dw * dh];

    for dy in 0..dh {
        let y = (dy * step) as u32;
        for dx in 0..dw {
            let x = (dx * step) as u32;
            let p = rgb.get_pixel(x, y);
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            // Allow bright parchment up to 255 so high-gamma or un-tonemapped HDR displays still match.
            if r > 195 && g > 185 && b > 165 && (r - b) >= 6 && (r - b) < 48 {
                is_parchment[dy * dw + dx] = true;
            }
        }
    }

    // Count parchment pixels per row (handles centered dark modal splitting a row into left+right margins)
    let mut row_counts = vec![0usize; dh];
    for dy in 0..dh {
        let mut total = 0usize;
        let mut run = 0usize;
        let mut max_run = 0usize;
        for dx in 0..dw {
            if is_parchment[dy * dw + dx] {
                total += 1;
                run += 1;
                max_run = max_run.max(run);
            } else {
                run = 0;
            }
        }
        // Full table row has max_run >= 80; row split by centered modal still has total >= 45 and max_run >= 18
        if max_run >= 80 || (total >= 45 && max_run >= 18) {
            row_counts[dy] = total;
        }
    }

    let max_y_gap = ((h as usize) / (30 * step)).max(35);
    let mut best_y0 = 0usize;
    let mut best_y1 = 0usize;
    let mut cur_start = None;
    let mut gap = 0usize;
    for (dy, &cnt) in row_counts.iter().enumerate() {
        if cnt > 0 {
            if cur_start.is_none() {
                cur_start = Some(dy);
            }
            gap = 0;
            let s = cur_start.unwrap();
            if dy - s > best_y1 - best_y0 {
                best_y0 = s;
                best_y1 = dy;
            }
        } else if cur_start.is_some() {
            gap += 1;
            if gap > max_y_gap {
                cur_start = None;
            }
        }
    }
    if best_y1.saturating_sub(best_y0) < 40 {
        return None;
    }

    let mut col_counts = vec![0usize; dw];
    for dy in best_y0..=best_y1 {
        for dx in 0..dw {
            if is_parchment[dy * dw + dx] {
                col_counts[dx] += 1;
            }
        }
    }
    let y_span = best_y1 - best_y0;
    let strong_col = (y_span / 3).max(15);
    let max_x_gap = ((h as usize) / (70 * step)).max(15);

    // Pass 1: primary strong_col scan (preserves exact outer edges against adjacent bright terrain).
    let mut best_x0 = 0usize;
    let mut best_x1 = 0usize;
    let mut cx_start = None;
    let mut xgap = 0usize;
    for (dx, &cnt) in col_counts.iter().enumerate() {
        if cnt >= strong_col {
            if cx_start.is_none() {
                cx_start = Some(dx);
            }
            xgap = 0;
            let s = cx_start.unwrap();
            if dx - s > best_x1 - best_x0 {
                best_x0 = s;
                best_x1 = dx;
            }
        } else if cx_start.is_some() {
            xgap += 1;
            if xgap > max_x_gap {
                cx_start = None;
            }
        }
    }

    // Pass 2: if a tall dark modal split the result window horizontally, bridge interior modal
    // columns that still retain header/footer parchment (>= bridge_col), trimming outer ends
    // strictly back to strong_col so exterior bright 3D terrain wings are never merged in.
    let x_span = best_x1.saturating_sub(best_x0);
    if x_span < 100 || (x_span as f32 / y_span.max(1) as f32) < 1.05 {
        let bridge_col = (y_span / 12).max(8);
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut b_start: Option<usize> = None;
        let mut b_last = 0usize;
        let mut b_gap = 0usize;
        for (dx, &cnt) in col_counts.iter().enumerate() {
            if cnt >= bridge_col {
                if b_start.is_none() {
                    b_start = Some(dx);
                }
                b_last = dx;
                b_gap = 0;
            } else if let Some(s) = b_start {
                b_gap += 1;
                if b_gap > max_x_gap {
                    runs.push((s, b_last));
                    b_start = None;
                }
            }
        }
        if let Some(s) = b_start {
            runs.push((s, b_last));
        }

        let mut b_x0 = 0usize;
        let mut b_x1 = 0usize;
        for (mut rx0, mut rx1) in runs {
            while rx0 <= rx1 && col_counts[rx0] < strong_col {
                rx0 += 1;
            }
            while rx1 >= rx0 && col_counts[rx1] < strong_col {
                rx1 -= 1;
            }
            if rx1 > rx0 && (rx1 - rx0) > (b_x1 - b_x0) {
                b_x0 = rx0;
                b_x1 = rx1;
            }
        }
        let b_span = b_x1.saturating_sub(b_x0);
        if b_span > x_span && (b_span as f32 / y_span.max(1) as f32) <= 1.75 {
            best_x0 = b_x0;
            best_x1 = b_x1;
        }
    }

    if best_x1.saturating_sub(best_x0) < 100 {
        return None;
    }

    let bw = ((best_x1 - best_x0) * step) as u32;
    let scale = bw as f32 / 760.0;
    // The Frontline result parchment panel has a fixed aspect ratio (~760 x 558 => h/w ~= 0.735).
    // Anchoring to the reliably detected bottom edge avoids top-of-screen clamping drift.
    let x = (best_x0 * step) as u32;
    let y_bot = (((best_y1 + 1) * step) as u32 + (16.0 * scale).round() as u32).min(h);
    let canonical_h = (bw as f32 * 0.735).round() as u32;
    let mut y = y_bot.saturating_sub(canonical_h);
    let mut bh = y_bot.saturating_sub(y).min(h.saturating_sub(y));
    if let Some((cal_y, cal_h)) = calibrate_window_vertical_landmarks(rgb, x, y, bw, bh) {
        y = cal_y;
        bh = cal_h;
    }

    // Anti-false-positive texture check: genuine UI parchment has low local luma gradient,
    // unlike sunlit 3D snow/stone terrain or wooden planks.
    let mut sampled = 0u32;
    let mut smooth = 0u32;
    let sy0 = (y + (bh as f32 * 0.08) as u32).min(h.saturating_sub(1));
    let sy1 = (y + (bh as f32 * 0.88) as u32).min(h.saturating_sub(1));
    let sx0 = (x + (bw as f32 * 0.03) as u32).min(w.saturating_sub(4));
    let sx1 = (x + (bw as f32 * 0.97) as u32).min(w.saturating_sub(4));
    let stride_y = ((sy1.saturating_sub(sy0)) / 16).max(4);
    let stride_x = ((sx1.saturating_sub(sx0)) / 24).max(4);
    let mut py = sy0;
    while py < sy1 {
        let mut px = sx0;
        while px + 2 < sx1 {
            let p0 = rgb.get_pixel(px, py);
            let (r, g, b) = (p0[0] as i32, p0[1] as i32, p0[2] as i32);
            if r > 195 && g > 185 && b > 165 && (r - b) >= 6 && (r - b) < 48 {
                let p1 = rgb.get_pixel(px + 2, py);
                let l0 = (r * 3 + g * 6 + b) / 10;
                let l1 = (p1[0] as i32 * 3 + p1[1] as i32 * 6 + p1[2] as i32) / 10;
                sampled += 1;
                if (l0 - l1).abs() <= 14 {
                    smooth += 1;
                }
            }
            px += stride_x;
        }
        py += stride_y;
    }
    if sampled < 25 || (smooth * 100) < (sampled * 60) {
        return None;
    }

    Some(Rect { x, y, w: bw, h: bh })
}

/// Calibrate window `(y, h)` using the pair of full-width dark horizontal rules framing the
/// 10-row scrolling table (`Row 0` bottom divider and table bottom border).
/// Eliminates vertical drift caused by bright background/UI below the parchment panel.
fn calibrate_window_vertical_landmarks(
    rgb: &RgbImage,
    x: u32,
    y_rough: u32,
    bw: u32,
    bh_rough: u32,
) -> Option<(u32, u32)> {
    let (w, h) = rgb.dimensions();
    let step_y = ((bw as f32 / 350.0).round() as u32).max(3);
    let lx0 = (x + (bw as f32 * 0.06) as u32).min(w);
    let lx1 = (x + (bw as f32 * 0.94) as u32).min(w);
    if lx1 <= lx0 + 40 || h <= step_y * 2 + 2 {
        return None;
    }
    let ly0 = (y_rough as i32 - (bh_rough as f32 * 0.15) as i32).max(step_y as i32) as u32;
    let ly1 = (y_rough + (bh_rough as f32 * 1.05) as u32).min(h.saturating_sub(step_y + 1));
    if ly1 <= ly0 + 10 {
        return None;
    }

    let luma = |px: u32, py: u32| -> i32 {
        let p = rgb.get_pixel(px, py);
        (p[0] as i32 * 299 + p[1] as i32 * 587 + p[2] as i32 * 114) / 1000
    };

    let len = (ly1 - ly0) as usize;
    let mut covs = vec![0.0f32; len];
    let cols = (lx1 - lx0).div_ceil(2).max(1) as f32;
    for (idx, py) in (ly0..ly1).enumerate() {
        let mut hits = 0u32;
        let mut px = lx0;
        while px < lx1 {
            let cur = luma(px, py);
            if cur < 210 && cur < luma(px, py - step_y) - 8 && cur < luma(px, py + step_y) - 8 {
                hits += 1;
            }
            px += 2;
        }
        covs[idx] = hits as f32 / cols;
    }

    let mut peaks: Vec<(u32, f32)> = Vec::new();
    let mut i = 0usize;
    while i < len {
        if covs[i] >= 0.60 {
            let mut best_i = i;
            let mut best_c = covs[i];
            i += 1;
            while i < len && covs[i] >= 0.45 {
                if covs[i] > best_c {
                    best_c = covs[i];
                    best_i = i;
                }
                i += 1;
            }
            peaks.push((ly0 + best_i as u32, best_c));
        } else {
            i += 1;
        }
    }

    let min_sep = bw as f32 * 0.335;
    let max_sep = bw as f32 * 0.375;
    let mut best_pair: Option<(u32, u32, f32)> = None;
    for (a_idx, &(yb, cb)) in peaks.iter().enumerate() {
        if cb < 0.70 {
            continue;
        }
        for &(yc, cc) in &peaks[a_idx + 1..] {
            if cc < 0.70 {
                continue;
            }
            let sep = (yc - yb) as f32;
            if sep >= min_sep && sep <= max_sep {
                let score = cb + cc;
                if best_pair.is_none_or(|(_, _, bs)| score > bs) {
                    best_pair = Some((yb, yc, score));
                }
            }
        }
    }

    let (yb, yc, _) = best_pair?;
    let table_h = (yc - yb) as f32;
    let cal_h = (table_h / 0.4810).round() as u32;
    let cal_y = (yb as i32 - (cal_h as f32 * 0.4050).round() as i32).max(0) as u32;
    Some((cal_y, cal_h.min(h.saturating_sub(cal_y))))
}

/// Detect transient golden banner (`LIGHT PARTY`, `SERIES LEVEL UP!`) or modal occlusion on a row.
pub fn detect_row_occlusion(rgb: &RgbImage, row_rect: Rect) -> bool {
    let (iw, ih) = rgb.dimensions();
    let x1 = (row_rect.x + row_rect.w).min(iw);
    let y1 = (row_rect.y + row_rect.h).min(ih);
    if x1 <= row_rect.x || y1 <= row_rect.y {
        return true;
    }
    let mut total = 0u32;
    let mut gold_or_dark_modal = 0u32;
    for y in row_rect.y..y1 {
        for x in (row_rect.x..x1).step_by(2) {
            let p = rgb.get_pixel(x, y);
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            total += 1;
            // Golden/amber banner text (`LIGHT PARTY`) or dark modal box (`内訳項目` / exit confirm)
            let is_gold = r > 170 && g > 130 && b < 95 && (r - b) > 80;
            let is_dark_bg = r < 70 && g < 70 && b < 75;
            if is_gold || is_dark_bg {
                gold_or_dark_modal += 1;
            }
        }
    }
    total > 0 && (gold_or_dark_modal as f32 / total as f32) > 0.18
}

/// Detect the table header + pinned Row 0 + 10 scrollable row bands inside a result window crop.
pub fn detect_table_rows(rgb: &RgbImage, win: Rect) -> Vec<RowBand> {
    let (iw, ih) = rgb.dimensions();
    let scale = (win.w as f32 / 760.0).clamp(0.5, 4.0);
    let y_start = (win.y + (win.h as f32 * 0.30) as u32).min(ih);
    let y_end = (win.y + (win.h as f32 * 0.93) as u32).min(ih);
    let x_start = (win.x + (win.w as f32 * 0.45) as u32).min(iw);
    let x_end = (win.x + (win.w as f32 * 0.95) as u32).min(iw);
    if y_end <= y_start || x_end <= x_start {
        return Vec::new();
    }

    let mut luma_samples = Vec::new();
    let mut sy = y_start;
    while sy < y_end {
        let mut sx = x_start;
        while sx < x_end {
            let p = rgb.get_pixel(sx, sy);
            let l = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
            luma_samples.push(l);
            sx += 4;
        }
        sy += 4;
    }
    luma_samples.sort_unstable();
    let bg_luma = if luma_samples.is_empty() {
        215u8
    } else {
        luma_samples[(luma_samples.len() * 85) / 100]
    };
    let ink_thresh = bg_luma.saturating_sub(75).max(140);

    let mut row_ink = vec![0u32; (y_end - y_start) as usize];
    for (idx, y) in (y_start..y_end).enumerate() {
        for x in x_start..x_end {
            let p = rgb.get_pixel(x, y);
            let l = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
            if l < ink_thresh {
                row_ink[idx] += 1;
            }
        }
    }

    let min_h = (6.0 * scale).round().max(5.0) as u32;
    let max_h = (24.0 * scale).round().max(18.0) as u32;
    let mut bands = Vec::new();
    let mut start: Option<u32> = None;

    for (idx, &ink) in row_ink.iter().enumerate() {
        let y = y_start + idx as u32;
        if ink >= 5 {
            if start.is_none() {
                start = Some(y);
            }
        } else if let Some(y0) = start {
            let h = y - y0;
            start = None;
            if h >= min_h && h <= max_h {
                let ry = y0.saturating_sub(2);
                let rh = h + 4;
                let occluded = detect_row_occlusion(
                    rgb,
                    Rect {
                        x: win.x + (win.w as f32 * 0.04) as u32,
                        y: ry,
                        w: (win.w as f32 * 0.90) as u32,
                        h: rh,
                    },
                );
                bands.push(RowBand {
                    y: ry,
                    h: rh,
                    occluded,
                });
            }
        }
    }
    bands
}

/// Detect the scrollbar thumb position inside the right track of the result table.
pub fn detect_scrollbar_position(gray: &GrayImage, track: Rect) -> Option<ScrollbarReading> {
    let (iw, ih) = gray.dimensions();
    if track.w < 2 || track.h < 20 || track.x + track.w > iw || track.y + track.h > ih {
        return None;
    }
    // Compute row-wise mean intensity inside the vertical scrollbar track.
    // On parchment, the thumb is darker than the light track groove.
    let mut profile = Vec::with_capacity(track.h as usize);
    for dy in 0..track.h {
        let mut sum = 0u32;
        for dx in 0..track.w {
            sum += gray.get_pixel(track.x + dx, track.y + dy)[0] as u32;
        }
        profile.push(sum as f32 / track.w as f32);
    }

    let mut sorted = profile.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let track_bg = sorted[(sorted.len() * 80) / 100];
    let dark_min = sorted[(sorted.len() * 2) / 100];
    if track_bg - dark_min < 12.0 {
        // Low contrast means the scrollbar track is occluded, faded, or absent; do not fabricate 1.0/1.0.
        return None;
    }
    let thresh = (track_bg + dark_min) * 0.5;

    let mut best_start = 0usize;
    let mut best_len = 0usize;
    let mut cur_start = None;
    for (i, &val) in profile.iter().enumerate() {
        if val < thresh {
            if cur_start.is_none() {
                cur_start = Some(i);
            }
            let s = cur_start.unwrap();
            let len = i - s + 1;
            if len > best_len {
                best_len = len;
                best_start = s;
            }
        } else {
            cur_start = None;
        }
    }
    if best_len < 4 {
        return None;
    }

    let denom = track.h as f32 - best_len as f32;
    let pos = if denom <= 1.0 {
        1.0
    } else {
        (best_start as f32 / denom).clamp(0.0, 1.0)
    };
    Some(ScrollbarReading {
        position: pos,
        thumb_ratio: (best_len as f32 / track.h as f32).clamp(0.0, 1.0),
    })
}

fn detect_dark_modal_in_region(
    rgb: &RgbImage,
    sx: u32,
    sy: u32,
    sw: u32,
    sh: u32,
    ref_w: u32,
    ref_h: u32,
) -> Option<Rect> {
    let (iw, ih) = rgb.dimensions();
    let sx = sx.min(iw);
    let sy = sy.min(ih);
    let sw = sw.min(iw.saturating_sub(sx));
    let sh = sh.min(ih.saturating_sub(sy));
    if sw < 150 || sh < 80 {
        return None;
    }

    // Dark / Classic / ClearBlue modals have dense low-luminance interior pixels (luma < 110)
    let is_modal_px = |p: &image::Rgb<u8>| -> bool {
        let l = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
        l < 110
    };

    let mut row_counts = vec![0u32; sh as usize];
    for dy in 0..sh {
        for dx in (0..sw).step_by(2) {
            if is_modal_px(rgb.get_pixel(sx + dx, sy + dy)) {
                row_counts[dy as usize] += 2;
            }
        }
    }

    let min_w = (ref_w as f32 * 0.42) as u32;
    // Find the longest contiguous vertical run of dark rows so we never bridge across to bottom buttons.
    let mut best_y0 = 0u32;
    let mut best_y1 = 0u32;
    let mut cur_y0: Option<u32> = None;
    let mut gap = 0u32;
    for (dy, &cnt) in row_counts.iter().enumerate() {
        let dy = dy as u32;
        if cnt >= min_w {
            if cur_y0.is_none() {
                cur_y0 = Some(dy);
            }
            gap = 0;
            let s = cur_y0.unwrap();
            if dy.saturating_sub(s) > best_y1.saturating_sub(best_y0) {
                best_y0 = s;
                best_y1 = dy;
            }
        } else if cur_y0.is_some() {
            gap += 1;
            if gap > 6 {
                cur_y0 = None;
            }
        }
    }
    let y0 = best_y0;
    let bot = best_y1;
    let mh = bot.saturating_sub(y0) + 1;
    let min_h = (ref_h as f32 * 0.24) as u32;
    let max_h = (ref_h as f32 * 0.80) as u32;
    if mh < min_h || mh > max_h {
        return None;
    }

    let mut left = sw;
    let mut right = 0u32;
    for dx in 0..sw {
        let mut dark_h = 0u32;
        for dy in (y0..=bot).step_by(2) {
            if is_modal_px(rgb.get_pixel(sx + dx, sy + dy)) {
                dark_h += 2;
            }
        }
        if dark_h >= (mh as f32 * 0.55) as u32 {
            left = left.min(dx);
            right = right.max(dx);
        }
    }
    if right <= left {
        return None;
    }
    let mw = right - left + 1;
    if mw < (ref_w as f32 * 0.40) as u32 || mw > (ref_w as f32 * 0.96) as u32 {
        return None;
    }
    // Reject short, wide confirmation dialogs (e.g. exit prompt mw/mh ~= 3.88 vs 4-5 row breakdown modal ~= 1.8-3.4)
    if (mw as f32 / mh.max(1) as f32) > 3.55 {
        return None;
    }

    let padded_h = (mh + 6).min(ih.saturating_sub(sy + y0));
    Some(Rect {
        x: sx + left,
        y: sy + y0,
        w: mw,
        h: padded_h,
    })
}

/// Detect the centered `内訳項目` (Team Breakdown) modal box inside the result window.
/// Isolates the tight modal rectangle without surrounding parchment margin bleed.
pub fn detect_breakdown_modal(rgb: &RgbImage, win: Rect) -> Option<Rect> {
    let sx = win.x + (win.w as f32 * 0.04) as u32;
    let sy = win.y + (win.h as f32 * 0.16) as u32;
    let sw = (win.w as f32 * 0.92) as u32;
    let sh = (win.h as f32 * 0.80) as u32;
    detect_dark_modal_in_region(rgb, sx, sy, sw, sh, win.w, win.h)
}

/// Fallback detector for a screen-centered `内訳項目` modal when the Result Window itself
/// has been dragged to one side of a 4K or ultrawide screen.
pub fn detect_breakdown_modal_on_screen_fallback(rgb: &RgbImage, win: Rect) -> Option<Rect> {
    let (iw, ih) = rgb.dimensions();
    let win_cx = (win.x + win.w / 2) as i32;
    let screen_cx = (iw / 2) as i32;
    if (win_cx - screen_cx).abs() <= (iw / 10) as i32 {
        return None;
    }
    let sx = (iw as f32 * 0.20) as u32;
    let sy = (ih as f32 * 0.15) as u32;
    let sw = (iw as f32 * 0.60) as u32;
    let sh = (ih as f32 * 0.70) as u32;
    detect_dark_modal_in_region(rgb, sx, sy, sw, sh, win.w, win.h)
}
