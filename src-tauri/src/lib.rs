pub mod commands;
pub mod monitor;
pub mod screenshots;

use allaganeye_api::ApiClient;
use allaganeye_capture::{CaptureAdvisory, CaptureMode, MonitorState};
use allaganeye_storage::{ConfigStore, Storage};
use monitor::MonitorWorker;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::Manager;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildInfo {
    pub version: String,
    pub is_debug_capture_build: bool,
    pub window_title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorStatusDto {
    pub running: bool,
    pub state: MonitorState,
    pub capture_mode: String,
    pub pending_outbox_count: u32,
    pub held_upgrade_count: u32,
    pub last_error: Option<String>,
    pub advisory: Option<CaptureAdvisory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatusDto {
    pub authenticated: bool,
    pub lodestone_id: Option<String>,
    pub region_verified: Option<String>,
    pub verified_at: Option<String>,
}

pub struct AppState {
    pub app_root: PathBuf,
    pub config_store: ConfigStore,
    pub storage: Arc<Mutex<Storage>>,
    pub monitor_worker: Mutex<Option<MonitorWorker>>,
    pub monitor_state: Arc<Mutex<MonitorState>>,
    pub monitor_last_error: Arc<Mutex<Option<String>>>,
    pub monitor_advisory: Arc<Mutex<Option<CaptureAdvisory>>>,
}

impl AppState {
    pub fn initialize(app_root: PathBuf) -> Result<Self, String> {
        let config_store = ConfigStore::new(&app_root);
        let db_path = app_root.join("data").join("allaganeye_stats.sqlite3");
        let storage = Storage::open(&db_path).map_err(|e| e.to_string())?;
        Ok(Self {
            app_root,
            config_store,
            storage: Arc::new(Mutex::new(storage)),
            monitor_worker: Mutex::new(None),
            monitor_state: Arc::new(Mutex::new(MonitorState::Idle)),
            monitor_last_error: Arc::new(Mutex::new(None)),
            monitor_advisory: Arc::new(Mutex::new(None)),
        })
    }

    pub fn build_api_client(&self) -> Result<ApiClient, String> {
        let settings = self
            .config_store
            .load_settings()
            .map_err(|e| e.to_string())?;
        ApiClient::new(
            &settings.api_base_url,
            APP_VERSION,
            settings.allow_local_mock,
        )
        .map_err(|e| e.to_string())
    }

    pub fn start_monitoring_inner(&self, app_handle: tauri::AppHandle) -> Result<(), String> {
        let settings = self
            .config_store
            .load_settings()
            .map_err(|e| e.to_string())?;
        let mode = if settings.capture_mode == "wgc" {
            CaptureMode::Wgc
        } else {
            CaptureMode::DxgiDda
        };
        let mut guard = self.monitor_worker.lock().map_err(|e| e.to_string())?;
        if guard.is_none() {
            *self.monitor_last_error.lock().map_err(|e| e.to_string())? = None;
            *self.monitor_advisory.lock().map_err(|e| e.to_string())? = None;
            *guard = Some(MonitorWorker::spawn(
                self.app_root.clone(),
                mode,
                Arc::clone(&self.storage),
                self.config_store.clone(),
                app_handle,
                Arc::clone(&self.monitor_state),
                Arc::clone(&self.monitor_last_error),
                Arc::clone(&self.monitor_advisory),
            ));
        }
        Ok(())
    }
}

fn resolve_portable_app_root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn run() {
    let app_root = resolve_portable_app_root();
    let app_state = AppState::initialize(app_root).expect("failed to initialize app state");

    let builder = tauri::Builder::default().manage(app_state).setup(|app| {
        let state = app.state::<AppState>();
        let _ = state.start_monitoring_inner(app.handle().clone());
        Ok(())
    });

    #[cfg(feature = "debug-capture")]
    let builder = builder.invoke_handler(tauri::generate_handler![
        commands::get_build_info,
        commands::get_monitor_status,
        commands::start_monitoring,
        commands::stop_monitoring,
        commands::list_matches,
        commands::get_match_detail,
        commands::get_personal_summary,
        commands::update_match_tags_memo,
        commands::get_match_screenshots,
        commands::list_screenshot_map,
        commands::open_match_screenshot,
        commands::open_screenshots_folder,
        commands::fetch_public_patches,
        commands::fetch_public_summary,
        commands::get_settings,
        commands::update_settings,
        commands::get_auth_status,
        commands::auth_request_challenge,
        commands::auth_verify_challenge,
        commands::auth_revoke,
        commands::flush_outbox,
        commands::list_debug_captures,
        commands::export_debug_bundle,
    ]);

    #[cfg(not(feature = "debug-capture"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        commands::get_build_info,
        commands::get_monitor_status,
        commands::start_monitoring,
        commands::stop_monitoring,
        commands::list_matches,
        commands::get_match_detail,
        commands::get_personal_summary,
        commands::update_match_tags_memo,
        commands::get_match_screenshots,
        commands::list_screenshot_map,
        commands::open_match_screenshot,
        commands::open_screenshots_folder,
        commands::fetch_public_patches,
        commands::fetch_public_summary,
        commands::get_settings,
        commands::update_settings,
        commands::get_auth_status,
        commands::auth_request_challenge,
        commands::auth_verify_challenge,
        commands::auth_revoke,
        commands::flush_outbox,
    ]);

    builder
        .run(tauri::generate_context!())
        .expect("error while running allaganeye-stats");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_release_build_excludes_debug_capture_feature() {
        let info = commands::get_build_info();
        if cfg!(feature = "debug-capture") {
            assert!(info.is_debug_capture_build);
            assert!(info.window_title.contains("[DEBUG]"));
        } else {
            assert!(!info.is_debug_capture_build);
            assert_eq!(info.window_title, "AllaganEye Stats");
        }
    }
}
