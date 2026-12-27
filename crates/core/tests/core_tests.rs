use allaganeye_core::{
    classify_gc_from_rgb, compute_match_fingerprint, detect_breakdown_modal,
    detect_breakdown_modal_on_screen_fallback, detect_result_window, detect_scrollbar_position,
    detect_table_rows, detect_ui_theme, generate_ulid, is_valid_ulid, normalize_home_world,
    normalize_panel_to_dark_on_light, parse_breakdown_words_in_box, verify_match, AllianceLetter,
    CollectionMode, DigitRecognizer, FilterTab, FrameObservation, GrandCompany, IconMatcher, JobId,
    MatchCollector, ObservedRow, OcrWord, Rect, RuleId, ScrollState, TeamBreakdown, TeamScore,
    UiTheme, ValidationStatus, WarningCode,
};
use image::{GrayImage, Luma, Rgb, RgbImage};
use std::collections::HashMap;
use std::path::Path;

fn make_valid_secure_breakdowns() -> (Vec<TeamScore>, HashMap<GrandCompany, TeamBreakdown>) {
    let cards = vec![
        TeamScore {
            gc: GrandCompany::Maelstrom,
            rank: 3,
            score: 1999,
            score_max: 2400,
            breakdown: None,
        },
        TeamScore {
            gc: GrandCompany::Adder,
            rank: 2,
            score: 2344,
            score_max: 2400,
            breakdown: None,
        },
        TeamScore {
            gc: GrandCompany::Flames,
            rank: 1,
            score: 2400,
            score_max: 2400,
            breakdown: None,
        },
    ];
    let mut bd = HashMap::new();
    bd.insert(
        GrandCompany::Maelstrom,
        TeamBreakdown {
            pts_occupation: 1510,
            pts_kills: 520,
            pts_objectives: Some(779),
            pts_ko_loss: -810,
            breakdown_total: 1999,
        },
    );
    bd.insert(
        GrandCompany::Adder,
        TeamBreakdown {
            pts_occupation: 1436,
            pts_kills: 1230,
            pts_objectives: Some(338),
            pts_ko_loss: -660,
            breakdown_total: 2344,
        },
    );
    bd.insert(
        GrandCompany::Flames,
        TeamBreakdown {
            pts_occupation: 2093,
            pts_kills: 550,
            pts_objectives: Some(627),
            pts_ko_loss: -870,
            breakdown_total: 2400,
        },
    );
    (cards, bd)
}

fn synthetic_players(count: usize, rule: RuleId) -> Vec<ObservedRow> {
    let gcs = [
        GrandCompany::Maelstrom,
        GrandCompany::Adder,
        GrandCompany::Flames,
    ];
    let worlds = ["Belias", "Shinryu", "Mandragora", "Valefor", "Yojimbo"];
    (0..count)
        .map(|i| {
            let gc = gcs[i % 3];
            let (pvp, obj) = if rule == RuleId::Shatter {
                (300_000 + (i as u64) * 5000, Some(250_000u64))
            } else {
                (500_000 + (i as u64) * 4000, None)
            };
            ObservedRow {
                is_pinned_self_row: false,
                character_name: format!("Player{:02} Test", i),
                home_world: worlds[i % worlds.len()].to_string(),
                gc,
                alliance: Some(AllianceLetter::A),
                job_id: JobId::ALL_JOBS[i % JobId::ALL_JOBS.len()],
                kills: 3,
                deaths: 3,
                assists: 18,
                damage_to_players: pvp,
                damage_to_objects: obj,
                damage_taken: 500_000 + (i as u64) * 4000,
                healing: 300_000,
                occupations: if rule.has_occupations() {
                    Some(2)
                } else {
                    None
                },
                hold_time_sec: if rule.has_hold_time() { Some(45) } else { None },
                confidence: 0.95,
                occluded: false,
            }
        })
        .collect()
}

#[test]
fn test_full_collection_scroll_stitching_verifies_and_drops_other_names() {
    let (cards, bd) = make_valid_secure_breakdowns();
    let players = synthetic_players(68, RuleId::Secure); // 68 players (<72 mid-leave allowed!)
    let mut collector = MatchCollector::new(
        RuleId::Secure,
        GrandCompany::Maelstrom,
        None,
        None,
        Some("7.4".to_string()),
    );

    // Frame 0: open breakdown modal first (order-independent!) + self pinned row
    let mut self_row = players[0].clone();
    self_row.is_pinned_self_row = true;
    collector.observe_frame(FrameObservation {
        rule_id: RuleId::Secure,
        own_gc: GrandCompany::Maelstrom,
        duration_sec: Some(868),
        team_cards: cards.clone(),
        team_breakdowns: Some(bd),
        scroll: None,
        rows: vec![self_row.clone()],
    });

    // Scroll from 0% to 100% with 5-row step (5-row overlap on 10-row window!)
    let total_steps = (players.len() - 10) / 5 + 1;
    for step in 0..=total_steps {
        let start = (step * 5).min(players.len() - 10);
        let pos = start as f32 / (players.len() - 10) as f32;
        let mut frame_rows = vec![self_row.clone()];
        frame_rows.extend_from_slice(&players[start..start + 10]);
        collector.observe_frame(FrameObservation {
            rule_id: RuleId::Secure,
            own_gc: GrandCompany::Maelstrom,
            duration_sec: Some(868),
            team_cards: cards.clone(),
            team_breakdowns: None,
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: pos,
                thumb_ratio: 10.0 / 68.0,
            }),
            rows: frame_rows,
        });
    }

    let finalized = collector.finalize();
    assert_eq!(finalized.collection_mode, CollectionMode::Full);
    assert_eq!(finalized.validation_status, ValidationStatus::Verified);
    assert!(finalized.warnings.is_empty(), "{:?}", finalized.warnings);
    assert_eq!(finalized.participants.len(), 68);
    assert!(finalized.fingerprint.is_some());

    // Privacy invariant: serialized FinalizedMatch must NEVER contain other players' names!
    let json = serde_json::to_string(&finalized).unwrap();
    assert!(!json.contains("Player01 Test"));
    assert!(!json.contains("Player67 Test"));

    // Upload payload invariant: must NOT even contain self character name or home world!
    let payload = finalized.to_anonymous_upload_payload("0.1.0").unwrap();
    let payload_json = serde_json::to_string(&payload).unwrap();
    assert!(!payload_json.contains("Player00 Test"));
    assert!(!payload_json.contains("Belias"));
}

#[test]
fn test_fast_scroll_gap_blocks_upload_with_warning() {
    let (cards, bd) = make_valid_secure_breakdowns();
    let players = synthetic_players(72, RuleId::Secure);
    let mut collector =
        MatchCollector::new(RuleId::Secure, GrandCompany::Maelstrom, None, None, None);

    // Jump straight from 0..10 to 62..72 (0 overlap -> gap!)
    let mut r0 = players[0].clone();
    r0.is_pinned_self_row = true;
    for (start, pos) in [(0usize, 0.0f32), (62usize, 1.0f32)] {
        let mut rows = vec![r0.clone()];
        rows.extend_from_slice(&players[start..start + 10]);
        collector.observe_frame(FrameObservation {
            rule_id: RuleId::Secure,
            own_gc: GrandCompany::Maelstrom,
            duration_sec: Some(868),
            team_cards: cards.clone(),
            team_breakdowns: Some(bd.clone()),
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: pos,
                thumb_ratio: 10.0 / 72.0,
            }),
            rows,
        });
    }

    let finalized = collector.finalize();
    assert_eq!(finalized.validation_status, ValidationStatus::Warning);
    assert!(finalized
        .warnings
        .iter()
        .any(|w| w.code == WarningCode::ScrollGapDetected));
    // Must NEVER produce an upload payload when warning is present
    assert!(finalized.to_anonymous_upload_payload("0.1.0").is_none());
}

#[test]
fn test_one_digit_breakdown_error_is_caught_by_math_verifier() {
    let (cards, mut bd) = make_valid_secure_breakdowns();
    // Corrupt 1 digit: 1510 -> 1511
    bd.get_mut(&GrandCompany::Maelstrom).unwrap().pts_occupation = 1511;

    let players = synthetic_players(72, RuleId::Secure);
    let mut collector =
        MatchCollector::new(RuleId::Secure, GrandCompany::Maelstrom, None, None, None);
    let mut r0 = players[0].clone();
    r0.is_pinned_self_row = true;
    for step in 0..=13 {
        let start = (step * 5).min(62);
        let mut rows = vec![r0.clone()];
        rows.extend_from_slice(&players[start..start + 10]);
        collector.observe_frame(FrameObservation {
            rule_id: RuleId::Secure,
            own_gc: GrandCompany::Maelstrom,
            duration_sec: Some(868),
            team_cards: cards.clone(),
            team_breakdowns: Some(bd.clone()),
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: start as f32 / 62.0,
                thumb_ratio: 10.0 / 72.0,
            }),
            rows,
        });
    }

    let finalized = collector.finalize();
    assert_eq!(finalized.validation_status, ValidationStatus::Warning);
    assert!(finalized
        .warnings
        .iter()
        .any(|w| w.code == WarningCode::BreakdownSumMismatch));
    assert!(finalized.to_anonymous_upload_payload("0.1.0").is_none());
}

#[test]
fn test_fingerprint_identical_across_different_own_gc_and_clock() {
    let (cards, bd) = make_valid_secure_breakdowns();
    let players = synthetic_players(36, RuleId::Secure);

    let build_for = |own_gc: GrandCompany, self_idx: usize| {
        let mut c = MatchCollector::new(RuleId::Secure, own_gc, None, None, None);
        let mut self_r = players[self_idx].clone();
        self_r.is_pinned_self_row = true;
        for step in 0..=6 {
            let start = (step * 5).min(26);
            let mut rows = vec![self_r.clone()];
            rows.extend_from_slice(&players[start..start + 10]);
            c.observe_frame(FrameObservation {
                rule_id: RuleId::Secure,
                own_gc,
                duration_sec: Some(868),
                team_cards: cards.clone(),
                team_breakdowns: Some(bd.clone()),
                scroll: Some(ScrollState {
                    tab: FilterTab::All,
                    sort_signature: 1,
                    position: start as f32 / 26.0,
                    thumb_ratio: 10.0 / 36.0,
                }),
                rows,
            });
        }
        c.finalize()
    };

    let m1 = build_for(GrandCompany::Maelstrom, 0);
    let m2 = build_for(GrandCompany::Flames, 2);
    assert_eq!(m1.validation_status, ValidationStatus::Verified);
    assert_eq!(m2.validation_status, ValidationStatus::Verified);
    assert_eq!(
        compute_match_fingerprint(&m1),
        compute_match_fingerprint(&m2)
    );
}

#[test]
fn test_draw_rank_consistency_accepted() {
    let cards = vec![
        TeamScore {
            gc: GrandCompany::Maelstrom,
            rank: 1,
            score: 1400,
            score_max: 1400,
            breakdown: Some(TeamBreakdown {
                pts_occupation: 1200,
                pts_kills: 400,
                pts_objectives: None,
                pts_ko_loss: -200,
                breakdown_total: 1400,
            }),
        },
        TeamScore {
            gc: GrandCompany::Adder,
            rank: 1,
            score: 1400,
            score_max: 1400,
            breakdown: Some(TeamBreakdown {
                pts_occupation: 1100,
                pts_kills: 500,
                pts_objectives: None,
                pts_ko_loss: -200,
                breakdown_total: 1400,
            }),
        },
        TeamScore {
            gc: GrandCompany::Flames,
            rank: 3,
            score: 900,
            score_max: 1400,
            breakdown: Some(TeamBreakdown {
                pts_occupation: 800,
                pts_kills: 300,
                pts_objectives: None,
                pts_ko_loss: -200,
                breakdown_total: 900,
            }),
        },
    ];
    let mut c = MatchCollector::new(RuleId::Triumph, GrandCompany::Adder, None, None, None);
    let players = synthetic_players(30, RuleId::Triumph);
    let mut r0 = players[0].clone();
    r0.is_pinned_self_row = true;
    for step in 0..=4 {
        let start = (step * 5).min(20);
        let mut rows = vec![r0.clone()];
        rows.extend_from_slice(&players[start..start + 10]);
        c.observe_frame(FrameObservation {
            rule_id: RuleId::Triumph,
            own_gc: GrandCompany::Adder,
            duration_sec: Some(900),
            team_cards: cards.clone(),
            team_breakdowns: Some(
                cards
                    .iter()
                    .map(|t| (t.gc, t.breakdown.clone().unwrap()))
                    .collect(),
            ),
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: start as f32 / 20.0,
                thumb_ratio: 10.0 / 30.0,
            }),
            rows,
        });
    }
    let finalized = c.finalize();
    assert!(finalized.is_draw);
    assert!(verify_match(&finalized).passed);
}

#[test]
fn test_four_ui_themes_detection_and_normalization() {
    let make_panel = |bg: [u8; 3], fg: [u8; 3]| {
        let mut img = RgbImage::from_pixel(120, 80, Rgb(bg));
        for y in 30..50 {
            for x in 40..80 {
                img.put_pixel(x, y, Rgb(fg));
            }
        }
        img
    };

    let dark = make_panel([42, 42, 44], [220, 220, 220]);
    let light = make_panel([230, 224, 210], [45, 38, 32]);
    let classic = make_panel([32, 36, 48], [235, 235, 240]);
    let clear_blue = make_panel([24, 52, 88], [240, 245, 255]);

    assert_eq!(detect_ui_theme(&dark), UiTheme::Dark);
    assert_eq!(detect_ui_theme(&light), UiTheme::Light);
    assert_eq!(detect_ui_theme(&classic), UiTheme::Classic);
    assert_eq!(detect_ui_theme(&clear_blue), UiTheme::ClearBlue);

    // After normalization, ALL 4 themes have dark ink (<80) on bright background (>180)
    for img in [&dark, &light, &classic, &clear_blue] {
        let (_, norm) = normalize_panel_to_dark_on_light(img);
        let bg_luma = norm.get_pixel(5, 5)[0];
        let fg_luma = norm.get_pixel(50, 40)[0];
        assert!(bg_luma > 180, "bg_luma={}", bg_luma);
        assert!(fg_luma < 80, "fg_luma={}", fg_luma);
    }
}

#[test]
fn test_icon_gc_world_and_scrollbar_helpers() {
    assert_eq!(
        classify_gc_from_rgb(185, 50, 55),
        Some(GrandCompany::Maelstrom)
    );
    assert_eq!(
        classify_gc_from_rgb(190, 165, 55),
        Some(GrandCompany::Adder)
    );
    assert_eq!(
        classify_gc_from_rgb(55, 95, 185),
        Some(GrandCompany::Flames)
    );
    assert_eq!(normalize_home_world("Be1ias"), "Belias");
    assert_eq!(normalize_home_world("Mandragora"), "Mandragora");

    // Scrollbar thumb at top vs bottom
    let mut track_img = GrayImage::from_pixel(10, 100, Luma([220]));
    for y in 0..20 {
        for x in 0..10 {
            track_img.put_pixel(x, y, Luma([120]));
        }
    }
    let top_rd = detect_scrollbar_position(
        &track_img,
        Rect {
            x: 0,
            y: 0,
            w: 10,
            h: 100,
        },
    )
    .unwrap();
    assert!(top_rd.position <= 0.03);

    let mut bot_img = GrayImage::from_pixel(10, 100, Luma([220]));
    for y in 80..100 {
        for x in 0..10 {
            bot_img.put_pixel(x, y, Luma([120]));
        }
    }
    let bot_rd = detect_scrollbar_position(
        &bot_img,
        Rect {
            x: 0,
            y: 0,
            w: 10,
            h: 100,
        },
    )
    .unwrap();
    assert!(bot_rd.position >= 0.97);

    // IconMatcher sanity
    let p_pld = RgbImage::from_pixel(16, 16, Rgb([40, 80, 200]));
    let mut p_war = RgbImage::from_pixel(16, 16, Rgb([200, 50, 50]));
    for y in 4..12 {
        for x in 4..12 {
            p_war.put_pixel(x, y, Rgb([250, 240, 240]));
        }
    }
    let matcher = IconMatcher::new(vec![
        (JobId::PLD, IconMatcher::patch_to_vec(&p_pld)),
        (JobId::WAR, IconMatcher::patch_to_vec(&p_war)),
    ]);
    let (matched, score) = matcher.match_job(&p_war);
    assert_eq!(matched, JobId::WAR);
    assert!(score > 0.95);
}

#[test]
fn test_local_eval_dataset_regression_if_present() {
    let ds_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("local_eval")
        .join("dataset");
    let gt_path = ds_dir.join("ground_truth.json");
    if !gt_path.exists() {
        // Skipped cleanly on fresh clone without local_eval/
        return;
    }

    let gt_text = std::fs::read_to_string(&gt_path).unwrap();
    let gt: serde_json::Value = serde_json::from_str(&gt_text).unwrap();
    let samples = gt["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 5);

    for s in samples {
        let id = s["id"].as_str().unwrap();
        let img_path = ds_dir.join(s["file"].as_str().unwrap());
        let rgb = image::open(&img_path).unwrap().to_rgb8();

        let win = detect_result_window(&rgb)
            .unwrap_or_else(|| panic!("failed to detect result window for {}", id));
        assert!(win.w >= 650 && win.h >= 400, "{}: {:?}", id, win);

        let rows = detect_table_rows(&rgb, win);
        if id == "secure_modal_1080p" {
            assert!(
                rows.len() >= 3,
                "{}: expected >=3 unoccluded bands, got {}",
                id,
                rows.len()
            );
            let modal = detect_breakdown_modal(&rgb, win)
                .expect("expected dark breakdown modal in secure_modal_1080p");
            let crop =
                image::imageops::crop_imm(&rgb, modal.x, modal.y, modal.w, modal.h).to_image();
            let (theme, _) = normalize_panel_to_dark_on_light(&crop);
            assert_eq!(theme, UiTheme::Dark);
        } else {
            assert!(
                rows.len() >= 10,
                "{}: expected >=10 table rows, got {}",
                id,
                rows.len()
            );
        }
    }

    // Verify DigitRecognizer trains cleanly on triumph_1080p Row 0 and recognizes Seize 1080p Row 0
    let tr_rgb = image::open(ds_dir.join("frames/triumph_1080p.png"))
        .unwrap()
        .to_rgb8();
    let tr_gray = image::DynamicImage::ImageRgb8(tr_rgb.clone()).to_luma8();
    let tr_win = detect_result_window(&tr_rgb).unwrap();
    let tr_rows = detect_table_rows(&tr_rgb, tr_win);
    let r0 = tr_rows[1]; // Band 0 = header, Band 1 = Row 0 pinned self

    let mut train_samples = Vec::new();
    for (cx, cw, label) in [
        (435u32, 115u32, "1465344"),
        (555u32, 115u32, "1309571"),
        (675u32, 115u32, "1511456"),
        (398u32, 32u32, "28"),
    ] {
        let boxes = DigitRecognizer::segment_glyphs(
            &tr_gray,
            Rect {
                x: cx,
                y: r0.y,
                w: cw,
                h: r0.h,
            },
        );
        assert_eq!(boxes.len(), label.len(), "segment mismatch for {}", label);
        for (b, ch) in boxes.into_iter().zip(label.chars()) {
            train_samples.push((ch, &tr_gray, b));
        }
    }
    let rec = DigitRecognizer::train_from_samples(&train_samples);
    let (pred, conf) = rec.recognize_cell(
        &tr_gray,
        Rect {
            x: 435,
            y: r0.y,
            w: 115,
            h: r0.h,
        },
    );
    assert_eq!(pred, "1465344");
    assert!(conf > 0.72, "conf={}", conf);
}

#[test]
fn test_ulid_and_ingest_payload_contract_all_rules_and_unknown_job_block() {
    let ulid = generate_ulid();
    assert!(is_valid_ulid(&ulid), "generated invalid ULID: {}", ulid);
    assert!(!is_valid_ulid("not-a-ulid"));
    assert!(!is_valid_ulid("01ARZ3NDEKTSV4RRFFQ69G5FAU")); // 'U' is forbidden in Crockford Base32
    assert!(!is_valid_ulid("01arz3ndektsv4rrffq69g5fav")); // lowercase forbidden

    for rule in [
        RuleId::Secure,
        RuleId::Seize,
        RuleId::Shatter,
        RuleId::Triumph,
        RuleId::Naadam,
    ] {
        let max = rule.score_max();
        let has_obj = matches!(rule, RuleId::Secure | RuleId::Shatter);
        let cards = vec![
            TeamScore {
                gc: GrandCompany::Maelstrom,
                rank: 1,
                score: max,
                score_max: max,
                breakdown: None,
            },
            TeamScore {
                gc: GrandCompany::Adder,
                rank: 2,
                score: max - 100,
                score_max: max,
                breakdown: None,
            },
            TeamScore {
                gc: GrandCompany::Flames,
                rank: 3,
                score: max - 200,
                score_max: max,
                breakdown: None,
            },
        ];
        let mut bd = HashMap::new();
        for (gc, sc) in [
            (GrandCompany::Maelstrom, max as i32),
            (GrandCompany::Adder, (max - 100) as i32),
            (GrandCompany::Flames, (max - 200) as i32),
        ] {
            let obj = if has_obj { Some(120) } else { None };
            bd.insert(
                gc,
                TeamBreakdown {
                    pts_occupation: sc - 100 - obj.unwrap_or(0),
                    pts_kills: 200,
                    pts_objectives: obj,
                    pts_ko_loss: -100,
                    breakdown_total: sc,
                },
            );
        }

        let players = synthetic_players(30, rule);
        let mut self_r = players[0].clone();
        self_r.is_pinned_self_row = true;

        let mut col = MatchCollector::new(
            rule,
            GrandCompany::Maelstrom,
            None,
            None,
            Some("7.4".to_string()),
        );
        for step in 0..=4 {
            let start = (step * 5).min(20);
            let mut fr = vec![self_r.clone()];
            fr.extend_from_slice(&players[start..start + 10]);
            col.observe_frame(FrameObservation {
                rule_id: rule,
                own_gc: GrandCompany::Maelstrom,
                duration_sec: Some(900),
                team_cards: cards.clone(),
                team_breakdowns: Some(bd.clone()),
                scroll: Some(ScrollState {
                    tab: FilterTab::All,
                    sort_signature: 1,
                    position: start as f32 / 20.0,
                    thumb_ratio: 10.0 / 30.0,
                }),
                rows: fr,
            });
        }

        let m = col.finalize();
        assert_eq!(m.validation_status, ValidationStatus::Verified);
        assert!(is_valid_ulid(&m.match_id));

        let payload = m
            .to_anonymous_upload_payload("0.1.0")
            .expect("expected valid ingest payload");
        assert_eq!(payload.schema_version, 1);
        assert_eq!(payload.matches.len(), 1);
        let mp = &payload.matches[0];
        assert_eq!(mp.patch, "7.4");
        assert_eq!(mp.coverage, "full");
        assert_eq!(mp.team_size, Some(24));
        assert_eq!(mp.own_team_slot, Some(1));
        assert_eq!(mp.teams.len(), 3);
        assert_eq!(mp.teams[0].alliance, "maelstrom");
        assert_eq!(mp.teams[1].alliance, "twin_adder");
        assert_eq!(mp.teams[2].alliance, "immortal_flames");
        assert_eq!(mp.teams[0].ko_point_losses, Some(100));

        match rule {
            RuleId::Secure => {
                assert_eq!(mp.teams[0].drone_points, Some(120));
                assert_eq!(mp.teams[0].ice_points, None);
                assert_eq!(mp.players[0].damage_dealt_players, None);
                assert_eq!(mp.players[0].damage_dealt_objects, None);
                assert_eq!(mp.players[0].objectives[0].metric, "flag_captures");
            }
            RuleId::Seize => {
                assert_eq!(mp.teams[0].drone_points, None);
                assert_eq!(mp.teams[0].ice_points, None);
                assert_eq!(mp.players[0].damage_dealt_objects, Some(0));
                assert_eq!(mp.players[0].objectives[0].metric, "tomelith_captures");
            }
            RuleId::Shatter => {
                assert_eq!(mp.teams[0].drone_points, None);
                assert_eq!(mp.teams[0].ice_points, Some(120));
                assert_eq!(
                    mp.players[0].damage_dealt,
                    mp.players[0].damage_dealt_players.unwrap()
                        + mp.players[0].damage_dealt_objects.unwrap()
                );
                assert!(mp.players[0].objectives.is_empty());
            }
            RuleId::Triumph => {
                assert_eq!(mp.players[0].damage_dealt_objects, Some(0));
                assert_eq!(mp.players[0].occupations, None);
                assert!(mp.players[0].objectives.is_empty());
            }
            RuleId::Naadam => {
                assert_eq!(mp.players[0].damage_dealt_objects, Some(0));
                assert_eq!(mp.players[0].occupations, Some(45));
                assert_eq!(mp.players[0].objectives[0].metric, "ovoo_claim_time");
                assert_eq!(mp.players[0].objectives[0].value, 45);
            }
        }

        // Strict allowlist check: forbidden keys must NEVER appear
        let raw_json = serde_json::to_string(&payload).unwrap();
        for forbidden in [
            "isSelf",
            "fingerprint",
            "scoreMax",
            "isDraw",
            "Player00",
            "Belias",
            "\"source\"",
        ] {
            assert!(
                !raw_json.contains(forbidden),
                "forbidden field {} leaked into ingest payload: {}",
                forbidden,
                raw_json
            );
        }

        // Missing patch_version must block upload payload creation
        let mut no_patch = m.clone();
        no_patch.patch_version = None;
        assert!(no_patch.to_anonymous_upload_payload("0.1.0").is_none());
    }

    // JobId::Unknown must trigger UnknownJobDetected warning and block upload
    let (cards, bd) = make_valid_secure_breakdowns();
    let mut players = synthetic_players(30, RuleId::Secure);
    players[5].job_id = JobId::Unknown;
    let mut self_r = players[0].clone();
    self_r.is_pinned_self_row = true;
    let mut col = MatchCollector::new(
        RuleId::Secure,
        GrandCompany::Maelstrom,
        None,
        None,
        Some("7.4".to_string()),
    );
    for step in 0..=4 {
        let start = (step * 5).min(20);
        let mut fr = vec![self_r.clone()];
        fr.extend_from_slice(&players[start..start + 10]);
        col.observe_frame(FrameObservation {
            rule_id: RuleId::Secure,
            own_gc: GrandCompany::Maelstrom,
            duration_sec: Some(868),
            team_cards: cards.clone(),
            team_breakdowns: Some(bd.clone()),
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: start as f32 / 20.0,
                thumb_ratio: 10.0 / 30.0,
            }),
            rows: fr,
        });
    }
    let m_unk = col.finalize();
    assert_eq!(m_unk.validation_status, ValidationStatus::Warning);
    assert!(m_unk
        .warnings
        .iter()
        .any(|w| w.code == WarningCode::UnknownJobDetected));
    assert!(m_unk.to_anonymous_upload_payload("0.1.0").is_none());
}

#[test]
fn test_detect_scrollbar_uniform_track_returns_none() {
    let flat = GrayImage::from_pixel(10, 100, Luma([215]));
    assert!(detect_scrollbar_position(
        &flat,
        Rect {
            x: 0,
            y: 0,
            w: 10,
            h: 100,
        },
    )
    .is_none());
}

#[test]
fn test_no_scroll_jitter_and_sort_stays_lite_with_single_self_and_dedup() {
    let (cards, _) = make_valid_secure_breakdowns();
    let players = synthetic_players(24, RuleId::Secure);
    let mut self_r = players[0].clone();
    self_r.is_pinned_self_row = true;

    let mut self_flicker = self_r.clone();
    self_flicker.character_name = "P1ayer00 Test".to_string();

    let mut p1_flicker = players[1].clone();
    p1_flicker.character_name = "P1ayer01 Test".to_string();

    let mut col = MatchCollector::new(
        RuleId::Secure,
        GrandCompany::Maelstrom,
        None,
        None,
        Some("7.4".to_string()),
    );

    // Frame 1: top (0.00) with valid scorecards
    let mut f1 = vec![self_r.clone()];
    f1.extend_from_slice(&players[0..10]);
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Secure,
        own_gc: GrandCompany::Maelstrom,
        duration_sec: Some(868),
        team_cards: cards.clone(),
        team_breakdowns: None,
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 0.00,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: f1,
    });

    // Frame 2: minor jitter (0.04) + OCR 1-char flicker on self & another player
    let mut f2 = vec![self_flicker];
    f2.push(p1_flicker);
    f2.extend_from_slice(&players[2..10]);
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Secure,
        own_gc: GrandCompany::Maelstrom,
        duration_sec: Some(868),
        team_cards: cards.clone(),
        team_breakdowns: None,
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 0.04,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: f2,
    });

    // Frame 3: sort changed showing disjoint 10 rows at jittered position (0.01) + empty fade cards
    let mut f3 = vec![self_r.clone()];
    f3.extend_from_slice(&players[12..22]);
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Secure,
        own_gc: GrandCompany::Maelstrom,
        duration_sec: Some(868),
        team_cards: vec![],
        team_breakdowns: None,
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 2,
            position: 0.01,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: f3,
    });

    // Frame 4: all-zero fade frame must NOT overwrite valid team scores
    let zero_cards = GrandCompany::ALL
        .iter()
        .map(|&gc| TeamScore {
            gc,
            rank: 1,
            score: 0,
            score_max: 2400,
            breakdown: None,
        })
        .collect();
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Secure,
        own_gc: GrandCompany::Maelstrom,
        duration_sec: None,
        team_cards: zero_cards,
        team_breakdowns: None,
        scroll: None,
        rows: vec![],
    });

    let finalized = col.finalize();
    assert_eq!(finalized.collection_mode, CollectionMode::Lite);
    assert_eq!(finalized.validation_status, ValidationStatus::LiteOnly);
    assert_eq!(finalized.participants.len(), 1);
    assert_eq!(
        finalized.participants.iter().filter(|p| p.is_self).count(),
        1
    );
    assert_eq!(
        finalized
            .teams
            .iter()
            .find(|t| t.gc == GrandCompany::Flames)
            .unwrap()
            .score,
        2400
    );
    assert_eq!(
        finalized
            .teams
            .iter()
            .find(|t| t.gc == GrandCompany::Adder)
            .unwrap()
            .score,
        2344
    );
    assert_eq!(
        finalized
            .teams
            .iter()
            .find(|t| t.gc == GrandCompany::Maelstrom)
            .unwrap()
            .score,
        1999
    );
}

#[test]
fn test_ocr_name_flicker_deduplicates_participants_in_full_mode() {
    let (cards, bd) = make_valid_secure_breakdowns();
    let players = synthetic_players(24, RuleId::Secure);
    let mut self_r = players[0].clone();
    self_r.is_pinned_self_row = true;

    let mut col = MatchCollector::new(
        RuleId::Secure,
        GrandCompany::Maelstrom,
        None,
        None,
        Some("7.4".to_string()),
    );

    for step in 0..=3 {
        let start = (step * 5).min(14);
        let mut fr = Vec::new();
        let mut self_step = self_r.clone();
        if step % 2 == 1 {
            self_step.character_name = "P1ayer00 Test".to_string();
        }
        fr.push(self_step);
        for mut p in players[start..start + 10].iter().cloned() {
            if step % 2 == 1 {
                p.character_name = p.character_name.replace('l', "1");
            }
            fr.push(p);
        }
        col.observe_frame(FrameObservation {
            rule_id: RuleId::Secure,
            own_gc: GrandCompany::Maelstrom,
            duration_sec: Some(868),
            team_cards: cards.clone(),
            team_breakdowns: Some(bd.clone()),
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: start as f32 / 14.0,
                thumb_ratio: 10.0 / 24.0,
            }),
            rows: fr,
        });
    }

    let finalized = col.finalize();
    assert_eq!(finalized.collection_mode, CollectionMode::Full);
    assert_eq!(finalized.participants.len(), 24);
    assert_eq!(
        finalized.participants.iter().filter(|p| p.is_self).count(),
        1
    );
}

#[test]
fn test_detect_breakdown_modal_rejects_short_exit_dialog_and_accepts_tall_breakdown() {
    let win = Rect {
        x: 0,
        y: 0,
        w: 1508,
        h: 1108,
    };

    // 1. Short wide exit confirmation dialog (830x214) must be rejected
    let mut exit_img = RgbImage::from_pixel(1508, 1108, Rgb([232, 226, 210]));
    for y in 533..(533 + 214) {
        for x in 339..(339 + 830) {
            exit_img.put_pixel(x, y, Rgb([42, 42, 44]));
        }
    }
    assert!(
        detect_breakdown_modal(&exit_img, win).is_none(),
        "short wide exit confirmation dialog must NOT be detected as breakdown modal"
    );

    // 2. Tall team breakdown modal (900x400) must be accepted
    let mut bd_img = RgbImage::from_pixel(1508, 1108, Rgb([232, 226, 210]));
    for y in 440..(440 + 400) {
        for x in 304..(304 + 900) {
            bd_img.put_pixel(x, y, Rgb([42, 42, 44]));
        }
    }
    let rect =
        detect_breakdown_modal(&bd_img, win).expect("tall dark breakdown modal should be detected");
    assert!(rect.w >= 890 && rect.h >= 395, "{rect:?}");
}

#[test]
fn test_scrollbar_detects_narrow_72_player_thumb_at_top_and_bottom() {
    let track = Rect {
        x: 0,
        y: 0,
        w: 10,
        h: 400,
    };

    // 72-player thumb is ~7.5% of track height (30px / 400px); 10th percentile would miss it completely.
    let mut top_img = GrayImage::from_pixel(10, 400, Luma([225]));
    for y in 0..30 {
        for x in 0..10 {
            top_img.put_pixel(x, y, Luma([192]));
        }
    }
    let top_rd = detect_scrollbar_position(&top_img, track).expect("top 72p thumb must be found");
    assert!(top_rd.position <= 0.02, "top_rd={top_rd:?}");
    assert!((top_rd.thumb_ratio - 0.075).abs() < 0.01);

    let mut bot_img = GrayImage::from_pixel(10, 400, Luma([225]));
    for y in 370..400 {
        for x in 0..10 {
            bot_img.put_pixel(x, y, Luma([192]));
        }
    }
    let bot_rd =
        detect_scrollbar_position(&bot_img, track).expect("bottom 72p thumb must be found");
    assert!(bot_rd.position >= 0.98, "bot_rd={bot_rd:?}");
    assert!((bot_rd.thumb_ratio - 0.075).abs() < 0.01);
}

#[test]
fn test_unknown_job_from_clipped_frames_never_outvotes_recognized_job() {
    let (cards, bd) = make_valid_secure_breakdowns();
    let players = synthetic_players(24, RuleId::Secure);
    let mut self_r = players[0].clone();
    self_r.is_pinned_self_row = true;

    // Case A: 3 Unknown frames + 1 recognized SAM frame -> resolves to SAM (Verified, zero warnings)
    let mut col = MatchCollector::new(
        RuleId::Secure,
        GrandCompany::Maelstrom,
        None,
        None,
        Some("7.4".to_string()),
    );
    for step in 0..=3 {
        let start = (step * 5).min(14);
        let mut fr = vec![self_r.clone()];
        for mut p in players[start..start + 10].iter().cloned() {
            if p.character_name == players[10].character_name {
                p.job_id = if step == 2 {
                    JobId::SAM
                } else {
                    JobId::Unknown
                };
            }
            fr.push(p);
        }
        col.observe_frame(FrameObservation {
            rule_id: RuleId::Secure,
            own_gc: GrandCompany::Maelstrom,
            duration_sec: Some(868),
            team_cards: cards.clone(),
            team_breakdowns: Some(bd.clone()),
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: start as f32 / 14.0,
                thumb_ratio: 10.0 / 24.0,
            }),
            rows: fr,
        });
    }
    let finalized = col.finalize();
    assert_eq!(finalized.validation_status, ValidationStatus::Verified);
    assert!(finalized.warnings.is_empty(), "{:?}", finalized.warnings);
    assert!(!finalized
        .participants
        .iter()
        .any(|p| p.job_id == JobId::Unknown));

    // Case B: player with ONLY Unknown across all frames still triggers UnknownJobDetected
    let mut col_unk = MatchCollector::new(
        RuleId::Secure,
        GrandCompany::Maelstrom,
        None,
        None,
        Some("7.4".to_string()),
    );
    for step in 0..=3 {
        let start = (step * 5).min(14);
        let mut fr = vec![self_r.clone()];
        for mut p in players[start..start + 10].iter().cloned() {
            if p.character_name == players[10].character_name {
                p.job_id = JobId::Unknown;
            }
            fr.push(p);
        }
        col_unk.observe_frame(FrameObservation {
            rule_id: RuleId::Secure,
            own_gc: GrandCompany::Maelstrom,
            duration_sec: Some(868),
            team_cards: cards.clone(),
            team_breakdowns: Some(bd.clone()),
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: start as f32 / 14.0,
                thumb_ratio: 10.0 / 24.0,
            }),
            rows: fr,
        });
    }
    let m_unk = col_unk.finalize();
    assert_eq!(m_unk.validation_status, ValidationStatus::Warning);
    assert!(m_unk
        .warnings
        .iter()
        .any(|w| w.code == WarningCode::UnknownJobDetected));
}

#[test]
fn test_modal_occluded_frame_does_not_trigger_false_scroll_gap() {
    let (cards, bd) = make_valid_secure_breakdowns();
    let players = synthetic_players(24, RuleId::Secure);
    let mut self_r = players[0].clone();
    self_r.is_pinned_self_row = true;

    let mut col = MatchCollector::new(
        RuleId::Secure,
        GrandCompany::Maelstrom,
        None,
        None,
        Some("7.4".to_string()),
    );

    // Frame 0: top scroll with full 10 rows
    let mut f0 = vec![self_r.clone()];
    f0.extend_from_slice(&players[0..10]);
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Secure,
        own_gc: GrandCompany::Maelstrom,
        duration_sec: Some(868),
        team_cards: cards.clone(),
        team_breakdowns: None,
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 0.0,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: f0,
    });

    // Frame 1: modal opened showing only 2 disjoint rows + consistent breakdown
    let mut f1 = vec![self_r.clone()];
    f1.extend_from_slice(&players[20..22]);
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Secure,
        own_gc: GrandCompany::Maelstrom,
        duration_sec: Some(868),
        team_cards: cards.clone(),
        team_breakdowns: Some(bd),
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 0.0,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: f1,
    });

    // Frame 2: inconsistent fade-out breakdown must NOT overwrite the math-consistent breakdown
    let mut bad_bd = HashMap::new();
    bad_bd.insert(
        GrandCompany::Maelstrom,
        TeamBreakdown {
            pts_occupation: 999,
            pts_kills: 1,
            pts_objectives: Some(1),
            pts_ko_loss: -10,
            breakdown_total: 1999,
        },
    );
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Secure,
        own_gc: GrandCompany::Maelstrom,
        duration_sec: Some(868),
        team_cards: cards.clone(),
        team_breakdowns: Some(bad_bd),
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 0.0,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: vec![self_r.clone()],
    });

    // Scroll smoothly 0.0 -> 1.0 with overlapping windows
    for (start, pos) in [(5usize, 5.0 / 14.0), (10, 10.0 / 14.0), (14, 1.0)] {
        let mut fr = vec![self_r.clone()];
        fr.extend_from_slice(&players[start..start + 10]);
        col.observe_frame(FrameObservation {
            rule_id: RuleId::Secure,
            own_gc: GrandCompany::Maelstrom,
            duration_sec: Some(868),
            team_cards: cards.clone(),
            team_breakdowns: None,
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: pos,
                thumb_ratio: 10.0 / 24.0,
            }),
            rows: fr,
        });
    }

    let finalized = col.finalize();
    assert_eq!(finalized.validation_status, ValidationStatus::Verified);
    assert!(finalized.warnings.is_empty(), "{:?}", finalized.warnings);
    assert_eq!(
        finalized
            .teams
            .iter()
            .find(|t| t.gc == GrandCompany::Maelstrom)
            .unwrap()
            .breakdown
            .as_ref()
            .unwrap()
            .pts_occupation,
        1510
    );
}

#[test]
fn test_parse_breakdown_words_4row_naadam_with_ocr_quirks_and_close_button() {
    let crop_w = 1600.0f32;
    let crop_h = 600.0f32;
    let tok = |text: &str, x: f32, y: f32| OcrWord {
        text: text.to_string(),
        x,
        y,
        w: 40.0,
        h: 24.0,
    };

    let words = vec![
        // Left Japanese label (excluded by x < 48%)
        tok("拠点確保", 180.0, 140.0),
        // Bottom close button (excluded by y > 83% and JP filter)
        tok("閉じる", 780.0, 510.0),
        // Maelstrom: 1000 + 384 - 100 = 1284 (split `1` + `284`, OCR `O` for `0`)
        tok("1OOO", 980.0, 140.0),
        tok("384", 980.0, 220.0),
        tok("100", 980.0, 300.0),
        tok("1", 965.0, 380.0),
        tok("284", 995.0, 380.0),
        // Adder: 1100 + 266 - 100 = 1266 (full-width digits)
        tok("１１００", 1200.0, 140.0),
        tok("266", 1200.0, 220.0),
        tok("１００", 1200.0, 300.0),
        tok("1266", 1200.0, 380.0),
        // Flames: 1200 + 300 - 100 = 1400 (full-width total)
        tok("1200", 1420.0, 140.0),
        tok("300", 1420.0, 220.0),
        tok("100", 1420.0, 300.0),
        tok("１４００", 1420.0, 380.0),
    ];

    let parsed = parse_breakdown_words_in_box(&words, crop_w, crop_h);
    assert_eq!(parsed.len(), 3);
    let m = &parsed[&GrandCompany::Maelstrom];
    assert_eq!(
        (
            m.pts_occupation,
            m.pts_kills,
            m.pts_objectives,
            m.pts_ko_loss,
            m.breakdown_total
        ),
        (1000, 384, None, -100, 1284)
    );
    let a = &parsed[&GrandCompany::Adder];
    assert_eq!(
        (
            a.pts_occupation,
            a.pts_kills,
            a.pts_objectives,
            a.pts_ko_loss,
            a.breakdown_total
        ),
        (1100, 266, None, -100, 1266)
    );
    let f = &parsed[&GrandCompany::Flames];
    assert_eq!(
        (
            f.pts_occupation,
            f.pts_kills,
            f.pts_objectives,
            f.pts_ko_loss,
            f.breakdown_total
        ),
        (1200, 300, None, -100, 1400)
    );
}

#[test]
fn test_detect_result_window_survives_tall_and_offcenter_breakdown_modals() {
    let build_scene = |mx: u32, my: u32, mw: u32, mh: u32| -> RgbImage {
        let mut img = RgbImage::from_pixel(3840, 2160, Rgb([28, 30, 34]));
        // Off-center 4K 200% parchment result panel at (336, 456, 1508, 1104)
        for y in 456..(456 + 1104) {
            for x in 336..(336 + 1508) {
                img.put_pixel(x, y, Rgb([232, 224, 216]));
            }
        }
        // Dark GC card/reward accent bands matching live UI distribution
        for y in (456 + 150)..(456 + 290) {
            for x in (336 + 50)..(336 + 1450) {
                if (x / 180) % 2 == 0 {
                    img.put_pixel(x, y, Rgb([90, 82, 74]));
                }
            }
        }
        for y in (456 + 320)..(456 + 390) {
            for x in (336 + 520)..(336 + 1020) {
                img.put_pixel(x, y, Rgb([95, 92, 88]));
            }
        }
        // Dark breakdown modal overlay
        for y in my..(my + mh) {
            for x in mx..(mx + mw) {
                img.put_pixel(x, y, Rgb([45, 45, 48]));
            }
        }
        img
    };

    // Case 1: Tall centered modal covering 75% x 60% of result window
    let tall_w = (1508.0 * 0.75) as u32;
    let tall_h = (1104.0 * 0.60) as u32;
    let tall_img = build_scene(336 + (1508 - tall_w) / 2, 456 + 350, tall_w, tall_h);
    let win_tall = detect_result_window(&tall_img)
        .expect("result window must remain detected under 75%x60% dark breakdown modal");
    assert!((win_tall.x as i32 - 336).abs() <= 12, "win={win_tall:?}");
    assert!((win_tall.w as i32 - 1508).abs() <= 16, "win={win_tall:?}");
    let modal_tall = detect_breakdown_modal(&tall_img, win_tall)
        .expect("tall 75%x60% modal must be detected inside win");
    assert!(
        modal_tall.w >= 1100 && modal_tall.h >= 650,
        "{modal_tall:?}"
    );

    // Case 2: Off-center modal covering 60% x 55% of result window
    let off_w = (1508.0 * 0.60) as u32;
    let off_h = (1104.0 * 0.55) as u32;
    let off_img = build_scene(336 + (1508.0 * 0.30) as u32, 456 + 380, off_w, off_h);
    let win_off = detect_result_window(&off_img)
        .expect("result window must remain detected under off-center 60%x55% modal");
    assert!((win_off.x as i32 - 336).abs() <= 12, "win={win_off:?}");
    assert!((win_off.w as i32 - 1508).abs() <= 16, "win={win_off:?}");
    let modal_off = detect_breakdown_modal(&off_img, win_off)
        .expect("off-center 60%x55% modal must be detected inside win");
    assert!(modal_off.w >= 890 && modal_off.h >= 595, "{modal_off:?}");
}

#[test]
fn test_detect_breakdown_modal_on_screen_fallback_finds_centered_modal_when_window_shifted() {
    let mut img = RgbImage::from_pixel(3840, 2160, Rgb([195, 190, 180]));
    // Paint dark modal at screen center (1400, 820, 1040, 440)
    for y in 820..(820 + 440) {
        for x in 1400..(1400 + 1040) {
            img.put_pixel(x, y, Rgb([44, 44, 48]));
        }
    }

    // Off-center result window: in-window search misses it, screen-center fallback finds it
    let shifted_win = Rect {
        x: 336,
        y: 456,
        w: 1508,
        h: 1104,
    };
    assert!(detect_breakdown_modal(&img, shifted_win).is_none());
    let fb = detect_breakdown_modal_on_screen_fallback(&img, shifted_win)
        .expect("screen-center fallback must find modal when win is shifted off-center");
    assert!((fb.x as i32 - 1400).abs() <= 4, "{fb:?}");
    assert!((fb.y as i32 - 820).abs() <= 4, "{fb:?}");
    assert!((fb.w as i32 - 1040).abs() <= 8, "{fb:?}");
    assert!((fb.h as i32 - 446).abs() <= 8, "{fb:?}");

    // Already-centered result window: fallback must return None
    let centered_win = Rect {
        x: (3840 - 1508) / 2,
        y: 456,
        w: 1508,
        h: 1104,
    };
    assert!(detect_breakdown_modal_on_screen_fallback(&img, centered_win).is_none());
}

fn make_valid_naadam_breakdowns() -> (Vec<TeamScore>, HashMap<GrandCompany, TeamBreakdown>) {
    let cards = vec![
        TeamScore {
            gc: GrandCompany::Flames,
            rank: 1,
            score: 1400,
            score_max: 1400,
            breakdown: None,
        },
        TeamScore {
            gc: GrandCompany::Adder,
            rank: 2,
            score: 1248,
            score_max: 1400,
            breakdown: None,
        },
        TeamScore {
            gc: GrandCompany::Maelstrom,
            rank: 3,
            score: 1090,
            score_max: 1400,
            breakdown: None,
        },
    ];
    let mut bd = HashMap::new();
    bd.insert(
        GrandCompany::Flames,
        TeamBreakdown {
            pts_occupation: 1472,
            pts_kills: 416,
            pts_objectives: None,
            pts_ko_loss: -488,
            breakdown_total: 1400,
        },
    );
    bd.insert(
        GrandCompany::Adder,
        TeamBreakdown {
            pts_occupation: 1200,
            pts_kills: 376,
            pts_objectives: None,
            pts_ko_loss: -328,
            breakdown_total: 1248,
        },
    );
    bd.insert(
        GrandCompany::Maelstrom,
        TeamBreakdown {
            pts_occupation: 1050,
            pts_kills: 392,
            pts_objectives: None,
            pts_ko_loss: -352,
            breakdown_total: 1090,
        },
    );
    (cards, bd)
}

#[test]
fn test_clipped_row_job_misread_and_name_flicker_does_not_duplicate_participant() {
    let (cards, bd) = make_valid_naadam_breakdowns();
    let mut players = synthetic_players(24, RuleId::Naadam);
    players[10].gc = GrandCompany::Flames;
    players[10].job_id = JobId::AST;
    players[10].kills = 1;
    players[10].deaths = 0;
    players[10].assists = 24;
    players[10].damage_to_players = 566_481;
    players[10].damage_taken = 359_067;
    players[10].healing = 965_285;
    players[10].hold_time_sec = Some(22);

    let mut self_r = players[0].clone();
    self_r.is_pinned_self_row = true;

    let mut col = MatchCollector::new(
        RuleId::Naadam,
        GrandCompany::Flames,
        None,
        None,
        Some("7.58".to_string()),
    );

    // Frame A: player #10 enters clipped bottom row as WHM with flickered name
    let mut f0 = vec![self_r.clone()];
    for mut p in players[1..11].iter().cloned() {
        if p.character_name == players[10].character_name {
            p.character_name = "F1ick3r Ten".to_string();
            p.job_id = JobId::WHM;
            p.confidence = 0.72;
        }
        f0.push(p);
    }
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Naadam,
        own_gc: GrandCompany::Flames,
        duration_sec: Some(803),
        team_cards: cards.clone(),
        team_breakdowns: Some(bd.clone()),
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 0.0,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: f0,
    });

    // Frames B..D: player #10 appears cleanly as AST with clean name and completes scroll to 100%
    for start in [5usize, 10, 14] {
        let mut fr = vec![self_r.clone()];
        for mut p in players[start..start + 10].iter().cloned() {
            if p.character_name == players[10].character_name {
                p.confidence = 0.92;
            }
            fr.push(p);
        }
        col.observe_frame(FrameObservation {
            rule_id: RuleId::Naadam,
            own_gc: GrandCompany::Flames,
            duration_sec: Some(803),
            team_cards: cards.clone(),
            team_breakdowns: Some(bd.clone()),
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: start as f32 / 14.0,
                thumb_ratio: 10.0 / 24.0,
            }),
            rows: fr,
        });
    }

    let finalized = col.finalize();
    assert_eq!(finalized.participants.len(), 24);
    assert_eq!(finalized.validation_status, ValidationStatus::Verified);
    assert!(finalized.warnings.is_empty(), "{:?}", finalized.warnings);
    let ast = finalized
        .participants
        .iter()
        .find(|p| p.damage_to_players == 566_481 && p.healing == 965_285)
        .expect("merged AST participant must exist");
    assert_eq!(ast.job_id, JobId::AST);
}

#[test]
fn test_post_vote_consolidation_merges_transient_stat_glitch_and_respects_co_occurrence() {
    let (cards, bd) = make_valid_naadam_breakdowns();
    let mut players = synthetic_players(24, RuleId::Naadam);
    players[10].gc = GrandCompany::Flames;
    players[10].job_id = JobId::AST;
    players[10].kills = 1;
    players[10].deaths = 0;
    players[10].assists = 24;
    players[10].damage_to_players = 566_481;
    players[10].damage_taken = 359_067;
    players[10].healing = 965_285;
    players[10].hold_time_sec = Some(22);

    let mut self_r = players[0].clone();
    self_r.is_pinned_self_row = true;

    // Case A: transient 1-digit OCR glitch + name flicker on Frame 0, corrected by Frame 2 votes
    let mut col = MatchCollector::new(
        RuleId::Naadam,
        GrandCompany::Flames,
        None,
        None,
        Some("7.58".to_string()),
    );
    let mut f0 = vec![self_r.clone()];
    for mut p in players[1..11].iter().cloned() {
        if p.character_name == players[10].character_name {
            p.character_name = "GlitchKey Ten".to_string();
            p.damage_to_players = 566_487;
            p.confidence = 0.60;
        }
        f0.push(p);
    }
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Naadam,
        own_gc: GrandCompany::Flames,
        duration_sec: Some(803),
        team_cards: cards.clone(),
        team_breakdowns: Some(bd.clone()),
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 0.0,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: f0,
    });

    // Frame 1: clean key K2 with true damage (566_481)
    let mut f1 = vec![self_r.clone()];
    for mut p in players[5..15].iter().cloned() {
        if p.character_name == players[10].character_name {
            p.confidence = 0.90;
        }
        f1.push(p);
    }
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Naadam,
        own_gc: GrandCompany::Flames,
        duration_sec: Some(803),
        team_cards: cards.clone(),
        team_breakdowns: Some(bd.clone()),
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 5.0 / 14.0,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: f1,
    });

    // Frame 2: GlitchKey Ten seen again with clean 566_481 (flips K1 winner to 566_481)
    let mut f2 = vec![self_r.clone()];
    for mut p in players[9..19].iter().cloned() {
        if p.character_name == players[10].character_name {
            p.character_name = "GlitchKey Ten".to_string();
            p.damage_to_players = 566_481;
            p.confidence = 0.95;
        }
        f2.push(p);
    }
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Naadam,
        own_gc: GrandCompany::Flames,
        duration_sec: Some(803),
        team_cards: cards.clone(),
        team_breakdowns: Some(bd.clone()),
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 9.0 / 14.0,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: f2,
    });

    let mut f3 = vec![self_r.clone()];
    f3.extend_from_slice(&players[14..24]);
    col.observe_frame(FrameObservation {
        rule_id: RuleId::Naadam,
        own_gc: GrandCompany::Flames,
        duration_sec: Some(803),
        team_cards: cards.clone(),
        team_breakdowns: Some(bd.clone()),
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 1.0,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: f3,
    });

    let finalized = col.finalize();
    assert_eq!(finalized.participants.len(), 24);
    assert_eq!(finalized.validation_status, ValidationStatus::Verified);
    assert!(finalized.warnings.is_empty(), "{:?}", finalized.warnings);

    // Case B: two distinct players with identical stats appearing simultaneously in the SAME frame
    // MUST remain 2 separate participants.
    let mut col_co = MatchCollector::new(
        RuleId::Naadam,
        GrandCompany::Flames,
        None,
        None,
        Some("7.58".to_string()),
    );
    let mut twin_a = players[10].clone();
    twin_a.character_name = "Twin Alpha".to_string();
    let mut twin_b = players[10].clone();
    twin_b.character_name = "Twin Beta".to_string();
    col_co.observe_frame(FrameObservation {
        rule_id: RuleId::Naadam,
        own_gc: GrandCompany::Flames,
        duration_sec: Some(803),
        team_cards: cards,
        team_breakdowns: Some(bd),
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 0.0,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: vec![self_r, twin_a, twin_b],
    });
    // Trigger Full finalization via scroll activity isn't needed for participant assertion; check directly:
    col_co.observe_frame(FrameObservation {
        rule_id: RuleId::Naadam,
        own_gc: GrandCompany::Flames,
        duration_sec: Some(803),
        team_cards: Vec::new(),
        team_breakdowns: None,
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 0.30,
            thumb_ratio: 10.0 / 24.0,
        }),
        rows: Vec::new(),
    });
    let res_co = col_co.finalize();
    assert_eq!(
        res_co
            .participants
            .iter()
            .filter(|p| p.damage_to_players == 566_481)
            .count(),
        2,
        "co-occurring players with identical stats in the same frame must not be merged"
    );
}
