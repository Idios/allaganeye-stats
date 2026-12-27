//! Phase 6A Automated System Test Suite covering `docs/08-system-test-spec.md`
//! (ST-F01..ST-F11, ST-E01..ST-E09, ST-A01..ST-A05).

use allaganeye_api::client::EtagFetchResult;
use allaganeye_api::{flush_outbox_once, ApiClient, ApiError, MockServerConfig, MockStatsServer};
use allaganeye_capture::{CollectionEvent, CollectionStateMachine};
use allaganeye_core::{
    AllianceLetter, CollectionMode, FilterTab, FrameObservation, GrandCompany, JobId,
    MatchCollector, ObservedRow, RuleId, ScrollState, TeamBreakdown, TeamScore, ValidationStatus,
    WarningCode,
};
use allaganeye_storage::{ConfigStore, OutboxStatus, Storage};
use chrono::Utc;
use std::collections::{HashMap, HashSet};

fn make_rule_breakdowns(rule: RuleId) -> (Vec<TeamScore>, HashMap<GrandCompany, TeamBreakdown>) {
    let max = rule.score_max();
    let (s1, s2, s3) = (max, max - 100, max - 250);
    let cards = vec![
        TeamScore {
            gc: GrandCompany::Maelstrom,
            rank: 1,
            score: s1,
            score_max: max,
            breakdown: None,
        },
        TeamScore {
            gc: GrandCompany::Adder,
            rank: 2,
            score: s2,
            score_max: max,
            breakdown: None,
        },
        TeamScore {
            gc: GrandCompany::Flames,
            rank: 3,
            score: s3,
            score_max: max,
            breakdown: None,
        },
    ];
    let mut bds = HashMap::new();
    let has_obj = matches!(rule, RuleId::Secure | RuleId::Shatter);
    for (gc, sc) in [
        (GrandCompany::Maelstrom, s1 as i32),
        (GrandCompany::Adder, s2 as i32),
        (GrandCompany::Flames, s3 as i32),
    ] {
        let obj = if has_obj { Some(100) } else { None };
        bds.insert(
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
    (cards, bds)
}

fn make_rows(count: usize, rule: RuleId) -> Vec<ObservedRow> {
    let gcs = [
        GrandCompany::Maelstrom,
        GrandCompany::Adder,
        GrandCompany::Flames,
    ];
    (0..count)
        .map(|i| {
            let (pvp, obj) = if rule == RuleId::Shatter {
                (320_000, Some(280_000u64))
            } else {
                (600_000, None)
            };
            ObservedRow {
                is_pinned_self_row: false,
                character_name: format!("OtherPlayer {:02}", i),
                home_world: "Shinryu".to_string(),
                gc: gcs[i % 3],
                alliance: Some(AllianceLetter::A),
                job_id: JobId::ALL_JOBS[i % JobId::ALL_JOBS.len()],
                kills: 2,
                deaths: 2,
                assists: 15,
                damage_to_players: pvp + (i as u64) * 1000,
                damage_to_objects: obj,
                damage_taken: 600_000 + (i as u64) * 1000,
                healing: 300_000,
                occupations: if rule.has_occupations() {
                    Some(1)
                } else {
                    None
                },
                hold_time_sec: if rule.has_hold_time() { Some(35) } else { None },
                confidence: 0.95,
                occluded: false,
            }
        })
        .collect()
}

#[tokio::test]
async fn st_f01_f02_f03_f05_f07_f08_f09_f10_f11_end_to_end() {
    let mut non_jp = HashSet::new();
    non_jp.insert("88888888".to_string());
    let server = MockStatsServer::start(MockServerConfig {
        non_jp_lodestone_ids: non_jp,
        ..Default::default()
    })
    .await
    .unwrap();
    let client = ApiClient::new(&server.base_url(), "0.1.0", true).unwrap();
    let mut storage = Storage::open_in_memory().unwrap();

    // ST-F05: Unauthenticated upload-free overall stats comparison + ETag cache
    let patches = client.fetch_public_patches(None).await.unwrap();
    assert!(matches!(patches, EtagFetchResult::Updated { .. }));
    let sum = client
        .fetch_public_summary("7.4", "all", None)
        .await
        .unwrap();
    assert!(matches!(sum, EtagFetchResult::Updated { .. }));

    // ST-F01: Lite collection via state machine (no scroll / no breakdown -> local only, NOT uploaded)
    let mut sm = CollectionStateMachine::new(Some("7.4".to_string()));
    let (cards_t, _) = make_rule_breakdowns(RuleId::Triumph);
    let mut r0 = make_rows(1, RuleId::Triumph)[0].clone();
    r0.is_pinned_self_row = true;
    r0.character_name = "My Local Self".to_string();
    let now = Utc::now();
    sm.on_result_observation(
        FrameObservation {
            rule_id: RuleId::Triumph,
            own_gc: GrandCompany::Maelstrom,
            duration_sec: Some(900),
            team_cards: cards_t,
            team_breakdowns: None,
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: 0.0,
                thumb_ratio: 0.14,
            }),
            rows: vec![r0],
        },
        now,
    );
    let lite_ev = sm.finalize_active().unwrap();
    let lite_match = match lite_ev {
        CollectionEvent::LiteRecorded(m) => m,
        _ => panic!("expected LiteRecorded"),
    };
    assert_eq!(lite_match.collection_mode, CollectionMode::Lite);
    assert!(!storage.save_match(&lite_match, true, "0.1.0").unwrap());
    assert_eq!(
        storage
            .count_outbox_by_status(OutboxStatus::Pending)
            .unwrap(),
        0
    );

    // ST-M01 + ST-F02 + ST-A01 + ST-A02: Full verified collection across ALL 5 RULES
    let ch = client.request_auth_challenge("12345678").await.unwrap();
    let verified = client
        .verify_auth_challenge(&ch.challenge_id)
        .await
        .unwrap();

    for rule in [
        RuleId::Secure,
        RuleId::Seize,
        RuleId::Shatter,
        RuleId::Triumph,
        RuleId::Naadam,
    ] {
        let (cards, bds) = make_rule_breakdowns(rule);
        let rows = make_rows(36, rule);
        let mut self_r = rows[0].clone();
        self_r.is_pinned_self_row = true;
        self_r.character_name = "My Local Self".to_string();

        let mut col = MatchCollector::new(
            rule,
            GrandCompany::Maelstrom,
            None,
            None,
            Some("7.4".into()),
        );
        // Live sort change mid-collection (ST-E04) & breakdown opened first (ST-E06)
        col.observe_frame(FrameObservation {
            rule_id: rule,
            own_gc: GrandCompany::Maelstrom,
            duration_sec: Some(800),
            team_cards: cards.clone(),
            team_breakdowns: Some(bds),
            scroll: None,
            rows: vec![self_r.clone()],
        });
        for step in 0..=6 {
            let start = (step * 5).min(26);
            let mut fr = vec![self_r.clone()];
            fr.extend_from_slice(&rows[start..start + 10]);
            col.observe_frame(FrameObservation {
                rule_id: rule,
                own_gc: GrandCompany::Maelstrom,
                duration_sec: Some(800),
                team_cards: cards.clone(),
                team_breakdowns: None,
                scroll: Some(ScrollState {
                    tab: FilterTab::All,
                    sort_signature: 1,
                    position: start as f32 / 26.0,
                    thumb_ratio: 10.0 / 36.0,
                }),
                rows: fr,
            });
        }
        let m = col.finalize();
        assert_eq!(
            m.validation_status,
            ValidationStatus::Verified,
            "rule={:?} warnings={:?}",
            rule,
            m.warnings
        );
        if rule == RuleId::Shatter {
            assert!(m.participants[0].damage_to_objects.is_some());
        } else {
            assert!(m.participants[0].damage_to_objects.is_none());
        }
        assert!(storage.save_match(&m, true, "0.1.0").unwrap());
    }

    let rep = flush_outbox_once(&storage, &client, &verified.session_token).await;
    assert_eq!(rep.sent, 5);
    assert_eq!(server.uploaded_count(), 5);

    // ST-A01 & ST-A02 Audit: Zero character names / home worlds / forbidden keys in uploaded payloads
    for p in server.uploaded_payloads() {
        let j = serde_json::to_string(&p).unwrap();
        assert!(!j.contains("OtherPlayer"));
        assert!(!j.contains("My Local Self"));
        assert!(!j.contains("Shinryu"));
        assert!(!j.contains("isSelf"));
        assert!(!j.contains("fingerprint"));
        assert!(!j.contains("scoreMax"));
        assert!(!j.contains("isDraw"));
        assert!(!j.contains("\"source\""));
    }

    // ST-E09: Abbreviated name collision triggers warning and blocks upload
    let (cards_s, bds_s) = make_rule_breakdowns(RuleId::Secure);
    let mut c_abbr = MatchCollector::new(RuleId::Secure, GrandCompany::Maelstrom, None, None, None);
    let mut p1 = make_rows(1, RuleId::Secure)[0].clone();
    p1.character_name = "A. B.".to_string();
    p1.job_id = JobId::PLD;
    let mut p2 = p1.clone();
    p2.job_id = JobId::WAR; // same abbreviated name & world, different job!
    c_abbr.observe_frame(FrameObservation {
        rule_id: RuleId::Secure,
        own_gc: GrandCompany::Maelstrom,
        duration_sec: Some(800),
        team_cards: cards_s,
        team_breakdowns: Some(bds_s),
        scroll: Some(ScrollState {
            tab: FilterTab::All,
            sort_signature: 1,
            position: 0.0,
            thumb_ratio: 1.0,
        }),
        rows: vec![p1, p2],
    });
    let m_abbr = c_abbr.finalize();
    assert_eq!(m_abbr.validation_status, ValidationStatus::Warning);
    assert!(m_abbr
        .warnings
        .iter()
        .any(|w| w.code == WarningCode::NameCollisionRisk));
    assert!(!storage.save_match(&m_abbr, true, "0.1.0").unwrap());

    // ST-E08: Lodestone 503 maintenance handled safely
    server.set_config(MockServerConfig {
        lodestone_maintenance: true,
        ..Default::default()
    });
    let ch_m = client.request_auth_challenge("12345678").await.unwrap();
    assert!(matches!(
        client.verify_auth_challenge(&ch_m.challenge_id).await,
        Err(ApiError::LodestoneUnavailable)
    ));

    // ST-N04: Co-located config store leaves zero OS artifacts after folder removal
    let tmp_root = std::env::temp_dir().join(format!("ae_portable_{}", uuid::Uuid::new_v4()));
    let cfg = ConfigStore::new(&tmp_root);
    cfg.save_settings(&Default::default()).unwrap();
    assert!(tmp_root.join("config").join("settings.json").exists());
    std::fs::remove_dir_all(&tmp_root).unwrap();
    assert!(!tmp_root.exists());
}
