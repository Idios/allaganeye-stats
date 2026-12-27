use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("CFG_IO_ERROR: {0}")]
    Io(#[from] std::io::Error),
    #[error("CFG_PARSE_ERROR: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub capture_mode: String,
    pub upload_enabled: bool,
    pub privacy_mask_enabled: bool,
    #[serde(default)]
    pub save_result_screenshots: bool,
    pub api_base_url: String,
    pub allow_local_mock: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            capture_mode: "dxgi_dda".to_string(),
            upload_enabled: false,
            privacy_mask_enabled: false,
            save_result_screenshots: false,
            api_base_url: "https://flstats-api.allaganeye.cc".to_string(),
            allow_local_mock: false,
        }
    }
}

/// Stored ONLY in co-located `config/auth.json` (never OS credential store).
/// Custom `Debug` redacts `session_token` so it can never leak into logs.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthConfig {
    pub lodestone_id: String,
    pub session_token: String,
    pub verified_at: String,
    pub region_verified: String,
}

impl fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthConfig")
            .field("lodestone_id", &self.lodestone_id)
            .field("session_token", &"[REDACTED]")
            .field("verified_at", &self.verified_at)
            .field("region_verified", &self.region_verified)
            .finish()
    }
}

/// Manages portable co-located `config/settings.json` and `config/auth.json`.
#[derive(Debug, Clone)]
pub struct ConfigStore {
    config_dir: PathBuf,
}

impl ConfigStore {
    pub fn new(app_root: &Path) -> Self {
        Self {
            config_dir: app_root.join("config"),
        }
    }

    pub fn settings_path(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }

    pub fn auth_path(&self) -> PathBuf {
        self.config_dir.join("auth.json")
    }

    pub fn load_settings(&self) -> Result<AppSettings, ConfigError> {
        let p = self.settings_path();
        if !p.exists() {
            return Ok(AppSettings::default());
        }
        let text = fs::read_to_string(p)?;
        let mut settings: AppSettings = serde_json::from_str(&text)?;
        // Migrate legacy web-origin API URL to finalized API subdomain transparently.
        let trimmed = settings.api_base_url.trim_end_matches('/');
        if trimmed == "https://flstats.allaganeye.cc" {
            settings.api_base_url = "https://flstats-api.allaganeye.cc".to_string();
        }
        Ok(settings)
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), ConfigError> {
        fs::create_dir_all(&self.config_dir)?;
        let json = serde_json::to_string_pretty(settings)?;
        fs::write(self.settings_path(), json)?;
        Ok(())
    }

    pub fn load_auth(&self) -> Result<Option<AuthConfig>, ConfigError> {
        let p = self.auth_path();
        if !p.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(p)?;
        Ok(Some(serde_json::from_str(&text)?))
    }

    pub fn save_auth(&self, auth: &AuthConfig) -> Result<(), ConfigError> {
        fs::create_dir_all(&self.config_dir)?;
        let json = serde_json::to_string_pretty(auth)?;
        fs::write(self.auth_path(), json)?;
        Ok(())
    }

    pub fn clear_auth(&self) -> Result<(), ConfigError> {
        let p = self.auth_path();
        if p.exists() {
            fs::remove_file(p)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_auth_debug_redacts_token_and_roundtrips_colocated() {
        let dir = std::env::temp_dir().join(format!("ae_cfg_{}", uuid::Uuid::new_v4()));
        let store = ConfigStore::new(&dir);
        let auth = AuthConfig {
            lodestone_id: "12345678".to_string(),
            session_token: "aes_live_super_secret_token".to_string(),
            verified_at: "2026-12-24T00:00:00Z".to_string(),
            region_verified: "JP".to_string(),
        };
        let dbg = format!("{:?}", auth);
        assert!(!dbg.contains("aes_live_super_secret_token"));
        assert!(dbg.contains("[REDACTED]"));

        store.save_auth(&auth).unwrap();
        assert_eq!(store.load_auth().unwrap(), Some(auth));
        store.clear_auth().unwrap();
        assert_eq!(store.load_auth().unwrap(), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_settings_default_and_legacy_api_url_migration() {
        let dir = std::env::temp_dir().join(format!("ae_cfg_mig_{}", uuid::Uuid::new_v4()));
        let store = ConfigStore::new(&dir);
        assert_eq!(
            store.load_settings().unwrap().api_base_url,
            "https://flstats-api.allaganeye.cc"
        );
        let legacy = AppSettings {
            api_base_url: "https://flstats.allaganeye.cc".to_string(),
            ..AppSettings::default()
        };
        store.save_settings(&legacy).unwrap();
        assert_eq!(
            store.load_settings().unwrap().api_base_url,
            "https://flstats-api.allaganeye.cc"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_settings_save_result_screenshots_backward_compat_and_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ae_cfg_ss_{}", uuid::Uuid::new_v4()));
        let store = ConfigStore::new(&dir);
        fs::create_dir_all(dir.join("config")).unwrap();
        // Old settings.json without saveResultScreenshots must default to false
        fs::write(
            store.settings_path(),
            r#"{
                "captureMode": "dxgi_dda",
                "uploadEnabled": false,
                "privacyMaskEnabled": false,
                "apiBaseUrl": "https://flstats-api.allaganeye.cc",
                "allowLocalMock": false
            }"#,
        )
        .unwrap();
        let loaded = store.load_settings().unwrap();
        assert!(!loaded.save_result_screenshots);

        let updated = AppSettings {
            save_result_screenshots: true,
            ..loaded
        };
        store.save_settings(&updated).unwrap();
        assert!(store.load_settings().unwrap().save_result_screenshots);
        let _ = fs::remove_dir_all(&dir);
    }
}
