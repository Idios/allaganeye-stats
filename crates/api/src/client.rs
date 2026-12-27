use allaganeye_core::{is_valid_ulid, AnonymousUploadPayload};
use flate2::write::GzEncoder;
use flate2::Compression;
use reqwest::header::{AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::io::Write;
use std::time::Duration;
use thiserror::Error;

pub const MAX_INGEST_BYTES: usize = 100 * 1024;

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("API_HTTPS_REQUIRED: 本番通信は HTTPS が必須です ({0})")]
    HttpsRequired(String),
    #[error(
        "API_INVALID_LODESTONE_ID: Lodestone キャラクターIDは先頭0以外の1〜12桁の半角数字で入力してください"
    )]
    InvalidLodestoneId,
    #[error("API_UPGRADE_REQUIRED: アプリの更新が必要です（最小バージョン: {min_version}）")]
    UpgradeRequired { min_version: String },
    #[error("API_UNSUPPORTED_DC: v1 の統計サイト送信は日本DC限定です（個人戦績と全体統計比較は継続利用できます）")]
    UnsupportedDcRegion,
    #[error("API_CONTRIBUTOR_SUSPENDED: このアカウントからのデータ送信は現在停止されています")]
    ContributorSuspended,
    #[error("API_CHARACTER_NOT_FOUND: 指定された Lodestone キャラクターが見つかりませんでした")]
    CharacterNotFound,
    #[error("API_CODE_NOT_FOUND: Lodestone の自己紹介欄にワンタイムコードが見つかりません")]
    CodeNotFoundInProfile,
    #[error("API_CHALLENGE_EXPIRED: ワンタイムコードの有効期限が切れました。再発行してください")]
    ChallengeExpired,
    #[error("API_UNAUTHORIZED: 認証トークンが無効または失効しています（再認証してください）")]
    Unauthorized,
    #[error("API_RATE_LIMITED: リクエスト制限中です（{retry_after_secs:?}秒後に再試行）")]
    RateLimited { retry_after_secs: Option<u64> },
    #[error("API_AUTH_BUSY: 認証リクエストが混み合っています（しばらく待って再試行してください）")]
    AuthBusy { retry_after_secs: Option<u64> },
    #[error("API_UPLOADS_PAUSED: 統計サイト側で戦績の受付を一時停止中です（自動再送待機中）")]
    UploadsPaused { retry_after_secs: Option<u64> },
    #[error("API_LODESTONE_UNAVAILABLE: Lodestone がメンテナンス中または一時的に応答していません")]
    LodestoneUnavailable,
    #[error("API_SCHEMA_REJECTED: サーバー側スキーマ検証エラー ({0})")]
    SchemaRejected(String),
    #[error("API_NETWORK_ERROR: 通信エラー: {0}")]
    Network(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IngestCompatibility {
    pub supported_schema_versions: Vec<u32>,
    pub min_collector_version: String,
    pub accepting_uploads: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionResponse {
    pub service: String,
    pub api_version: String,
    pub ingest: Option<IngestCompatibility>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotPatchInfo {
    pub patch: String,
    #[serde(default)]
    pub is_current: bool,
    #[serde(default)]
    pub fl_changed: Option<bool>,
    #[serde(default)]
    pub matches: u64,
    #[serde(default)]
    pub first_played_at: Option<String>,
    #[serde(default)]
    pub last_played_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFilters {
    pub current_patch: Option<String>,
    #[serde(default)]
    pub patches: Vec<SnapshotPatchInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotTotals {
    #[serde(default)]
    pub matches: u64,
    #[serde(default)]
    pub team_samples: u64,
    #[serde(default)]
    pub player_samples: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotJobRow {
    pub job: String,
    #[serde(default)]
    pub role: String,
    pub samples: u64,
    #[serde(default)]
    pub matches: u64,
    #[serde(default)]
    pub win_rate: Option<f64>,
    #[serde(default)]
    pub avg_kills: f64,
    #[serde(default)]
    pub avg_deaths: f64,
    #[serde(default)]
    pub avg_assists: f64,
    #[serde(default)]
    pub avg_damage_dealt: f64,
    #[serde(default)]
    pub avg_damage_dealt_players: Option<f64>,
    #[serde(default)]
    pub avg_damage_dealt_objects: Option<f64>,
    #[serde(default)]
    pub damage_split_samples: u64,
    #[serde(default)]
    pub avg_damage_taken: f64,
    #[serde(default)]
    pub avg_healing_done: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotRoleRow {
    pub role: String,
    pub samples: u64,
    #[serde(default)]
    pub matches: u64,
    #[serde(default)]
    pub win_rate: Option<f64>,
    #[serde(default)]
    pub avg_kills: f64,
    #[serde(default)]
    pub avg_deaths: f64,
    #[serde(default)]
    pub avg_assists: f64,
    #[serde(default)]
    pub avg_damage_dealt: f64,
    #[serde(default)]
    pub avg_damage_dealt_players: Option<f64>,
    #[serde(default)]
    pub avg_damage_dealt_objects: Option<f64>,
    #[serde(default)]
    pub damage_split_samples: u64,
    #[serde(default)]
    pub avg_damage_taken: f64,
    #[serde(default)]
    pub avg_healing_done: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotScopeStats {
    #[serde(default)]
    pub totals: SnapshotTotals,
    #[serde(default)]
    pub jobs: Vec<SnapshotJobRow>,
    #[serde(default)]
    pub roles: Vec<SnapshotRoleRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotResponse {
    pub version: u32,
    #[serde(default)]
    pub generation: Option<serde_json::Value>,
    pub generated_at: String,
    pub filters: SnapshotFilters,
    #[serde(default)]
    pub stats_by_scope: HashMap<String, SnapshotScopeStats>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicPatchInfo {
    pub patch: String,
    pub label: String,
    pub released_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicPatchesResponse {
    pub current_patch: String,
    pub patches: Vec<PublicPatchInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicOverallStats {
    pub win_rate: f64,
    pub avg_kills: f64,
    pub avg_deaths: f64,
    pub avg_assists: f64,
    pub avg_damage_to_players: f64,
    pub avg_damage_to_objects: Option<f64>,
    pub avg_damage_taken: f64,
    pub avg_healing: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicJobSummary {
    pub job_id: String,
    pub sample_rows: u64,
    pub win_rate: f64,
    pub avg_kills: f64,
    pub avg_deaths: f64,
    pub avg_assists: f64,
    pub avg_damage_to_players: f64,
    pub avg_damage_to_objects: Option<f64>,
    pub avg_damage_taken: f64,
    pub avg_healing: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicSummaryResponse {
    pub patch: String,
    pub rule_id: String,
    pub sample_matches: u64,
    pub updated_at: String,
    pub overall: PublicOverallStats,
    pub by_job: Vec<PublicJobSummary>,
}

impl SnapshotResponse {
    pub fn to_public_patches(&self) -> PublicPatchesResponse {
        let current_patch = self
            .filters
            .current_patch
            .clone()
            .or_else(|| {
                self.filters
                    .patches
                    .iter()
                    .find(|p| p.is_current)
                    .map(|p| p.patch.clone())
            })
            .or_else(|| self.filters.patches.first().map(|p| p.patch.clone()))
            .unwrap_or_default();

        let patches = self
            .filters
            .patches
            .iter()
            .map(|p| PublicPatchInfo {
                patch: p.patch.clone(),
                label: format!("Patch {}", p.patch),
                released_at: p.first_played_at.clone().unwrap_or_default(),
            })
            .collect();

        PublicPatchesResponse {
            current_patch,
            patches,
        }
    }

    pub fn to_public_summary(&self, requested_patch: &str, rule_id: &str) -> PublicSummaryResponse {
        let patch = if requested_patch.trim().is_empty() {
            self.to_public_patches().current_patch
        } else {
            requested_patch.to_string()
        };

        let Some(scope) = self.stats_by_scope.get(rule_id) else {
            return PublicSummaryResponse {
                patch,
                rule_id: rule_id.to_string(),
                sample_matches: 0,
                updated_at: self.generated_at.clone(),
                overall: PublicOverallStats {
                    win_rate: 0.0,
                    avg_kills: 0.0,
                    avg_deaths: 0.0,
                    avg_assists: 0.0,
                    avg_damage_to_players: 0.0,
                    avg_damage_to_objects: None,
                    avg_damage_taken: 0.0,
                    avg_healing: 0.0,
                },
                by_job: Vec::new(),
            };
        };

        // Compute samples-weighted overall averages from roles[] (fallback to jobs[] if roles[] suppressed).
        let overall = if !scope.roles.is_empty() {
            weighted_overall_from_roles(&scope.roles, rule_id)
        } else {
            weighted_overall_from_jobs(&scope.jobs, rule_id)
        };

        let by_job = scope
            .jobs
            .iter()
            .map(|j| {
                let dmg_players = if j.damage_split_samples > 0 {
                    j.avg_damage_dealt_players.unwrap_or(j.avg_damage_dealt)
                } else {
                    j.avg_damage_dealt
                };
                let dmg_objects = if rule_id == "shatter" && j.damage_split_samples > 0 {
                    j.avg_damage_dealt_objects
                } else {
                    None
                };
                PublicJobSummary {
                    job_id: j.job.clone(),
                    sample_rows: j.samples,
                    win_rate: j.win_rate.unwrap_or(0.0),
                    avg_kills: j.avg_kills,
                    avg_deaths: j.avg_deaths,
                    avg_assists: j.avg_assists,
                    avg_damage_to_players: dmg_players,
                    avg_damage_to_objects: dmg_objects,
                    avg_damage_taken: j.avg_damage_taken,
                    avg_healing: j.avg_healing_done,
                }
            })
            .collect();

        PublicSummaryResponse {
            patch,
            rule_id: rule_id.to_string(),
            sample_matches: scope.totals.matches,
            updated_at: self.generated_at.clone(),
            overall,
            by_job,
        }
    }
}

fn weighted_overall_from_roles(roles: &[SnapshotRoleRow], rule_id: &str) -> PublicOverallStats {
    let total_samples: u64 = roles.iter().map(|r| r.samples).sum();
    if total_samples == 0 {
        return PublicOverallStats {
            win_rate: 0.0,
            avg_kills: 0.0,
            avg_deaths: 0.0,
            avg_assists: 0.0,
            avg_damage_to_players: 0.0,
            avg_damage_to_objects: None,
            avg_damage_taken: 0.0,
            avg_healing: 0.0,
        };
    }
    let denom = total_samples as f64;
    let split_total: u64 = roles.iter().map(|r| r.damage_split_samples).sum();
    let dmg_players = if split_total > 0 {
        roles
            .iter()
            .map(|r| {
                r.avg_damage_dealt_players.unwrap_or(r.avg_damage_dealt)
                    * r.damage_split_samples as f64
            })
            .sum::<f64>()
            / split_total as f64
    } else {
        roles
            .iter()
            .map(|r| r.avg_damage_dealt * r.samples as f64)
            .sum::<f64>()
            / denom
    };
    let dmg_objects = if rule_id == "shatter" && split_total > 0 {
        Some(
            roles
                .iter()
                .map(|r| r.avg_damage_dealt_objects.unwrap_or(0.0) * r.damage_split_samples as f64)
                .sum::<f64>()
                / split_total as f64,
        )
    } else {
        None
    };

    PublicOverallStats {
        win_rate: roles
            .iter()
            .map(|r| r.win_rate.unwrap_or(0.0) * r.samples as f64)
            .sum::<f64>()
            / denom,
        avg_kills: roles
            .iter()
            .map(|r| r.avg_kills * r.samples as f64)
            .sum::<f64>()
            / denom,
        avg_deaths: roles
            .iter()
            .map(|r| r.avg_deaths * r.samples as f64)
            .sum::<f64>()
            / denom,
        avg_assists: roles
            .iter()
            .map(|r| r.avg_assists * r.samples as f64)
            .sum::<f64>()
            / denom,
        avg_damage_to_players: dmg_players,
        avg_damage_to_objects: dmg_objects,
        avg_damage_taken: roles
            .iter()
            .map(|r| r.avg_damage_taken * r.samples as f64)
            .sum::<f64>()
            / denom,
        avg_healing: roles
            .iter()
            .map(|r| r.avg_healing_done * r.samples as f64)
            .sum::<f64>()
            / denom,
    }
}

fn weighted_overall_from_jobs(jobs: &[SnapshotJobRow], rule_id: &str) -> PublicOverallStats {
    let total_samples: u64 = jobs.iter().map(|r| r.samples).sum();
    if total_samples == 0 {
        return PublicOverallStats {
            win_rate: 0.0,
            avg_kills: 0.0,
            avg_deaths: 0.0,
            avg_assists: 0.0,
            avg_damage_to_players: 0.0,
            avg_damage_to_objects: None,
            avg_damage_taken: 0.0,
            avg_healing: 0.0,
        };
    }
    let denom = total_samples as f64;
    let split_total: u64 = jobs.iter().map(|r| r.damage_split_samples).sum();
    let dmg_players = if split_total > 0 {
        jobs.iter()
            .map(|r| {
                r.avg_damage_dealt_players.unwrap_or(r.avg_damage_dealt)
                    * r.damage_split_samples as f64
            })
            .sum::<f64>()
            / split_total as f64
    } else {
        jobs.iter()
            .map(|r| r.avg_damage_dealt * r.samples as f64)
            .sum::<f64>()
            / denom
    };
    let dmg_objects = if rule_id == "shatter" && split_total > 0 {
        Some(
            jobs.iter()
                .map(|r| r.avg_damage_dealt_objects.unwrap_or(0.0) * r.damage_split_samples as f64)
                .sum::<f64>()
                / split_total as f64,
        )
    } else {
        None
    };

    PublicOverallStats {
        win_rate: jobs
            .iter()
            .map(|r| r.win_rate.unwrap_or(0.0) * r.samples as f64)
            .sum::<f64>()
            / denom,
        avg_kills: jobs
            .iter()
            .map(|r| r.avg_kills * r.samples as f64)
            .sum::<f64>()
            / denom,
        avg_deaths: jobs
            .iter()
            .map(|r| r.avg_deaths * r.samples as f64)
            .sum::<f64>()
            / denom,
        avg_assists: jobs
            .iter()
            .map(|r| r.avg_assists * r.samples as f64)
            .sum::<f64>()
            / denom,
        avg_damage_to_players: dmg_players,
        avg_damage_to_objects: dmg_objects,
        avg_damage_taken: jobs
            .iter()
            .map(|r| r.avg_damage_taken * r.samples as f64)
            .sum::<f64>()
            / denom,
        avg_healing: jobs
            .iter()
            .map(|r| r.avg_healing_done * r.samples as f64)
            .sum::<f64>()
            / denom,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAuthChallengeResponse {
    challenge_id: String,
    one_time_code: String,
    expires_at: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthChallengeResponse {
    pub challenge_id: String,
    pub lodestone_id: String,
    pub one_time_code: String,
    pub expires_at: String,
}

impl fmt::Debug for AuthChallengeResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthChallengeResponse")
            .field("challenge_id", &self.challenge_id)
            .field("lodestone_id", &self.lodestone_id)
            .field("one_time_code", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthVerifyResponse {
    pub session_token: String,
    pub region: String,
    pub reauthenticated: bool,
}

impl fmt::Debug for AuthVerifyResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthVerifyResponse")
            .field("session_token", &"[REDACTED]")
            .field("region", &self.region)
            .field("reauthenticated", &self.reauthenticated)
            .finish()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IngestMatchResult {
    match_id: String,
    status: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IngestResponseBody {
    ok: bool,
    #[serde(default)]
    results: Vec<IngestMatchResult>,
}

#[derive(Debug, Deserialize)]
struct ErrorEnvelope {
    error: Option<ErrorDetail>,
}

#[derive(Debug, Deserialize)]
struct ErrorDetail {
    code: Option<String>,
    message: Option<String>,
    compatibility: Option<IngestCompatibility>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadOutcome {
    Accepted,
    Deduplicated,
}

#[derive(Debug, Clone)]
pub enum EtagFetchResult<T> {
    NotModified,
    Updated { data: T, etag: Option<String> },
}

/// Compare two `MAJOR.MINOR.PATCH` semver strings. Returns `true` if `current < min_required`.
pub fn is_version_below(current: &str, min_required: &str) -> bool {
    let parse = |s: &str| -> Option<(u64, u64, u64)> {
        let core = s.split('-').next().unwrap_or(s);
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        Some((major, minor, patch))
    };
    match (parse(current), parse(min_required)) {
        (Some(cur), Some(min)) => cur < min,
        _ => false,
    }
}

pub struct ApiClient {
    base_url: String,
    client_version: String,
    http: Client,
}

impl ApiClient {
    /// Enforce HTTPS for all production traffic. Loopback HTTP is allowed ONLY when
    /// `allow_local_mock == true` and host is `127.0.0.1` or `localhost`.
    pub fn new(
        base_url: &str,
        client_version: &str,
        allow_local_mock: bool,
    ) -> Result<Self, ApiError> {
        let trimmed = base_url.trim_end_matches('/');
        let is_https = trimmed.starts_with("https://");
        let is_loopback_http = trimmed.starts_with("http://127.0.0.1:")
            || trimmed.starts_with("http://localhost:")
            || trimmed == "http://127.0.0.1"
            || trimmed == "http://localhost";

        if !(is_https || (allow_local_mock && is_loopback_http)) {
            return Err(ApiError::HttpsRequired(trimmed.to_string()));
        }

        let http = Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent(format!("allaganeye-stats/{}", client_version))
            .build()
            .map_err(|e| ApiError::Network(e.to_string()))?;

        Ok(Self {
            base_url: trimmed.to_string(),
            client_version: client_version.to_string(),
            http,
        })
    }

    pub fn client_version(&self) -> &str {
        &self.client_version
    }

    /// Pre-upload compatibility check (`GET /api/version` with Bearer token).
    /// If the server omits `ingest`, the token is treated as invalid/revoked (`Unauthorized`).
    pub async fn check_compatibility(
        &self,
        session_token: &str,
    ) -> Result<IngestCompatibility, ApiError> {
        let url = format!("{}/api/version", self.base_url);
        let resp = self
            .http
            .get(&url)
            .header(AUTHORIZATION, format!("Bearer {}", session_token))
            .send()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;
        let resp = Self::check_error_response(resp).await?;
        let ver = resp
            .json::<VersionResponse>()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;
        ver.ingest.ok_or(ApiError::Unauthorized)
    }

    /// Unauthenticated public snapshot endpoint (`GET /api/snapshot`) with ETag caching.
    pub async fn fetch_public_snapshot(
        &self,
        patch: Option<&str>,
        cached_etag: Option<&str>,
    ) -> Result<EtagFetchResult<SnapshotResponse>, ApiError> {
        let url = match patch.map(str::trim).filter(|s| !s.is_empty()) {
            Some(p) => format!("{}/api/snapshot?patch={}", self.base_url, p),
            None => format!("{}/api/snapshot", self.base_url),
        };
        let mut req = self.http.get(&url);
        if let Some(etag) = cached_etag {
            req = req.header(IF_NONE_MATCH, etag);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;
        if resp.status() == StatusCode::NOT_MODIFIED {
            return Ok(EtagFetchResult::NotModified);
        }
        let resp = Self::check_error_response(resp).await?;
        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        let data = resp
            .json::<SnapshotResponse>()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;
        Ok(EtagFetchResult::Updated { data, etag })
    }

    /// Unauthenticated public patches list extracted from `GET /api/snapshot` with ETag caching.
    pub async fn fetch_public_patches(
        &self,
        cached_etag: Option<&str>,
    ) -> Result<EtagFetchResult<PublicPatchesResponse>, ApiError> {
        match self.fetch_public_snapshot(None, cached_etag).await? {
            EtagFetchResult::NotModified => Ok(EtagFetchResult::NotModified),
            EtagFetchResult::Updated { data, etag } => Ok(EtagFetchResult::Updated {
                data: data.to_public_patches(),
                etag,
            }),
        }
    }

    /// Unauthenticated public summary extracted from `GET /api/snapshot` with ETag caching.
    pub async fn fetch_public_summary(
        &self,
        patch: &str,
        rule_id: &str,
        cached_etag: Option<&str>,
    ) -> Result<EtagFetchResult<PublicSummaryResponse>, ApiError> {
        let patch_arg = if patch.trim().is_empty() {
            None
        } else {
            Some(patch)
        };
        match self.fetch_public_snapshot(patch_arg, cached_etag).await? {
            EtagFetchResult::NotModified => Ok(EtagFetchResult::NotModified),
            EtagFetchResult::Updated { data, etag } => Ok(EtagFetchResult::Updated {
                data: data.to_public_summary(patch, rule_id),
                etag,
            }),
        }
    }

    pub async fn request_auth_challenge(
        &self,
        lodestone_id: &str,
    ) -> Result<AuthChallengeResponse, ApiError> {
        let trimmed = lodestone_id.trim();
        if trimmed.is_empty()
            || trimmed.len() > 12
            || trimmed.starts_with('0')
            || !trimmed.chars().all(|c| c.is_ascii_digit())
        {
            return Err(ApiError::InvalidLodestoneId);
        }
        let url = format!("{}/api/auth/challenge", self.base_url);
        let resp = self
            .http
            .post(&url)
            .json(&serde_json::json!({ "lodestoneId": trimmed }))
            .send()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;
        let resp = Self::check_error_response(resp).await?;
        let raw = resp
            .json::<RawAuthChallengeResponse>()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;
        Ok(AuthChallengeResponse {
            challenge_id: raw.challenge_id,
            lodestone_id: trimmed.to_string(),
            one_time_code: raw.one_time_code,
            expires_at: raw.expires_at,
        })
    }

    pub async fn verify_auth_challenge(
        &self,
        challenge_id: &str,
    ) -> Result<AuthVerifyResponse, ApiError> {
        let url = format!("{}/api/auth/verify", self.base_url);
        let resp = self
            .http
            .post(&url)
            .json(&serde_json::json!({ "challengeId": challenge_id }))
            .send()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;
        let resp = Self::check_error_response(resp).await?;
        resp.json::<AuthVerifyResponse>()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))
    }

    pub async fn revoke_auth(&self, session_token: &str) -> Result<(), ApiError> {
        let url = format!("{}/api/auth/revoke", self.base_url);
        let resp = self
            .http
            .post(&url)
            .header(AUTHORIZATION, format!("Bearer {}", session_token))
            .send()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;
        if resp.status() == StatusCode::UNAUTHORIZED || resp.status().is_success() {
            return Ok(());
        }
        Self::check_error_response(resp).await?;
        Ok(())
    }

    /// Upload a verified, strictly anonymized Full match (`POST /api/ingest`) using gzip & Bearer auth.
    pub async fn upload_match_json(
        &self,
        session_token: &str,
        match_id: &str,
        payload_json: &str,
    ) -> Result<UploadOutcome, ApiError> {
        if !is_valid_ulid(match_id) {
            return Err(ApiError::SchemaRejected(
                "matchId must be a valid 26-character ULID".to_string(),
            ));
        }
        if payload_json.len() > MAX_INGEST_BYTES {
            return Err(ApiError::SchemaRejected(format!(
                "uncompressed payload exceeds {} bytes",
                MAX_INGEST_BYTES
            )));
        }
        // Structural safeguard: ensure payload parses as finalized AnonymousUploadPayload
        let parsed: AnonymousUploadPayload = serde_json::from_str(payload_json)
            .map_err(|e| ApiError::SchemaRejected(e.to_string()))?;
        if parsed.schema_version != 1 || parsed.matches.is_empty() || parsed.matches.len() > 5 {
            return Err(ApiError::SchemaRejected(
                "invalid schemaVersion or matches batch size".to_string(),
            ));
        }

        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(payload_json.as_bytes())
            .map_err(|e| ApiError::Network(e.to_string()))?;
        let compressed = gz.finish().map_err(|e| ApiError::Network(e.to_string()))?;
        if compressed.len() > MAX_INGEST_BYTES {
            return Err(ApiError::SchemaRejected(format!(
                "compressed payload exceeds {} bytes",
                MAX_INGEST_BYTES
            )));
        }

        let url = format!("{}/api/ingest", self.base_url);
        let resp = self
            .http
            .post(&url)
            .header(AUTHORIZATION, format!("Bearer {}", session_token))
            .header(CONTENT_TYPE, "application/json")
            .header(CONTENT_ENCODING, "gzip")
            .body(compressed)
            .send()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;

        let resp = Self::check_error_response(resp).await?;
        let body = resp
            .json::<IngestResponseBody>()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;
        if !body.ok {
            return Err(ApiError::SchemaRejected("ok=false".to_string()));
        }
        let status = body
            .results
            .iter()
            .find(|r| r.match_id == match_id)
            .or_else(|| body.results.first())
            .map(|r| r.status.as_str())
            .unwrap_or("accepted");
        if status == "duplicate" {
            Ok(UploadOutcome::Deduplicated)
        } else {
            Ok(UploadOutcome::Accepted)
        }
    }

    async fn check_error_response(resp: reqwest::Response) -> Result<reqwest::Response, ApiError> {
        let status = resp.status();
        if status.is_success() {
            return Ok(resp);
        }
        let retry_after_secs = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());
        let env = resp.json::<ErrorEnvelope>().await.ok();
        let detail = env.and_then(|e| e.error);
        let code = detail
            .as_ref()
            .and_then(|d| d.code.as_deref())
            .unwrap_or("");
        let msg = detail
            .as_ref()
            .and_then(|d| d.message.as_deref())
            .unwrap_or("");

        match (status, code) {
            (StatusCode::UPGRADE_REQUIRED, _) => {
                let min_version = detail
                    .and_then(|d| d.compatibility)
                    .map(|c| c.min_collector_version)
                    .unwrap_or_else(|| "0.1.1".to_string());
                Err(ApiError::UpgradeRequired { min_version })
            }
            (StatusCode::UNAUTHORIZED, _) => Err(ApiError::Unauthorized),
            (StatusCode::FORBIDDEN, "CONTRIBUTOR_SUSPENDED") => Err(ApiError::ContributorSuspended),
            (StatusCode::FORBIDDEN, _) => Err(ApiError::UnsupportedDcRegion),
            (StatusCode::NOT_FOUND, "CHARACTER_NOT_FOUND") => Err(ApiError::CharacterNotFound),
            (StatusCode::CONFLICT, _) => Err(ApiError::CodeNotFoundInProfile),
            (StatusCode::TOO_MANY_REQUESTS, _) => Err(ApiError::RateLimited { retry_after_secs }),
            (StatusCode::SERVICE_UNAVAILABLE, "AUTH_BUSY") => {
                Err(ApiError::AuthBusy { retry_after_secs })
            }
            (StatusCode::SERVICE_UNAVAILABLE, "UPLOADS_PAUSED") => {
                Err(ApiError::UploadsPaused { retry_after_secs })
            }
            (StatusCode::SERVICE_UNAVAILABLE, _) => Err(ApiError::LodestoneUnavailable),
            (StatusCode::BAD_REQUEST, "INVALID_LODESTONE_ID") => Err(ApiError::InvalidLodestoneId),
            (StatusCode::BAD_REQUEST, "CHALLENGE_EXPIRED") => Err(ApiError::ChallengeExpired),
            (
                StatusCode::BAD_REQUEST
                | StatusCode::PAYLOAD_TOO_LARGE
                | StatusCode::UNSUPPORTED_MEDIA_TYPE
                | StatusCode::UNPROCESSABLE_ENTITY,
                _,
            ) => Err(ApiError::SchemaRejected(if !code.is_empty() {
                format!("{}: {}", code, msg)
            } else {
                status.to_string()
            })),
            _ => Err(ApiError::Network(format!(
                "HTTP {} {}",
                status.as_u16(),
                code
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison() {
        assert!(!is_version_below("0.1.0", "0.1.0"));
        assert!(!is_version_below("0.1.1", "0.1.0"));
        assert!(!is_version_below("0.2.0", "0.1.9"));
        assert!(is_version_below("0.1.0", "0.1.1"));
        assert!(is_version_below("0.1.0", "0.2.0"));
        assert!(is_version_below("0.1.0", "1.0.0"));
    }
}
