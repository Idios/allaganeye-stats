use allaganeye_api::client::EtagFetchResult;
use allaganeye_api::{flush_outbox_once, ApiClient, ApiError, MockServerConfig, MockStatsServer};
use allaganeye_core::{
    generate_ulid, AllianceLetter, CollectionMode, FinalizedMatch, GrandCompany, JobId,
    ParticipantStats, RuleId, TeamBreakdown, TeamScore, ValidationStatus,
};
use allaganeye_storage::{OutboxStatus, Storage};
use chrono::Utc;
use std::collections::HashSet;

fn make_verified_match(kills: u32) -> FinalizedMatch {
    FinalizedMatch {
        match_id: generate_ulid(),
        recorded_at: Utc::now(),
        started_at: None,
        ended_at: Some(Utc::now()),
        duration_sec: Some(868),
        patch_version: Some("7.4".to_string()),
        rule_id: RuleId::Secure,
        map_id: "borderland_ruins".to_string(),
        collection_mode: CollectionMode::Full,
        validation_status: ValidationStatus::Verified,
        own_gc: GrandCompany::Maelstrom,
        own_rank: 1,
        is_draw: false,
        teams: vec![
            TeamScore {
                gc: GrandCompany::Maelstrom,
                rank: 1,
                score: 2400,
                score_max: 2400,
                breakdown: Some(TeamBreakdown {
                    pts_occupation: 2093,
                    pts_kills: 550,
                    pts_objectives: Some(627),
                    pts_ko_loss: -870,
                    breakdown_total: 2400,
                }),
            },
            TeamScore {
                gc: GrandCompany::Adder,
                rank: 2,
                score: 2344,
                score_max: 2400,
                breakdown: Some(TeamBreakdown {
                    pts_occupation: 1436,
                    pts_kills: 1230,
                    pts_objectives: Some(338),
                    pts_ko_loss: -660,
                    breakdown_total: 2344,
                }),
            },
            TeamScore {
                gc: GrandCompany::Flames,
                rank: 3,
                score: 1999,
                score_max: 2400,
                breakdown: Some(TeamBreakdown {
                    pts_occupation: 1510,
                    pts_kills: 520,
                    pts_objectives: Some(779),
                    pts_ko_loss: -810,
                    breakdown_total: 1999,
                }),
            },
        ],
        participants: vec![ParticipantStats {
            participant_idx: 0,
            is_self: true,
            gc: GrandCompany::Maelstrom,
            alliance: Some(AllianceLetter::A),
            job_id: JobId::GNB,
            kills,
            deaths: 1,
            assists: 22,
            damage_to_players: 1_500_000,
            damage_to_objects: None,
            damage_taken: 700_000,
            healing: 600_000,
            occupations: Some(4),
            hold_time_sec: None,
        }],
        warnings: vec![],
        self_character_name: Some("Secret Self".to_string()),
        self_home_world: Some("Belias".to_string()),
        fingerprint: None,
    }
}

#[test]
fn test_https_guard_blocks_non_loopback_http() {
    assert!(ApiClient::new("http://flstats-api.allaganeye.cc", "0.1.0", false).is_err());
    assert!(ApiClient::new("http://127.0.0.1:9999", "0.1.0", false).is_err());
    assert!(ApiClient::new("http://127.0.0.1:9999", "0.1.0", true).is_ok());
    assert!(ApiClient::new("https://flstats-api.allaganeye.cc", "0.1.0", false).is_ok());
}

#[tokio::test]
async fn test_full_mock_api_e2e_auth_reauth_jp_dc_etag_dedup_and_426() {
    let mut non_jp = HashSet::new();
    non_jp.insert("99999999".to_string());
    let mut suspended = HashSet::new();
    suspended.insert("77777777".to_string());
    let mut missing_code = HashSet::new();
    missing_code.insert("55555555".to_string());
    let server = MockStatsServer::start(MockServerConfig {
        non_jp_lodestone_ids: non_jp,
        suspended_lodestone_ids: suspended,
        missing_code_lodestone_ids: missing_code,
        ..Default::default()
    })
    .await
    .unwrap();

    let client = ApiClient::new(&server.base_url(), "0.1.0", true).unwrap();

    // 1. Unauthenticated upload-free overall stats & patches via GET /api/snapshot with ETag 304
    let p1 = client.fetch_public_patches(None).await.unwrap();
    let etag_p = match p1 {
        EtagFetchResult::Updated { data, etag } => {
            assert_eq!(data.current_patch, "7.4");
            etag.unwrap()
        }
        EtagFetchResult::NotModified => panic!("expected updated"),
    };
    assert!(matches!(
        client.fetch_public_patches(Some(&etag_p)).await.unwrap(),
        EtagFetchResult::NotModified
    ));

    let s1 = client
        .fetch_public_summary("7.4", "shatter", None)
        .await
        .unwrap();
    let etag_s = match s1 {
        EtagFetchResult::Updated { data, etag } => {
            assert_eq!(data.sample_matches, 310);
            assert!(data.overall.avg_damage_to_objects.is_some());
            etag.unwrap()
        }
        EtagFetchResult::NotModified => panic!("expected updated"),
    };
    assert!(matches!(
        client
            .fetch_public_summary("7.4", "shatter", Some(&etag_s))
            .await
            .unwrap(),
        EtagFetchResult::NotModified
    ));

    // 2. Leading-0 Lodestone ID rejected locally; Non-JP & Suspended rejected by server
    assert!(matches!(
        client.request_auth_challenge("012345").await,
        Err(ApiError::InvalidLodestoneId)
    ));

    let ch_non_jp = client.request_auth_challenge("99999999").await.unwrap();
    assert!(matches!(
        client.verify_auth_challenge(&ch_non_jp.challenge_id).await,
        Err(ApiError::UnsupportedDcRegion)
    ));

    let ch_susp = client.request_auth_challenge("77777777").await.unwrap();
    assert!(matches!(
        client.verify_auth_challenge(&ch_susp.challenge_id).await,
        Err(ApiError::ContributorSuspended)
    ));

    // 2b. 409 CODE_NOT_FOUND_IN_PROFILE does NOT consume challenge, so retry succeeds!
    let ch_retry = client.request_auth_challenge("55555555").await.unwrap();
    assert!(matches!(
        client.verify_auth_challenge(&ch_retry.challenge_id).await,
        Err(ApiError::CodeNotFoundInProfile)
    ));
    server.set_config(MockServerConfig::default());
    let v_retry = client
        .verify_auth_challenge(&ch_retry.challenge_id)
        .await
        .unwrap();
    assert_eq!(v_retry.region, "JP");

    // 2c. 503 AUTH_BUSY returns AuthBusy and does NOT consume challenge
    server.set_config(MockServerConfig {
        auth_busy: true,
        ..Default::default()
    });
    let ch_busy = client.request_auth_challenge("4424072").await.unwrap();
    assert!(matches!(
        client.verify_auth_challenge(&ch_busy.challenge_id).await,
        Err(ApiError::AuthBusy {
            retry_after_secs: Some(60)
        })
    ));
    server.set_config(MockServerConfig::default());
    assert!(client
        .verify_auth_challenge(&ch_busy.challenge_id)
        .await
        .is_ok());

    // 3. JP DC auth + re-auth (revokes old token)
    let ch1 = client.request_auth_challenge("12345678").await.unwrap();
    assert_eq!(ch1.lodestone_id, "12345678");
    let v1 = client
        .verify_auth_challenge(&ch1.challenge_id)
        .await
        .unwrap();
    assert!(!v1.reauthenticated);
    assert_eq!(v1.region, "JP");

    let ch2 = client.request_auth_challenge("12345678").await.unwrap();
    let v2 = client
        .verify_auth_challenge(&ch2.challenge_id)
        .await
        .unwrap();
    assert!(v2.reauthenticated);
    assert_ne!(v1.session_token, v2.session_token);

    // 4. Outbox upload + cross-user duplicate deduplication across distinct ULIDs
    let mut storage = Storage::open_in_memory().unwrap();
    let m1 = make_verified_match(5);
    let m2 = make_verified_match(5); // different ULID, identical match content!
    assert_ne!(m1.match_id, m2.match_id);
    assert!(storage.save_match(&m1, true, "0.1.0").unwrap());
    assert!(storage.save_match(&m2, true, "0.1.0").unwrap());

    // Old token fails pre-check (GET /api/version omits ingest -> Unauthorized) without losing outbox items
    let rep_old = flush_outbox_once(&storage, &client, &v1.session_token).await;
    assert!(rep_old.unauthorized);
    assert_eq!(
        storage
            .count_outbox_by_status(OutboxStatus::Pending)
            .unwrap(),
        2
    );

    // New token uploads m1 (Accepted) and m2 (Deduplicated!)
    let rep_new = flush_outbox_once(&storage, &client, &v2.session_token).await;
    assert_eq!(rep_new.sent, 1);
    assert_eq!(rep_new.deduplicated, 1);
    assert_eq!(server.uploaded_count(), 1);

    // 5a. acceptingUploads: false / 503 UPLOADS_PAUSED leaves outbox Pending (retried_later)
    server.set_config(MockServerConfig {
        uploads_paused: true,
        ..Default::default()
    });
    let m_paused = make_verified_match(6);
    assert!(storage.save_match(&m_paused, true, "0.1.0").unwrap());
    let rep_paused = flush_outbox_once(&storage, &client, &v2.session_token).await;
    assert_eq!(rep_paused.retried_later, 1);
    assert_eq!(
        storage
            .count_outbox_by_status(OutboxStatus::Pending)
            .unwrap(),
        1
    );

    // 5b. HTTP 426 / minCollectorVersion holds match safely without dropping it
    server.set_config(MockServerConfig {
        force_upgrade_426: true,
        ..Default::default()
    });
    let m3 = make_verified_match(7);
    assert!(storage.save_match(&m3, true, "0.1.0").unwrap());
    let rep_426 = flush_outbox_once(&storage, &client, &v2.session_token).await;
    assert_eq!(rep_426.held_upgrade, 1);
    assert_eq!(
        storage
            .count_outbox_by_status(OutboxStatus::HeldUpgrade)
            .unwrap(),
        1
    );

    // Direct upload_match_json also parses 426 error.compatibility.minCollectorVersion
    let m3_json = serde_json::to_string(&m3.to_anonymous_upload_payload("0.1.0").unwrap()).unwrap();
    assert!(matches!(
        client
            .upload_match_json(&v2.session_token, &m3.match_id, &m3_json)
            .await,
        Err(ApiError::UpgradeRequired { min_version }) if min_version == "0.1.1"
    ));

    // 6. Revoke invalidates token
    server.set_config(MockServerConfig::default());
    client.revoke_auth(&v2.session_token).await.unwrap();
    let m4 = make_verified_match(8);
    assert!(storage.save_match(&m4, true, "0.1.0").unwrap());
    let rep_rev = flush_outbox_once(&storage, &client, &v2.session_token).await;
    assert!(rep_rev.unauthorized);
}
