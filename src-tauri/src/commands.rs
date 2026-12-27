use crate::{AppState, AuthStatusDto, BuildInfo, MonitorStatusDto, APP_VERSION};
use allaganeye_api::client::EtagFetchResult;
use allaganeye_api::{
    flush_outbox_mutex, AuthChallengeResponse, FlushReport, PublicPatchesResponse,
    PublicSummaryResponse, SnapshotResponse,
};
use allaganeye_capture::MonitorState;
use allaganeye_storage::{
    AppSettings, AuthConfig, MatchDetail, MatchFilter, MatchListItem, OutboxStatus, PersonalSummary,
};
use chrono::Utc;
use std::collections::HashMap;
use tauri::State;

#[tauri::command]
pub fn get_build_info() -> BuildInfo {
    let is_debug = cfg!(feature = "debug-capture");
    BuildInfo {
        version: APP_VERSION.to_string(),
        is_debug_capture_build: is_debug,
        window_title: if is_debug {
            "[DEBUG] AllaganEye Stats".to_string()
        } else {
            "AllaganEye Stats".to_string()
        },
    }
}

#[tauri::command]
pub fn get_monitor_status(state: State<'_, AppState>) -> Result<MonitorStatusDto, String> {
    let settings = state
        .config_store
        .load_settings()
        .map_err(|e| e.to_string())?;
    let st = state.storage.lock().map_err(|e| e.to_string())?;
    let pending = st
        .count_outbox_by_status(OutboxStatus::Pending)
        .unwrap_or(0);
    let held = st
        .count_outbox_by_status(OutboxStatus::HeldUpgrade)
        .unwrap_or(0);
    let running = state
        .monitor_worker
        .lock()
        .map_err(|e| e.to_string())?
        .is_some();
    let last_error = state
        .monitor_last_error
        .lock()
        .map_err(|e| e.to_string())?
        .clone();
    let advisory = state
        .monitor_advisory
        .lock()
        .map_err(|e| e.to_string())?
        .clone();
    Ok(MonitorStatusDto {
        running,
        state: *state.monitor_state.lock().map_err(|e| e.to_string())?,
        capture_mode: settings.capture_mode,
        pending_outbox_count: pending,
        held_upgrade_count: held,
        last_error,
        advisory,
    })
}

#[tauri::command]
pub fn start_monitoring(
    app_handle: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<MonitorStatusDto, String> {
    state.start_monitoring_inner(app_handle)?;
    get_monitor_status(state)
}

#[tauri::command]
pub fn stop_monitoring(state: State<'_, AppState>) -> Result<MonitorStatusDto, String> {
    let mut guard = state.monitor_worker.lock().map_err(|e| e.to_string())?;
    if let Some(worker) = guard.take() {
        worker.stop();
    }
    drop(guard);
    *state.monitor_state.lock().map_err(|e| e.to_string())? = MonitorState::Idle;
    *state.monitor_advisory.lock().map_err(|e| e.to_string())? = None;
    get_monitor_status(state)
}

#[tauri::command]
pub fn list_matches(
    state: State<'_, AppState>,
    filter: Option<MatchFilter>,
) -> Result<Vec<MatchListItem>, String> {
    let st = state.storage.lock().map_err(|e| e.to_string())?;
    st.list_matches(&filter.unwrap_or_default())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_match_detail(
    state: State<'_, AppState>,
    match_id: String,
) -> Result<Option<MatchDetail>, String> {
    let st = state.storage.lock().map_err(|e| e.to_string())?;
    st.get_match_detail(&match_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_personal_summary(
    state: State<'_, AppState>,
    patch_version: Option<String>,
    rule_id: Option<String>,
    job_id: Option<String>,
) -> Result<PersonalSummary, String> {
    let st = state.storage.lock().map_err(|e| e.to_string())?;
    st.get_personal_summary(
        patch_version.as_deref(),
        rule_id.as_deref(),
        job_id.as_deref(),
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_match_tags_memo(
    state: State<'_, AppState>,
    match_id: String,
    memo: String,
    tags: Vec<String>,
) -> Result<(), String> {
    let mut st = state.storage.lock().map_err(|e| e.to_string())?;
    st.update_match_tags_memo(&match_id, &memo, &tags)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_match_screenshots(
    state: State<'_, AppState>,
    match_id: String,
) -> Result<Vec<String>, String> {
    Ok(crate::screenshots::list_match_screenshots_in_dir(
        &state.app_root.join("screenshots"),
        &match_id,
    ))
}

#[tauri::command]
pub fn list_screenshot_map(
    state: State<'_, AppState>,
) -> Result<HashMap<String, Vec<String>>, String> {
    Ok(crate::screenshots::list_screenshot_map_in_dir(
        &state.app_root.join("screenshots"),
    ))
}

#[tauri::command]
pub fn open_match_screenshot(
    state: State<'_, AppState>,
    match_id: String,
    file_name: Option<String>,
) -> Result<(), String> {
    crate::screenshots::open_match_screenshot_file(&state.app_root, &match_id, file_name.as_deref())
}

#[tauri::command]
pub fn open_screenshots_folder(
    state: State<'_, AppState>,
    match_id: Option<String>,
) -> Result<(), String> {
    crate::screenshots::open_screenshots_in_explorer(&state.app_root, match_id.as_deref())
}

async fn load_or_fetch_snapshot(
    state: &State<'_, AppState>,
    patch: Option<&str>,
) -> Result<SnapshotResponse, String> {
    let normalized_patch = patch.map(str::trim).filter(|s| !s.is_empty());
    let cache_key = match normalized_patch {
        Some(p) => format!("snapshot:{}", p),
        None => "snapshot".to_string(),
    };
    let cached = {
        let st = state.storage.lock().map_err(|e| e.to_string())?;
        st.get_public_cache(&cache_key).map_err(|e| e.to_string())?
    };
    let client = state.build_api_client()?;
    let cached_etag = cached.as_ref().and_then(|c| c.etag.as_deref());
    match client
        .fetch_public_snapshot(normalized_patch, cached_etag)
        .await
    {
        Ok(EtagFetchResult::Updated { data, etag }) => {
            if let Ok(json) = serde_json::to_string(&data) {
                if let Ok(st) = state.storage.lock() {
                    let _ = st.upsert_public_cache(&cache_key, etag.as_deref(), &json);
                }
            }
            Ok(data)
        }
        Ok(EtagFetchResult::NotModified) => {
            if let Some(c) = cached {
                serde_json::from_str(&c.payload_json).map_err(|e| e.to_string())
            } else {
                Err("API_NETWORK_ERROR: キャッシュが空です".to_string())
            }
        }
        Err(e) => {
            if let Some(c) = cached {
                serde_json::from_str(&c.payload_json).map_err(|_| e.to_string())
            } else {
                Err(e.to_string())
            }
        }
    }
}

#[tauri::command]
pub async fn fetch_public_patches(
    state: State<'_, AppState>,
) -> Result<PublicPatchesResponse, String> {
    let snap = load_or_fetch_snapshot(&state, None).await?;
    Ok(snap.to_public_patches())
}

#[tauri::command]
pub async fn fetch_public_summary(
    state: State<'_, AppState>,
    patch: String,
    rule_id: String,
) -> Result<PublicSummaryResponse, String> {
    let patch_opt = if patch.trim().is_empty() {
        None
    } else {
        Some(patch.as_str())
    };
    let snap = load_or_fetch_snapshot(&state, patch_opt).await?;
    Ok(snap.to_public_summary(&patch, &rule_id))
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    state
        .config_store
        .load_settings()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    state
        .config_store
        .save_settings(&settings)
        .map_err(|e| e.to_string())?;
    Ok(settings)
}

#[tauri::command]
pub fn get_auth_status(state: State<'_, AppState>) -> Result<AuthStatusDto, String> {
    let auth = state.config_store.load_auth().map_err(|e| e.to_string())?;
    Ok(match auth {
        Some(a) => AuthStatusDto {
            authenticated: true,
            lodestone_id: Some(a.lodestone_id),
            region_verified: Some(a.region_verified),
            verified_at: Some(a.verified_at),
        },
        None => AuthStatusDto {
            authenticated: false,
            lodestone_id: None,
            region_verified: None,
            verified_at: None,
        },
    })
}

#[tauri::command]
pub async fn auth_request_challenge(
    state: State<'_, AppState>,
    lodestone_id: String,
) -> Result<AuthChallengeResponse, String> {
    let client = state.build_api_client()?;
    client
        .request_auth_challenge(&lodestone_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn auth_verify_challenge(
    state: State<'_, AppState>,
    challenge_id: String,
    lodestone_id: String,
) -> Result<AuthStatusDto, String> {
    let client = state.build_api_client()?;
    let verified = client
        .verify_auth_challenge(&challenge_id)
        .await
        .map_err(|e| e.to_string())?;
    let auth = AuthConfig {
        lodestone_id: lodestone_id.trim().to_string(),
        session_token: verified.session_token,
        verified_at: Utc::now().to_rfc3339(),
        region_verified: verified.region.clone(),
    };
    state
        .config_store
        .save_auth(&auth)
        .map_err(|e| e.to_string())?;
    Ok(AuthStatusDto {
        authenticated: true,
        lodestone_id: Some(auth.lodestone_id),
        region_verified: Some(auth.region_verified),
        verified_at: Some(auth.verified_at),
    })
}

#[tauri::command]
pub async fn auth_revoke(state: State<'_, AppState>) -> Result<AuthStatusDto, String> {
    if let Ok(Some(auth)) = state.config_store.load_auth() {
        if let Ok(client) = state.build_api_client() {
            let _ = client.revoke_auth(&auth.session_token).await;
        }
    }
    state.config_store.clear_auth().map_err(|e| e.to_string())?;
    if let Ok(mut settings) = state.config_store.load_settings() {
        settings.upload_enabled = false;
        let _ = state.config_store.save_settings(&settings);
    }
    Ok(AuthStatusDto {
        authenticated: false,
        lodestone_id: None,
        region_verified: None,
        verified_at: None,
    })
}

#[tauri::command]
pub async fn flush_outbox(state: State<'_, AppState>) -> Result<FlushReport, String> {
    let settings = state
        .config_store
        .load_settings()
        .map_err(|e| e.to_string())?;
    if !settings.upload_enabled {
        return Ok(FlushReport::default());
    }
    let Some(auth) = state.config_store.load_auth().map_err(|e| e.to_string())? else {
        return Ok(FlushReport {
            unauthorized: true,
            ..Default::default()
        });
    };
    let client = state.build_api_client()?;
    Ok(flush_outbox_mutex(&state.storage, &client, &auth.session_token).await)
}

#[cfg(feature = "debug-capture")]
#[tauri::command]
pub fn list_debug_captures(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let dir = state.app_root.join("debug_captures");
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.path().is_dir() {
            if let Some(name) = entry.file_name().to_str() {
                names.push(name.to_string());
            }
        }
    }
    names.sort();
    names.reverse();
    Ok(names)
}

#[cfg(feature = "debug-capture")]
#[tauri::command]
pub fn export_debug_bundle(
    state: State<'_, AppState>,
    folder_name: String,
) -> Result<String, String> {
    let folder = state.app_root.join("debug_captures").join(&folder_name);
    let out_zip = state
        .app_root
        .join("debug_captures")
        .join(format!("{}.zip", folder_name));
    allaganeye_debug_capture::export_bundle_zip(&folder, &out_zip).map_err(|e| e.to_string())?;
    Ok(out_zip.to_string_lossy().to_string())
}
