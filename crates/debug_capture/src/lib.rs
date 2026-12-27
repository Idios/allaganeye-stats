use chrono::Utc;
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

#[derive(Debug, Error)]
pub enum DebugCaptureError {
    #[error("DBG_IO_ERROR: {0}")]
    Io(#[from] std::io::Error),
    #[error("DBG_SERDE_ERROR: {0}")]
    Json(#[from] serde_json::Error),
    #[error("DBG_ZIP_ERROR: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("DBG_SECRET_DETECTED: 機密情報が検出されたためエクスポートを中止しました")]
    SecretDetected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchCaptureMeta {
    pub build_version: String,
    pub match_id: String,
    pub rule_id: String,
    pub ui_theme: String,
    pub resolution: [u32; 2],
    pub capture_mode: String,
    pub final_status: String,
    pub warnings: Vec<String>,
}

/// Developer-only debug capture session (1 match = 1 folder under `debug_captures/`).
/// Compiled ONLY when `--features debug-capture` is enabled (excluded from release builds).
pub struct DebugCaptureSession {
    folder: PathBuf,
    frames_dir: PathBuf,
    seq: u32,
}

impl DebugCaptureSession {
    pub fn start(base_dir: &Path, match_id: &str) -> Result<Self, DebugCaptureError> {
        let short_id = &match_id[..match_id.len().min(8)];
        let ts = Utc::now().format("%Y%m%d_%H%M%S");
        let folder = base_dir
            .join("debug_captures")
            .join(format!("{}_{}", ts, short_id));
        let frames_dir = folder.join("frames");
        fs::create_dir_all(&frames_dir)?;
        Ok(Self {
            folder,
            frames_dir,
            seq: 0,
        })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn write_meta(&self, meta: &MatchCaptureMeta) -> Result<(), DebugCaptureError> {
        let json = serde_json::to_string_pretty(meta)?;
        fs::write(self.folder.join("meta.json"), json)?;
        Ok(())
    }

    pub fn save_frame(&mut self, tag: &str, rgb: &RgbImage) -> Result<PathBuf, DebugCaptureError> {
        self.seq += 1;
        let path = self
            .frames_dir
            .join(format!("f_{:04}_{}.png", self.seq, tag));
        rgb.save(&path)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        Ok(path)
    }

    pub fn append_ocr_trace(&self, entry: &serde_json::Value) -> Result<(), DebugCaptureError> {
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.folder.join("ocr_trace.jsonl"))?;
        writeln!(f, "{}", serde_json::to_string(entry)?)?;
        Ok(())
    }

    pub fn write_validation(&self, report: &serde_json::Value) -> Result<(), DebugCaptureError> {
        fs::write(
            self.folder.join("validation.json"),
            serde_json::to_string_pretty(report)?,
        )?;
        Ok(())
    }

    pub fn append_perf(&self, entry: &serde_json::Value) -> Result<(), DebugCaptureError> {
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.folder.join("perf.jsonl"))?;
        writeln!(f, "{}", serde_json::to_string(entry)?)?;
        Ok(())
    }
}

const FORBIDDEN_MARKERS: &[&str] = &[
    "sessionToken",
    "session_token",
    "oneTimeCode",
    "one_time_code",
    "Bearer ",
    "aes_live_",
    "AE-STATS-",
];

fn contains_secret(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    FORBIDDEN_MARKERS.iter().any(|m| text.contains(m))
}

/// Export a debug capture folder to a ZIP archive using a strict filename whitelist.
/// Structurally excludes `config/`, `settings.json`, `auth.json`, tokens, and one-time codes.
pub fn export_bundle_zip(capture_folder: &Path, zip_out: &Path) -> Result<u32, DebugCaptureError> {
    let file = File::create(zip_out)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    let allowed_root = [
        "meta.json",
        "validation.json",
        "ocr_trace.jsonl",
        "perf.jsonl",
    ];
    let mut count = 0u32;

    for name in allowed_root {
        let p = capture_folder.join(name);
        if p.is_file() {
            let mut buf = Vec::new();
            File::open(&p)?.read_to_end(&mut buf)?;
            if contains_secret(&buf) {
                return Err(DebugCaptureError::SecretDetected);
            }
            zip.start_file(name, opts)?;
            zip.write_all(&buf)?;
            count += 1;
        }
    }

    let frames_dir = capture_folder.join("frames");
    if frames_dir.is_dir() {
        for entry in fs::read_dir(&frames_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file() && path.extension().is_some_and(|e| e == "png") {
                if let Some(fname) = path.file_name().and_then(|n| n.to_str()) {
                    let mut buf = Vec::new();
                    File::open(&path)?.read_to_end(&mut buf)?;
                    zip.start_file(format!("frames/{}", fname), opts)?;
                    zip.write_all(&buf)?;
                    count += 1;
                }
            }
        }
    }

    zip.finish()?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn test_debug_bundle_excludes_config_and_rejects_tokens() {
        let root = std::env::temp_dir().join(format!(
            "ae_dbg_{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let mut sess = DebugCaptureSession::start(&root, "12345678-abcd").unwrap();
        sess.write_meta(&MatchCaptureMeta {
            build_version: "0.1.0-debug".into(),
            match_id: "12345678-abcd".into(),
            rule_id: "secure".into(),
            ui_theme: "dark".into(),
            resolution: [1920, 1080],
            capture_mode: "dxgi_dda".into(),
            final_status: "verified".into(),
            warnings: vec![],
        })
        .unwrap();
        sess.save_frame("trigger", &RgbImage::from_pixel(16, 16, Rgb([10, 20, 30])))
            .unwrap();
        sess.append_ocr_trace(&serde_json::json!({"frame": 1, "conf": 0.96}))
            .unwrap();
        sess.write_validation(&serde_json::json!({"passed": true}))
            .unwrap();
        sess.append_perf(&serde_json::json!({"parse_ms": 38.2}))
            .unwrap();

        // Plant a decoy auth.json inside the capture folder -> must be ignored by whitelist!
        fs::write(
            sess.folder().join("auth.json"),
            r#"{"sessionToken":"aes_live_LEAK"}"#,
        )
        .unwrap();

        let zip_path = root.join("bundle.zip");
        let n = export_bundle_zip(sess.folder(), &zip_path).unwrap();
        assert_eq!(n, 5);

        let mut archive = zip::ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
        for i in 0..archive.len() {
            let mut f = archive.by_index(i).unwrap();
            assert!(!f.name().contains("auth.json"));
            assert!(!f.name().contains("settings.json"));
            let mut content = Vec::new();
            f.read_to_end(&mut content).unwrap();
            assert!(!contains_secret(&content));
        }

        // If a token accidentally gets logged into ocr_trace.jsonl, export MUST hard-fail!
        sess.append_ocr_trace(&serde_json::json!({"hdr": "Bearer aes_live_123"}))
            .unwrap();
        let err = export_bundle_zip(sess.folder(), &zip_path).unwrap_err();
        assert!(matches!(err, DebugCaptureError::SecretDetected));

        let _ = fs::remove_dir_all(&root);
    }
}
