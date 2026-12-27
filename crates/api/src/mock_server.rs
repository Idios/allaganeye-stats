use crate::client::MAX_INGEST_BYTES;
use allaganeye_core::{is_valid_ulid, AnonymousUploadPayload, IngestMatchPayload};
use flate2::read::GzDecoder;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use uuid::Uuid;

#[derive(Debug, Clone, Default)]
pub struct MockServerConfig {
    /// If true, `GET /api/version` reports `minCollectorVersion: "0.1.1"` and `POST /api/ingest` returns HTTP 426.
    pub force_upgrade_426: bool,
    /// If true, `GET /api/version` reports `acceptingUploads: false` and `POST /api/ingest` returns 503 UPLOADS_PAUSED.
    pub uploads_paused: bool,
    /// If true, `POST /api/auth/verify` simulates 503 AUTH_BUSY (does NOT consume challenge).
    pub auth_busy: bool,
    /// If true, `POST /api/auth/verify` simulates Lodestone maintenance (503 LODESTONE_UNAVAILABLE).
    pub lodestone_maintenance: bool,
    /// Lodestone IDs treated as non-JP Data Center (returns 403 UNSUPPORTED_DC_REGION).
    pub non_jp_lodestone_ids: HashSet<String>,
    /// Lodestone IDs treated as suspended (returns 403 CONTRIBUTOR_SUSPENDED).
    pub suspended_lodestone_ids: HashSet<String>,
    /// Lodestone IDs where character is not found (returns 404 CHARACTER_NOT_FOUND).
    pub not_found_lodestone_ids: HashSet<String>,
    /// Lodestone IDs where the one-time code was NOT pasted yet (returns 409 without consuming challenge).
    pub missing_code_lodestone_ids: HashSet<String>,
}

#[derive(Default)]
struct MockState {
    config: MockServerConfig,
    /// challenge_id -> (lodestone_id, one_time_code)
    challenges: HashMap<String, (String, String)>,
    /// lodestone_id -> active session_token
    active_tokens_by_user: HashMap<String, String>,
    /// active session_token -> lodestone_id
    tokens: HashMap<String, String>,
    /// seen match fingerprints & match_ids for deduplication
    seen_fingerprints: HashSet<String>,
    seen_match_ids: HashSet<String>,
    uploaded_payloads: Vec<AnonymousUploadPayload>,
}

/// Local HTTP/1.1 mock statistics API server implementing the finalized public API contract
/// (`docs/05-api-interface.md`) for Phase 5D and Phase 6A verification.
pub struct MockStatsServer {
    addr: SocketAddr,
    state: Arc<Mutex<MockState>>,
    handle: JoinHandle<()>,
}

impl MockStatsServer {
    pub async fn start(config: MockServerConfig) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let state = Arc::new(Mutex::new(MockState {
            config,
            ..Default::default()
        }));
        let st = Arc::clone(&state);

        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let st_conn = Arc::clone(&st);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 256 * 1024];
                    let mut filled = 0usize;
                    let header_end;
                    loop {
                        let Ok(n) = sock.read(&mut buf[filled..]).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        filled += n;
                        if let Some(pos) = find_subseq(&buf[..filled], b"\r\n\r\n") {
                            header_end = pos + 4;
                            break;
                        }
                        if filled == buf.len() {
                            return;
                        }
                    }

                    let head_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let mut lines = head_str.lines();
                    let req_line = lines.next().unwrap_or("");
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET").to_string();
                    let path = parts.next().unwrap_or("/").to_string();

                    let mut headers = HashMap::new();
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                        }
                    }

                    let content_len: usize = headers
                        .get("content-length")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0);
                    let mut body = buf[header_end..filled].to_vec();
                    while body.len() < content_len {
                        let mut tmp = vec![0u8; (content_len - body.len()).min(8192)];
                        let Ok(n) = sock.read(&mut tmp).await else {
                            return;
                        };
                        if n == 0 {
                            break;
                        }
                        body.extend_from_slice(&tmp[..n]);
                    }
                    body.truncate(content_len);

                    let (status, extra_headers, resp_body) =
                        handle_request(&st_conn, &method, &path, &headers, &body);

                    let mut resp = format!(
                        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                        status,
                        resp_body.len()
                    );
                    for (hk, hv) in extra_headers {
                        resp.push_str(&format!("{}: {}\r\n", hk, hv));
                    }
                    resp.push_str("\r\n");
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.write_all(resp_body.as_bytes()).await;
                });
            }
        });

        Ok(Self {
            addr,
            state,
            handle,
        })
    }

    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn set_config(&self, cfg: MockServerConfig) {
        self.state.lock().unwrap().config = cfg;
    }

    pub fn uploaded_count(&self) -> usize {
        self.state.lock().unwrap().uploaded_payloads.len()
    }

    pub fn uploaded_payloads(&self) -> Vec<AnonymousUploadPayload> {
        self.state.lock().unwrap().uploaded_payloads.clone()
    }
}

impl Drop for MockStatsServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

fn find_subseq(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn err_body(code: &str, message: &str) -> String {
    serde_json::json!({
        "error": {
            "code": code,
            "message": message
        }
    })
    .to_string()
}

fn compute_server_dedup_key(m: &IngestMatchPayload) -> String {
    let mut team_sig: Vec<_> = m
        .teams
        .iter()
        .map(|t| format!("{}:{}:{:?}", t.alliance, t.placement, t.score))
        .collect();
    team_sig.sort();
    let mut player_sig: Vec<_> = m
        .players
        .iter()
        .map(|p| {
            format!(
                "{}:{}:{}/{}/{}:{}:{}:{}",
                p.team_slot,
                p.job.as_str(),
                p.kills,
                p.deaths,
                p.assists,
                p.damage_dealt,
                p.damage_taken,
                p.healing_done
            )
        })
        .collect();
    player_sig.sort();
    format!(
        "{}|{}|{}",
        m.ruleset.as_str(),
        team_sig.join(","),
        player_sig.join(",")
    )
}

fn build_mock_snapshot_json() -> String {
    let scope = serde_json::json!({
        "totals": {
            "matches": 1240,
            "teamSamples": 3720,
            "playerSamples": 89280
        },
        "jobs": [
            {
                "job": "GNB",
                "role": "tank",
                "samples": 4200,
                "matches": 1100,
                "winRate": 0.341,
                "avgKills": 4.1,
                "avgDeaths": 1.8,
                "avgAssists": 24.5,
                "avgDamageDealt": 1120000.0,
                "avgDamageDealtPlayers": 1120000.0,
                "avgDamageDealtObjects": 0.0,
                "damageSplitSamples": 4200,
                "avgDamageTaken": 780000.0,
                "avgHealingDone": 690000.0
            }
        ],
        "roles": [
            {
                "role": "tank",
                "samples": 20000,
                "matches": 1240,
                "winRate": 0.333,
                "avgKills": 3.4,
                "avgDeaths": 2.1,
                "avgAssists": 21.8,
                "avgDamageDealt": 985000.0,
                "avgDamageDealtPlayers": 985000.0,
                "avgDamageDealtObjects": 0.0,
                "damageSplitSamples": 20000,
                "avgDamageTaken": 612000.0,
                "avgHealingDone": 540000.0
            }
        ]
    });

    let shatter_scope = serde_json::json!({
        "totals": {
            "matches": 310,
            "teamSamples": 930,
            "playerSamples": 22320
        },
        "jobs": [
            {
                "job": "GNB",
                "role": "tank",
                "samples": 1000,
                "matches": 280,
                "winRate": 0.345,
                "avgKills": 3.8,
                "avgDeaths": 1.9,
                "avgAssists": 22.0,
                "avgDamageDealt": 1280000.0,
                "avgDamageDealtPlayers": 960000.0,
                "avgDamageDealtObjects": 320000.0,
                "damageSplitSamples": 1000,
                "avgDamageTaken": 760000.0,
                "avgHealingDone": 640000.0
            }
        ],
        "roles": [
            {
                "role": "tank",
                "samples": 5000,
                "matches": 310,
                "winRate": 0.333,
                "avgKills": 3.2,
                "avgDeaths": 2.0,
                "avgAssists": 20.5,
                "avgDamageDealt": 1150000.0,
                "avgDamageDealtPlayers": 850000.0,
                "avgDamageDealtObjects": 300000.0,
                "damageSplitSamples": 5000,
                "avgDamageTaken": 600000.0,
                "avgHealingDone": 520000.0
            }
        ]
    });

    serde_json::json!({
        "version": 1,
        "generation": "s12-mock0001",
        "generatedAt": "2026-12-24T00:00:00Z",
        "filters": {
            "currentPatch": "7.4",
            "patches": [
                {
                    "patch": "7.4",
                    "isCurrent": true,
                    "flChanged": null,
                    "matches": 1240,
                    "firstPlayedAt": "2025-12-16T00:00:00Z",
                    "lastPlayedAt": "2026-12-24T00:00:00Z"
                },
                {
                    "patch": "7.3",
                    "isCurrent": false,
                    "flChanged": false,
                    "matches": 800,
                    "firstPlayedAt": "2025-08-05T00:00:00Z",
                    "lastPlayedAt": "2025-12-15T23:59:00Z"
                }
            ]
        },
        "statsByScope": {
            "all": scope,
            "secure": scope,
            "seize": scope,
            "shatter": shatter_scope,
            "triumph": scope,
            "naadam": scope
        }
    })
    .to_string()
}

fn handle_request(
    state: &Arc<Mutex<MockState>>,
    method: &str,
    path: &str,
    headers: &HashMap<String, String>,
    body: &[u8],
) -> (&'static str, Vec<(&'static str, String)>, String) {
    let mut st = state.lock().unwrap();
    let route = path.split('?').next().unwrap_or(path);

    // Non-browser API routes reject any Origin header
    if (route.starts_with("/api/auth/") || route == "/api/ingest") && headers.contains_key("origin")
    {
        return (
            "403 Forbidden",
            vec![],
            err_body("FORBIDDEN_ORIGIN", "Origin header is not permitted"),
        );
    }

    match (method, route) {
        ("GET", "/api/version") => {
            let tok = headers
                .get("authorization")
                .and_then(|h| h.strip_prefix("Bearer "));
            let valid_auth = tok.is_some_and(|t| st.tokens.contains_key(t));
            let mut body_val = serde_json::json!({
                "service": "flstats-api",
                "apiVersion": "1.0.0"
            });
            if valid_auth {
                body_val["ingest"] = serde_json::json!({
                    "supportedSchemaVersions": [1],
                    "minCollectorVersion": if st.config.force_upgrade_426 { "0.1.1" } else { "0.1.0" },
                    "acceptingUploads": !st.config.uploads_paused
                });
            }
            ("200 OK", vec![], body_val.to_string())
        }
        ("GET", "/api/snapshot") => {
            let etag = "\"snapshot-7.4-gen12\"".to_string();
            if headers.get("if-none-match").map(String::as_str) == Some(etag.as_str()) {
                return ("304 Not Modified", vec![("ETag", etag)], String::new());
            }
            ("200 OK", vec![("ETag", etag)], build_mock_snapshot_json())
        }
        ("GET", "/api/filters") => {
            let etag = "\"filters-7.4-gen12\"".to_string();
            if headers.get("if-none-match").map(String::as_str) == Some(etag.as_str()) {
                return ("304 Not Modified", vec![("ETag", etag)], String::new());
            }
            (
                "200 OK",
                vec![("ETag", etag)],
                serde_json::json!({
                    "currentPatch": "7.4",
                    "patches": [
                        { "patch": "7.4", "isCurrent": true, "flChanged": true, "matches": 1240, "firstPlayedAt": "2025-12-16T00:00:00Z" },
                        { "patch": "7.3", "isCurrent": false, "flChanged": false, "matches": 800, "firstPlayedAt": "2025-08-05T00:00:00Z" }
                    ]
                })
                .to_string(),
            )
        }
        ("POST", "/api/auth/challenge") => {
            let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
            let lid = v["lodestoneId"].as_str().unwrap_or("").to_string();
            if lid.is_empty()
                || lid.len() > 12
                || lid.starts_with('0')
                || !lid.chars().all(|c| c.is_ascii_digit())
            {
                return (
                    "400 Bad Request",
                    vec![],
                    err_body("INVALID_LODESTONE_ID", "Invalid Lodestone ID"),
                );
            }
            let cid = format!("chg_{}", Uuid::new_v4().simple());
            let code = format!("AE-STATS-{}", &cid[4..12].to_uppercase());
            st.challenges.insert(cid.clone(), (lid, code.clone()));
            (
                "200 OK",
                vec![],
                serde_json::json!({
                    "challengeId": cid,
                    "oneTimeCode": code,
                    "expiresAt": "2026-12-24T23:59:59Z"
                })
                .to_string(),
            )
        }
        ("POST", "/api/auth/verify") => {
            let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
            let cid = v["challengeId"].as_str().unwrap_or("");
            let Some((lid, _code)) = st.challenges.get(cid).cloned() else {
                return (
                    "400 Bad Request",
                    vec![],
                    err_body("CHALLENGE_EXPIRED", "Challenge expired or unknown"),
                );
            };
            // Retryable transient states do NOT consume the challenge
            if st.config.auth_busy {
                return (
                    "503 Service Unavailable",
                    vec![("Retry-After", "60".to_string())],
                    err_body("AUTH_BUSY", "Auth verification busy"),
                );
            }
            if st.config.lodestone_maintenance {
                return (
                    "503 Service Unavailable",
                    vec![],
                    err_body("LODESTONE_UNAVAILABLE", "Lodestone unavailable"),
                );
            }
            if st.config.missing_code_lodestone_ids.contains(&lid) {
                return (
                    "409 Conflict",
                    vec![],
                    err_body("CODE_NOT_FOUND_IN_PROFILE", "One-time code not found"),
                );
            }

            // Consume challenge for terminal outcomes
            st.challenges.remove(cid);

            if st.config.not_found_lodestone_ids.contains(&lid) {
                return (
                    "404 Not Found",
                    vec![],
                    err_body("CHARACTER_NOT_FOUND", "Character not found"),
                );
            }
            if st.config.suspended_lodestone_ids.contains(&lid) {
                return (
                    "403 Forbidden",
                    vec![],
                    err_body("CONTRIBUTOR_SUSPENDED", "Contributor suspended"),
                );
            }
            if st.config.non_jp_lodestone_ids.contains(&lid) {
                return (
                    "403 Forbidden",
                    vec![],
                    err_body(
                        "UNSUPPORTED_DC_REGION",
                        "Only JP Data Centers are supported",
                    ),
                );
            }

            // Revoke old token on re-authentication
            let mut reauthenticated = false;
            if let Some(old_tok) = st.active_tokens_by_user.remove(&lid) {
                st.tokens.remove(&old_tok);
                reauthenticated = true;
            }
            let new_tok = format!("aes_live_{}", Uuid::new_v4().simple());
            st.active_tokens_by_user
                .insert(lid.clone(), new_tok.clone());
            st.tokens.insert(new_tok.clone(), lid);
            (
                "200 OK",
                vec![],
                serde_json::json!({
                    "sessionToken": new_tok,
                    "region": "JP",
                    "reauthenticated": reauthenticated
                })
                .to_string(),
            )
        }
        ("POST", "/api/auth/revoke") => {
            if let Some(tok) = headers
                .get("authorization")
                .and_then(|h| h.strip_prefix("Bearer "))
            {
                if let Some(lid) = st.tokens.remove(tok) {
                    st.active_tokens_by_user.remove(&lid);
                }
            }
            ("200 OK", vec![], r#"{"revoked":true}"#.to_string())
        }
        ("POST", "/api/ingest") => {
            let tok = headers
                .get("authorization")
                .and_then(|h| h.strip_prefix("Bearer "))
                .unwrap_or("");
            if !st.tokens.contains_key(tok) {
                return (
                    "401 Unauthorized",
                    vec![],
                    err_body("UNAUTHORIZED", "Invalid or revoked session token"),
                );
            }
            if st.config.uploads_paused {
                return (
                    "503 Service Unavailable",
                    vec![("Retry-After", "300".to_string())],
                    err_body("UPLOADS_PAUSED", "Uploads are temporarily paused"),
                );
            }
            if st.config.force_upgrade_426 {
                return (
                    "426 Upgrade Required",
                    vec![],
                    serde_json::json!({
                        "error": {
                            "code": "UPGRADE_REQUIRED",
                            "message": "Client upgrade required",
                            "compatibility": {
                                "supportedSchemaVersions": [1],
                                "minCollectorVersion": "0.1.1",
                                "acceptingUploads": true
                            }
                        }
                    })
                    .to_string(),
                );
            }
            if body.len() > MAX_INGEST_BYTES {
                return (
                    "413 Payload Too Large",
                    vec![],
                    err_body("PAYLOAD_TOO_LARGE", "Compressed body too large"),
                );
            }
            let decoded_bytes =
                if headers.get("content-encoding").map(String::as_str) == Some("gzip") {
                    let mut dec = GzDecoder::new(body);
                    let mut out = Vec::new();
                    if dec.read_to_end(&mut out).is_err() {
                        return (
                            "400 Bad Request",
                            vec![],
                            err_body("INVALID_GZIP", "Failed to decompress gzip payload"),
                        );
                    }
                    out
                } else {
                    body.to_vec()
                };
            if decoded_bytes.len() > MAX_INGEST_BYTES {
                return (
                    "413 Payload Too Large",
                    vec![],
                    err_body("PAYLOAD_TOO_LARGE", "Decompressed body too large"),
                );
            }

            let Ok(payload) = serde_json::from_slice::<AnonymousUploadPayload>(&decoded_bytes)
            else {
                return (
                    "400 Bad Request",
                    vec![],
                    err_body("VALIDATION_ERROR", "Invalid ingest payload schema"),
                );
            };
            if payload.schema_version != 1
                || payload.matches.is_empty()
                || payload.matches.len() > 5
            {
                return (
                    "400 Bad Request",
                    vec![],
                    err_body("VALIDATION_ERROR", "Invalid schemaVersion or match count"),
                );
            }

            let mut accepted = 0u32;
            let mut duplicates = 0u32;
            let mut results = Vec::with_capacity(payload.matches.len());

            for m in &payload.matches {
                if !is_valid_ulid(&m.match_id) || m.patch.trim().is_empty() || m.teams.len() != 3 {
                    return (
                        "400 Bad Request",
                        vec![],
                        err_body("VALIDATION_ERROR", "Invalid matchId, patch, or teams"),
                    );
                }
                let fp = compute_server_dedup_key(m);
                if st.seen_match_ids.contains(&m.match_id) || st.seen_fingerprints.contains(&fp) {
                    duplicates += 1;
                    results.push(serde_json::json!({
                        "matchId": m.match_id,
                        "status": "duplicate"
                    }));
                } else {
                    st.seen_match_ids.insert(m.match_id.clone());
                    st.seen_fingerprints.insert(fp);
                    accepted += 1;
                    results.push(serde_json::json!({
                        "matchId": m.match_id,
                        "status": "accepted"
                    }));
                }
            }
            if accepted > 0 {
                st.uploaded_payloads.push(payload);
            }
            (
                "200 OK",
                vec![],
                serde_json::json!({
                    "ok": true,
                    "accepted": accepted,
                    "duplicates": duplicates,
                    "results": results
                })
                .to_string(),
            )
        }
        _ => (
            "404 Not Found",
            vec![],
            err_body("NOT_FOUND", "Endpoint not found"),
        ),
    }
}
