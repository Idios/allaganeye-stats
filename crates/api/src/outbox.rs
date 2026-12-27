use crate::client::{is_version_below, ApiClient, ApiError, UploadOutcome};
use allaganeye_storage::{OutboxEntry, OutboxStatus, Storage};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlushReport {
    pub sent: u32,
    pub deduplicated: u32,
    pub held_upgrade: u32,
    pub retried_later: u32,
    pub failed_permanent: u32,
    pub unauthorized: bool,
}

/// Exponential backoff sequence in seconds: 30s -> 120s -> 600s -> 1800s -> 3600s (cap).
pub fn compute_backoff_secs(attempt: u32) -> i64 {
    match attempt {
        0 | 1 => 30,
        2 => 120,
        3 => 600,
        4 => 1800,
        _ => 3600,
    }
}

enum PrecheckAction {
    Proceed,
    HoldUpgrade(String),
    PauseBackoff(String),
    Unauthorized,
}

async fn precheck_compatibility(client: &ApiClient, session_token: &str) -> PrecheckAction {
    match client.check_compatibility(session_token).await {
        Ok(compat) => {
            if !compat.supported_schema_versions.contains(&1)
                || is_version_below(client.client_version(), &compat.min_collector_version)
            {
                return PrecheckAction::HoldUpgrade(format!(
                    "クライアント更新が必要 ({})",
                    compat.min_collector_version
                ));
            }
            if !compat.accepting_uploads {
                return PrecheckAction::PauseBackoff(
                    "統計サイト側で戦績の受付を一時停止中です".to_string(),
                );
            }
            PrecheckAction::Proceed
        }
        Err(ApiError::Unauthorized) => PrecheckAction::Unauthorized,
        Err(e) => PrecheckAction::PauseBackoff(e.to_string()),
    }
}

fn apply_precheck_result(
    st: &Storage,
    due: &[OutboxEntry],
    action: &PrecheckAction,
    report: &mut FlushReport,
) -> bool {
    match action {
        PrecheckAction::Proceed => true,
        PrecheckAction::HoldUpgrade(msg) => {
            for entry in due {
                let _ = st.update_outbox_status(
                    &entry.match_id,
                    OutboxStatus::HeldUpgrade,
                    entry.attempt_count + 1,
                    None,
                    Some(msg),
                );
                report.held_upgrade += 1;
            }
            false
        }
        PrecheckAction::PauseBackoff(msg) => {
            for entry in due {
                let next_attempt = entry.attempt_count + 1;
                let delay = compute_backoff_secs(next_attempt);
                let next_ts = (Utc::now() + Duration::seconds(delay)).to_rfc3339();
                let _ = st.update_outbox_status(
                    &entry.match_id,
                    OutboxStatus::Pending,
                    next_attempt,
                    Some(&next_ts),
                    Some(msg),
                );
                report.retried_later += 1;
            }
            false
        }
        PrecheckAction::Unauthorized => {
            if let Some(first) = due.first() {
                let _ = st.update_outbox_status(
                    &first.match_id,
                    OutboxStatus::Pending,
                    first.attempt_count,
                    None,
                    Some("再認証が必要です"),
                );
            }
            report.unauthorized = true;
            false
        }
    }
}

fn apply_upload_result(
    st: &Storage,
    entry: &OutboxEntry,
    res: Result<UploadOutcome, ApiError>,
    report: &mut FlushReport,
) -> bool {
    let next_attempt = entry.attempt_count + 1;
    match res {
        Ok(UploadOutcome::Accepted) => {
            let _ = st.update_outbox_status(
                &entry.match_id,
                OutboxStatus::Sent,
                next_attempt,
                None,
                None,
            );
            report.sent += 1;
            true
        }
        Ok(UploadOutcome::Deduplicated) => {
            let _ = st.update_outbox_status(
                &entry.match_id,
                OutboxStatus::Deduplicated,
                next_attempt,
                None,
                None,
            );
            report.deduplicated += 1;
            true
        }
        Err(ApiError::UpgradeRequired { min_version }) => {
            let msg = format!("クライアント更新が必要 ({})", min_version);
            let _ = st.update_outbox_status(
                &entry.match_id,
                OutboxStatus::HeldUpgrade,
                next_attempt,
                None,
                Some(&msg),
            );
            report.held_upgrade += 1;
            true
        }
        Err(ApiError::Unauthorized) => {
            let _ = st.update_outbox_status(
                &entry.match_id,
                OutboxStatus::Pending,
                entry.attempt_count,
                None,
                Some("再認証が必要です"),
            );
            report.unauthorized = true;
            false
        }
        Err(ApiError::SchemaRejected(msg)) => {
            let _ = st.update_outbox_status(
                &entry.match_id,
                OutboxStatus::FailedPermanent,
                next_attempt,
                None,
                Some(&msg),
            );
            report.failed_permanent += 1;
            true
        }
        Err(ApiError::RateLimited { retry_after_secs }) => {
            let delay = retry_after_secs
                .map(|s| s as i64)
                .unwrap_or_else(|| compute_backoff_secs(next_attempt));
            let next_ts = (Utc::now() + Duration::seconds(delay)).to_rfc3339();
            let _ = st.update_outbox_status(
                &entry.match_id,
                OutboxStatus::Pending,
                next_attempt,
                Some(&next_ts),
                Some("レート制限により再送待機中"),
            );
            report.retried_later += 1;
            true
        }
        Err(ApiError::UploadsPaused { retry_after_secs }) => {
            let delay = retry_after_secs
                .map(|s| s as i64)
                .unwrap_or_else(|| compute_backoff_secs(next_attempt));
            let next_ts = (Utc::now() + Duration::seconds(delay)).to_rfc3339();
            let _ = st.update_outbox_status(
                &entry.match_id,
                OutboxStatus::Pending,
                next_attempt,
                Some(&next_ts),
                Some("統計サイト側で戦績の受付を一時停止中です"),
            );
            report.retried_later += 1;
            false
        }
        Err(e) => {
            let delay = compute_backoff_secs(next_attempt);
            let next_ts = (Utc::now() + Duration::seconds(delay)).to_rfc3339();
            let _ = st.update_outbox_status(
                &entry.match_id,
                OutboxStatus::Pending,
                next_attempt,
                Some(&next_ts),
                Some(&e.to_string()),
            );
            report.retried_later += 1;
            true
        }
    }
}

/// Flush all due Outbox entries sequentially without holding the SQLite mutex across `.await` points.
/// Performs `GET /api/version` pre-check before uploading, and never drops data on HTTP 426
/// (`held_upgrade`) or transient failures (`pending` + backoff).
pub async fn flush_outbox_mutex(
    storage: &Arc<Mutex<Storage>>,
    client: &ApiClient,
    session_token: &str,
) -> FlushReport {
    let mut report = FlushReport::default();
    let now_iso = Utc::now().to_rfc3339();
    let due = {
        let Ok(st) = storage.lock() else {
            return report;
        };
        match st.list_due_outbox(&now_iso) {
            Ok(items) => items,
            Err(_) => return report,
        }
    };
    if due.is_empty() {
        return report;
    }

    let precheck = precheck_compatibility(client, session_token).await;
    {
        let Ok(st) = storage.lock() else {
            return report;
        };
        if !apply_precheck_result(&st, &due, &precheck, &mut report) {
            return report;
        }
    }

    for entry in &due {
        let res = client
            .upload_match_json(session_token, &entry.match_id, &entry.payload_json)
            .await;

        let Ok(st) = storage.lock() else {
            break;
        };
        if !apply_upload_result(&st, entry, res, &mut report) {
            break;
        }
    }

    report
}

/// Convenience helper for single-threaded tests owning `&Storage`.
pub async fn flush_outbox_once(
    storage: &Storage,
    client: &ApiClient,
    session_token: &str,
) -> FlushReport {
    let mut report = FlushReport::default();
    let Ok(due) = storage.list_due_outbox(&Utc::now().to_rfc3339()) else {
        return report;
    };
    if due.is_empty() {
        return report;
    }

    let precheck = precheck_compatibility(client, session_token).await;
    if !apply_precheck_result(storage, &due, &precheck, &mut report) {
        return report;
    }

    for entry in &due {
        let res = client
            .upload_match_json(session_token, &entry.match_id, &entry.payload_json)
            .await;
        if !apply_upload_result(storage, entry, res, &mut report) {
            break;
        }
    }
    report
}
