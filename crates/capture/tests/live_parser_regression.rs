#[cfg(windows)]
struct NoopOcr;

#[cfg(windows)]
impl allaganeye_core::TextOcrProvider for NoopOcr {
    fn recognize_words(
        &self,
        _gray: &image::GrayImage,
    ) -> Result<Vec<allaganeye_core::OcrWord>, String> {
        Ok(Vec::new())
    }
}

#[cfg(windows)]
fn try_japanese_ocr() -> Option<allaganeye_capture::windows_impl::WinRtOcrProvider> {
    match allaganeye_capture::windows_impl::WinRtOcrProvider::new_japanese() {
        Ok(ocr) => Some(ocr),
        Err(err) => {
            eprintln!("Skipping Japanese WinRT OCR test (pack unavailable on this PC): {err}");
            None
        }
    }
}

#[cfg(windows)]
#[test]
fn test_parse_result_frame_on_all_5_local_eval_rules() {
    use allaganeye_core::{parse_result_frame, DigitRecognizer, GrandCompany, RuleId};
    use std::path::PathBuf;

    let dataset_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("local_eval")
        .join("dataset");
    let gt_path = dataset_dir.join("ground_truth.json");
    if !gt_path.exists() {
        eprintln!(
            "Skipping live_parser_regression: {} not present on this PC",
            gt_path.display()
        );
        return;
    }

    let Some(ocr) = try_japanese_ocr() else {
        return;
    };
    let digits = DigitRecognizer::builtin();
    let gt_text = std::fs::read_to_string(&gt_path).unwrap();
    let gt: serde_json::Value = serde_json::from_str(&gt_text).unwrap();

    for sample in gt["samples"].as_array().unwrap() {
        let id = sample["id"].as_str().unwrap();
        let file = dataset_dir.join(sample["file"].as_str().unwrap());
        let img = image::open(&file).unwrap().to_rgb8();

        let (obs, meta) = parse_result_frame(&img, &ocr, &digits)
            .unwrap_or_else(|| panic!("parse_result_frame returned None on {id}"));

        eprintln!(
            "[{id}] rule={:?} own_gc={:?} dur={:?} cards={:?} rows={} breakdown={:?} self={:?} meta={:?}",
            obs.rule_id,
            obs.own_gc,
            obs.duration_sec,
            obs.team_cards,
            obs.rows.len(),
            obs.team_breakdowns,
            obs.rows.iter().find(|r| r.is_pinned_self_row),
            meta,
        );

        let expected_rule = match sample["rule_id"].as_str().unwrap() {
            "secure" => RuleId::Secure,
            "seize" => RuleId::Seize,
            "shatter" => RuleId::Shatter,
            "triumph" => RuleId::Triumph,
            "naadam" => RuleId::Naadam,
            other => panic!("unexpected rule {other}"),
        };
        assert_eq!(obs.rule_id, expected_rule, "{id}: rule_id mismatch");

        let expected_own_gc = match sample["own_gc"].as_str().unwrap() {
            "maelstrom" => GrandCompany::Maelstrom,
            "adder" => GrandCompany::Adder,
            "flames" => GrandCompany::Flames,
            other => panic!("unexpected own_gc {other}"),
        };
        assert_eq!(obs.own_gc, expected_own_gc, "{id}: own_gc mismatch");

        let expected_score_max = sample["score_max"].as_u64().unwrap() as u32;
        assert_eq!(obs.team_cards.len(), 3, "{id}: expected 3 team_cards");
        for (gc, key) in [
            (GrandCompany::Maelstrom, "maelstrom"),
            (GrandCompany::Adder, "adder"),
            (GrandCompany::Flames, "flames"),
        ] {
            let card = obs
                .team_cards
                .iter()
                .find(|c| c.gc == gc)
                .unwrap_or_else(|| panic!("{id}: missing team card for {key}"));
            assert_eq!(
                card.score,
                sample["scores"][key].as_u64().unwrap() as u32,
                "{id}: {key} score"
            );
            assert_eq!(card.score_max, expected_score_max, "{id}: {key} score_max");
            assert_eq!(
                card.rank,
                sample["ranks"][key].as_u64().unwrap() as u8,
                "{id}: {key} rank"
            );
        }

        let expected_dur = sample["duration_sec"].as_u64().unwrap() as u32;
        assert_eq!(
            obs.duration_sec,
            Some(expected_dur),
            "{id}: duration_sec mismatch"
        );

        let self_row = obs
            .rows
            .iter()
            .find(|r| r.is_pinned_self_row)
            .unwrap_or_else(|| panic!("{id}: missing pinned self row"));
        assert_eq!(self_row.gc, expected_own_gc, "{id}: self_row gc mismatch");
        assert_ne!(
            self_row.job_id,
            allaganeye_core::JobId::Unknown,
            "{id}: self_row job_id should be recognized"
        );
        if id == "triumph_1080p" {
            use allaganeye_core::JobId;
            let expected_jobs = [
                JobId::VPR,
                JobId::WHM,
                JobId::WHM,
                JobId::PLD,
                JobId::WAR,
                JobId::RDM,
                JobId::MNK,
                JobId::SAM,
                JobId::AST,
                JobId::DRG,
                JobId::PCT,
            ];
            let actual_jobs: Vec<JobId> = obs.rows.iter().map(|r| r.job_id).collect();
            assert_eq!(
                actual_jobs, expected_jobs,
                "triumph_1080p job icon recognition mismatch"
            );
        }

        let st = &sample["self_row_stats"];
        assert_eq!(self_row.kills, st["k"].as_u64().unwrap() as u32, "{id}: k");
        assert_eq!(self_row.deaths, st["d"].as_u64().unwrap() as u32, "{id}: d");
        assert_eq!(
            self_row.assists,
            st["a"].as_u64().unwrap() as u32,
            "{id}: a"
        );
        if expected_rule == RuleId::Shatter {
            assert_eq!(
                self_row.damage_to_players,
                st["damage_to_players"].as_u64().unwrap(),
                "{id}: damage_to_players"
            );
            assert_eq!(
                self_row.damage_to_objects,
                Some(st["damage_to_objects"].as_u64().unwrap()),
                "{id}: damage_to_objects"
            );
        } else {
            assert_eq!(
                self_row.damage_to_players,
                st["total_damage"].as_u64().unwrap(),
                "{id}: damage_to_players"
            );
            assert_eq!(self_row.damage_to_objects, None, "{id}: damage_to_objects");
        }
        assert_eq!(
            self_row.damage_taken,
            st["damage_taken"].as_u64().unwrap(),
            "{id}: damage_taken"
        );
        assert_eq!(
            self_row.healing,
            st["healing"].as_u64().unwrap(),
            "{id}: healing"
        );
        if let Some(occ) = st["occupations"].as_u64() {
            assert_eq!(self_row.occupations, Some(occ as u32), "{id}: occupations");
        }
        if let Some(hold) = st["hold_time_sec"].as_u64() {
            assert_eq!(
                self_row.hold_time_sec,
                Some(hold as u32),
                "{id}: hold_time_sec"
            );
        }

        if let Some(tb_gt) = sample.get("team_breakdown") {
            let tb_map = obs
                .team_breakdowns
                .as_ref()
                .unwrap_or_else(|| panic!("{id}: missing team_breakdowns"));
            for (gc, key) in [
                (GrandCompany::Maelstrom, "maelstrom"),
                (GrandCompany::Adder, "adder"),
                (GrandCompany::Flames, "flames"),
            ] {
                let b = tb_map
                    .get(&gc)
                    .unwrap_or_else(|| panic!("{id}: missing breakdown for {key}"));
                let g = &tb_gt[key];
                assert_eq!(
                    b.pts_occupation,
                    g["occupation"].as_i64().unwrap() as i32,
                    "{id}: {key} occupation"
                );
                assert_eq!(
                    b.pts_kills,
                    g["kills"].as_i64().unwrap() as i32,
                    "{id}: {key} kills"
                );
                assert_eq!(
                    b.pts_objectives,
                    Some(g["objectives"].as_i64().unwrap() as i32),
                    "{id}: {key} objectives"
                );
                assert_eq!(
                    b.pts_ko_loss,
                    g["ko_loss"].as_i64().unwrap() as i32,
                    "{id}: {key} ko_loss"
                );
                assert_eq!(
                    b.breakdown_total,
                    g["total"].as_i64().unwrap() as i32,
                    "{id}: {key} total"
                );
            }
        }

        if id == "triumph_1080p" || id == "naadam_1080p" {
            let sc = obs
                .scroll
                .as_ref()
                .unwrap_or_else(|| panic!("{id}: expected scrollbar reading"));
            assert!(
                sc.position <= 0.03,
                "{id}: expected top scrollbar position <= 0.03, got {sc:?}"
            );
        } else if id == "shatter_3440x1440" {
            let sc = obs
                .scroll
                .as_ref()
                .unwrap_or_else(|| panic!("{id}: expected scrollbar reading"));
            assert!(
                sc.position >= 0.97,
                "{id}: expected bottom scrollbar position >= 0.97, got {sc:?}"
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn test_wgc_provider_initializes_without_dxgi_fallback() {
    use allaganeye_capture::windows_impl::{find_ff14_hwnd, WgcFallbackCapture};
    use allaganeye_capture::{CaptureError, CaptureMode, ScreenCaptureProvider};

    let mut wgc = WgcFallbackCapture::new().expect("WGC D3D11/WinRT device init should succeed");
    assert_eq!(wgc.mode(), CaptureMode::Wgc);

    if find_ff14_hwnd().is_none() {
        let err = wgc
            .capture_frame()
            .expect_err("WGC must report WindowNotFound when FF14 is not running");
        assert!(
            matches!(err, CaptureError::WindowNotFound),
            "expected CaptureError::WindowNotFound, got {err:?}"
        );
    }
}

#[cfg(windows)]
#[test]
fn test_4k_hdr_parchment_parsing_and_gameplay_false_positive_rejection() {
    use allaganeye_core::{parse_result_frame, DigitRecognizer, JobId, RuleId};
    use image::{imageops::FilterType, Rgb, RgbImage};
    use std::path::PathBuf;

    let digits = DigitRecognizer::builtin();

    // 1. Bright noisy 4K terrain / wooden plank synthetic frame MUST NOT trigger a false positive!
    let mut noisy_4k = RgbImage::new(3840, 2160);
    for (x, y, px) in noisy_4k.enumerate_pixels_mut() {
        let wave = (((x * 13 + y * 29) % 41) as i32) - 20;
        let r = (226 + wave).clamp(0, 255) as u8;
        let g = (218 + wave).clamp(0, 255) as u8;
        let b = (202 + wave).clamp(0, 255) as u8;
        *px = Rgb([r, g, b]);
    }
    assert!(
        parse_result_frame(&noisy_4k, &NoopOcr, &digits).is_none(),
        "4K bright noisy terrain must NOT be parsed as a Frontline result screen"
    );

    // 2. 4K-upscaled + HDR-brightened (r>=250) real Frontline result frame MUST parse accurately!
    let triumph_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("local_eval")
        .join("dataset")
        .join("frames")
        .join("triumph_1080p.png");
    if !triumph_path.exists() {
        return;
    }
    let Some(ocr) = try_japanese_ocr() else {
        return;
    };
    let img_1080 = image::open(&triumph_path).unwrap().to_rgb8();
    let mut img_4k = image::imageops::resize(&img_1080, 3840, 2160, FilterType::Triangle);
    // Simulate HDR SDR-boost pushing parchment highlights past 250
    for px in img_4k.pixels_mut() {
        px[0] = px[0].saturating_add(16);
        px[1] = px[1].saturating_add(16);
        px[2] = px[2].saturating_add(14);
    }
    let win_4k = allaganeye_core::detect_result_window(&img_4k);
    eprintln!("[4k_hdr] detect_result_window={:?}", win_4k);
    let (obs, _) = parse_result_frame(&img_4k, &ocr, &digits)
        .expect("4K HDR-brightened Frontline result frame should be detected and parsed");
    assert_eq!(obs.rule_id, RuleId::Triumph);
    assert!(
        obs.rows.len() >= 10,
        "expected >=10 rows on 4K frame, got {}",
        obs.rows.len()
    );
    assert_eq!(obs.rows[0].job_id, JobId::VPR);
    assert_eq!(obs.rows[6].job_id, JobId::MNK);

    // 3. 100%-scale Frontline result window (~752px wide) placed inside a 4K (3840x2160) canvas MUST also parse!
    let mut canvas_4k_100 = RgbImage::from_pixel(3840, 2160, Rgb([28, 34, 42]));
    image::imageops::overlay(&mut canvas_4k_100, &img_1080, 960, 540);
    let (obs_100, _) = parse_result_frame(&canvas_4k_100, &ocr, &digits)
        .expect("100%-scale result window inside 4K frame should be detected and parsed");
    assert_eq!(obs_100.rule_id, RuleId::Triumph);
    assert!(obs_100.rows.len() >= 10);
    assert_eq!(obs_100.rows[0].job_id, JobId::VPR);
    assert_eq!(obs_100.rows[6].job_id, JobId::MNK);
}

#[cfg(windows)]
#[test]
fn test_bogus_scorecard_speckles_on_4k_parchment_are_rejected() {
    use allaganeye_core::{parse_result_frame, DigitRecognizer};
    use image::{Rgb, RgbImage};

    let digits = DigitRecognizer::builtin();

    // Smooth parchment-colored 4K panel with random dark speckles inside scorecard zones and zero player rows
    let mut img = RgbImage::from_pixel(3840, 2160, Rgb([232, 222, 202]));
    for i in 0..180u32 {
        let bx = 600 + (i * 157) % 2600;
        let by = 220 + (i * 89) % 320;
        for dy in 0..22 {
            for dx in 0..10 {
                if (dx + dy + i) % 3 != 0 && bx + dx < 3840 && by + dy < 2160 {
                    img.put_pixel(bx + dx, by + dy, Rgb([60, 55, 50]));
                }
            }
        }
    }
    assert!(
        parse_result_frame(&img, &NoopOcr, &digits).is_none(),
        "4K parchment panel with bogus scorecard speckles and zero player rows must be rejected"
    );
}

#[cfg(windows)]
#[test]
fn test_4k_200_breakdown_modal_parses_all_three_gcs() {
    use allaganeye_core::{parse_result_frame, DigitRecognizer, GrandCompany};
    use image::imageops::FilterType;
    use std::path::PathBuf;

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("local_eval")
        .join("dataset")
        .join("frames")
        .join("secure_modal_1080p.png");
    if !path.exists() {
        return;
    }

    let Some(ocr) = try_japanese_ocr() else {
        return;
    };
    let digits = DigitRecognizer::builtin();
    let img_1080 = image::open(&path).unwrap().to_rgb8();
    let img_4k = image::imageops::resize(&img_1080, 3840, 2160, FilterType::Triangle);

    let (obs, meta) = parse_result_frame(&img_4k, &ocr, &digits)
        .expect("4K 200%-scaled breakdown modal frame should parse");
    assert!(
        meta.modal_rect.is_some(),
        "expected modal_rect on 4K 200% breakdown frame"
    );
    let tb = obs
        .team_breakdowns
        .expect("expected parsed team_breakdowns on 4K 200% breakdown frame");
    assert_eq!(tb.len(), 3, "expected all 3 GCs, got {tb:?}");
    assert_eq!(tb[&GrandCompany::Maelstrom].breakdown_total, 1999);
    assert_eq!(tb[&GrandCompany::Adder].breakdown_total, 2344);
    assert_eq!(tb[&GrandCompany::Flames].breakdown_total, 2400);
}

#[cfg(windows)]
#[test]
fn test_window_vertical_calibration_survives_bottom_parchment_distractor() {
    use allaganeye_core::{parse_result_frame, DigitRecognizer, GrandCompany};
    use image::Rgb;
    use std::path::PathBuf;

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("local_eval")
        .join("dataset")
        .join("frames")
        .join("triumph_1080p.png");
    if !path.exists() {
        return;
    }

    let Some(ocr) = try_japanese_ocr() else {
        return;
    };
    let digits = DigitRecognizer::builtin();
    let mut img = image::open(&path).unwrap().to_rgb8();

    // Paint a warm parchment distractor bar below the real result window to simulate win.y drift.
    for y in 735..805 {
        for x in 56..808 {
            img.put_pixel(x, y, Rgb([228, 220, 204]));
        }
    }

    let (obs, meta) = parse_result_frame(&img, &ocr, &digits)
        .expect("result window with bottom parchment distractor should still parse");
    assert!(
        (meta.window_rect.y as i32 - 191).abs() <= 4,
        "expected calibrated win.y near 191, got {:?}",
        meta.window_rect
    );
    assert_eq!(obs.team_cards.len(), 3, "cards={:?}", obs.team_cards);
    assert_eq!(
        obs.team_cards
            .iter()
            .find(|c| c.gc == GrandCompany::Maelstrom)
            .unwrap()
            .score,
        1384
    );
    assert_eq!(
        obs.team_cards
            .iter()
            .find(|c| c.gc == GrandCompany::Adder)
            .unwrap()
            .score,
        1400
    );
    assert_eq!(
        obs.team_cards
            .iter()
            .find(|c| c.gc == GrandCompany::Flames)
            .unwrap()
            .score,
        1104
    );
    assert_eq!(obs.duration_sec, Some(924));
    assert!(obs.scroll.expect("expected scroll reading").position <= 0.03);
}

#[cfg(windows)]
#[test]
fn test_4k_200_offcenter_window_with_tall_modal_and_parse_speed() {
    use allaganeye_core::{parse_result_frame, DigitRecognizer, GrandCompany};
    use image::{imageops::FilterType, Rgb, RgbImage};
    use std::path::PathBuf;
    use std::time::Instant;

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("local_eval")
        .join("dataset")
        .join("frames")
        .join("secure_modal_1080p.png");
    if !path.exists() {
        return;
    }

    let Some(ocr) = try_japanese_ocr() else {
        return;
    };
    let digits = DigitRecognizer::builtin();
    let img_1080 = image::open(&path).unwrap().to_rgb8();
    let img_4k_full = image::imageops::resize(&img_1080, 3840, 2160, FilterType::Triangle);

    // Crop the 2x-upscaled result window (~1536x1128) and place it off-center on a dark 4K canvas
    let mut canvas = RgbImage::from_pixel(3840, 2160, Rgb([28, 30, 34]));
    let win_crop = image::imageops::crop_imm(&img_4k_full, 922, 146, 1536, 1128).to_image();
    image::imageops::overlay(&mut canvas, &win_crop, 336, 456);

    // Extend the dark modal downward so it covers ~55% of win.h (reproducing the live 4K modal-split failure)
    for y in (456 + 890)..(456 + 1090) {
        for x in (336 + 242)..(336 + 1300) {
            canvas.put_pixel(x, y, Rgb([42, 42, 46]));
        }
    }

    let t0 = Instant::now();
    let (obs, meta) = parse_result_frame(&canvas, &ocr, &digits)
        .expect("off-center 4K 200% result window with tall breakdown modal should parse");
    let parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "[4k_200_offcenter_tall_modal] parse_ms={parse_ms:.1} win={:?} modal={:?}",
        meta.window_rect, meta.modal_rect
    );

    assert!(
        meta.modal_rect.is_some(),
        "expected modal_rect on off-center 4K 200% tall modal frame"
    );
    let tb = obs
        .team_breakdowns
        .expect("expected parsed team_breakdowns on off-center 4K 200% tall modal frame");
    assert_eq!(tb.len(), 3, "expected all 3 GCs, got {tb:?}");
    assert_eq!(tb[&GrandCompany::Maelstrom].breakdown_total, 1999);
    assert_eq!(tb[&GrandCompany::Adder].breakdown_total, 2344);
    assert_eq!(tb[&GrandCompany::Flames].breakdown_total, 2400);
}
