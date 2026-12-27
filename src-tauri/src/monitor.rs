use crate::screenshots::ResultScreenshotBuffer;
use crate::APP_VERSION;
use allaganeye_api::{flush_outbox_mutex, ApiClient};
use allaganeye_capture::{
    is_black_frame, CaptureAdvisory, CaptureError, CaptureMode, CollectionEvent,
    CollectionStateMachine, FullscreenAdvisoryTracker, MonitorState, ScreenCaptureProvider,
};
use allaganeye_core::{
    parse_result_frame, CollectionMode, DigitRecognizer, FinalizedMatch, OcrWord, TextOcrProvider,
    ValidationStatus,
};
use allaganeye_storage::{ConfigStore, Storage};
use chrono::Utc;
use image::GrayImage;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

#[cfg(windows)]
use allaganeye_capture::windows_impl::{
    probe_ff14_display_mode, DxgiDdaCapture, WgcFallbackCapture, WinRtOcrProvider,
};

#[cfg(feature = "debug-capture")]
use allaganeye_core::detect_result_window;
#[cfg(feature = "debug-capture")]
use allaganeye_debug_capture::{DebugCaptureSession, MatchCaptureMeta};

#[cfg(feature = "debug-capture")]
use uuid::Uuid;

#[cfg(feature = "debug-capture")]
fn append_monitor_diag(app_root: &std::path::Path, msg: &str) {
    use std::io::Write;
    let dir = app_root.join("debug_captures");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("monitor_diag.log"))
    {
        let _ = writeln!(f, "{} {}", Utc::now().to_rfc3339(), msg);
    }
}

/// No-op OCR fallback used only if Windows Japanese OCR language pack is unavailable.
/// Pure-Rust scorecards, layout, GC, scrollbar, and table digit recognition still work.
struct NoopOcrProvider;

impl TextOcrProvider for NoopOcrProvider {
    fn recognize_words(&self, _gray: &GrayImage) -> Result<Vec<OcrWord>, String> {
        Ok(Vec::new())
    }
}

pub struct MonitorWorker {
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MonitorWorker {
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        app_root: PathBuf,
        capture_mode: CaptureMode,
        storage: Arc<Mutex<Storage>>,
        config_store: ConfigStore,
        app_handle: AppHandle,
        monitor_state: Arc<Mutex<MonitorState>>,
        last_error: Arc<Mutex<Option<String>>>,
        advisory: Arc<Mutex<Option<CaptureAdvisory>>>,
    ) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);

        let handle = thread::spawn(move || {
            run_monitor_loop(
                app_root,
                capture_mode,
                storage,
                config_store,
                app_handle,
                monitor_state,
                last_error,
                advisory,
                stop_clone,
            );
        });

        Self {
            stop_flag,
            handle: Some(handle),
        }
    }

    pub fn stop(mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(windows)]
fn create_provider(mode: CaptureMode) -> Result<Box<dyn ScreenCaptureProvider>, CaptureError> {
    match mode {
        CaptureMode::DxgiDda => Ok(Box::new(DxgiDdaCapture::new()?)),
        CaptureMode::Wgc => Ok(Box::new(WgcFallbackCapture::new()?)),
    }
}

#[cfg(not(windows))]
fn create_provider(_mode: CaptureMode) -> Result<Box<dyn ScreenCaptureProvider>, CaptureError> {
    Err(CaptureError::Unsupported(
        "Windows 以外の環境では画面キャプチャ未対応です".to_string(),
    ))
}

fn resolve_cached_patch_version(storage: &Arc<Mutex<Storage>>) -> Option<String> {
    let guard = storage.lock().ok()?;
    if let Ok(Some(snap)) = guard.get_public_cache("snapshot") {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&snap.payload_json) {
            if let Some(p) = parsed
                .get("filters")
                .and_then(|f| f.get("currentPatch"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                return Some(p.to_string());
            }
        }
    }
    let cached = guard.get_public_cache("patches").ok()??;
    let parsed: serde_json::Value = serde_json::from_str(&cached.payload_json).ok()?;
    parsed
        .get("currentPatch")
        .and_then(|v| v.as_str())
        .map(ToString::to_string)
}

fn persist_and_notify_match(
    finalized: &FinalizedMatch,
    storage: &Arc<Mutex<Storage>>,
    config_store: &ConfigStore,
    app_handle: &AppHandle,
    last_error: &Arc<Mutex<Option<String>>>,
) {
    let settings = config_store.load_settings().unwrap_or_default();
    let auth_opt = config_store.load_auth().ok().flatten();
    let enqueue_upload = settings.upload_enabled && auth_opt.is_some();

    let save_res = match storage.lock() {
        Ok(mut guard) => guard
            .save_match(finalized, enqueue_upload, APP_VERSION)
            .map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };

    if let Err(err) = save_res {
        if let Ok(mut e) = last_error.lock() {
            *e = Some(format!("戦績の保存に失敗しました: {err}"));
        }
        return;
    }
    if let Ok(mut e) = last_error.lock() {
        *e = None;
    }

    let _ = app_handle.emit("match-recorded", finalized.match_id.to_string());

    // Automatically flush the Outbox in background when a Verified Full match was enqueued
    if enqueue_upload
        && finalized.collection_mode == CollectionMode::Full
        && finalized.validation_status == ValidationStatus::Verified
    {
        if let Some(auth) = auth_opt {
            if let Ok(client) = ApiClient::new(
                &settings.api_base_url,
                APP_VERSION,
                settings.allow_local_mock,
            ) {
                let storage_clone = Arc::clone(storage);
                let handle_clone = app_handle.clone();
                let token = auth.session_token;
                tauri::async_runtime::spawn(async move {
                    let report = flush_outbox_mutex(&storage_clone, &client, &token).await;
                    let _ = handle_clone.emit("outbox-flushed", report);
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_monitor_loop(
    app_root: PathBuf,
    capture_mode: CaptureMode,
    storage: Arc<Mutex<Storage>>,
    config_store: ConfigStore,
    app_handle: AppHandle,
    monitor_state: Arc<Mutex<MonitorState>>,
    last_error: Arc<Mutex<Option<String>>>,
    advisory: Arc<Mutex<Option<CaptureAdvisory>>>,
    stop_flag: Arc<AtomicBool>,
) {
    let mut provider: Option<Box<dyn ScreenCaptureProvider>> = None;
    let mut first_capture_error_at: Option<Instant> = None;
    let mut transient_backoff_ms: u64 = 1000;

    #[cfg(windows)]
    let ocr_provider: Box<dyn TextOcrProvider> = match WinRtOcrProvider::new_japanese() {
        Ok(engine) => Box::new(engine),
        Err(_) => Box::new(NoopOcrProvider),
    };
    #[cfg(not(windows))]
    let ocr_provider: Box<dyn TextOcrProvider> = Box::new(NoopOcrProvider);

    let digits = DigitRecognizer::builtin();
    let mut state_machine = CollectionStateMachine::new(resolve_cached_patch_version(&storage));
    let mut screenshot_buf = ResultScreenshotBuffer::default();
    let mut save_screenshots_enabled = config_store
        .load_settings()
        .map(|s| s.save_result_screenshots)
        .unwrap_or(false);
    let mut black_frame_streak: u32 = 0;
    let mut fullscreen_tracker = FullscreenAdvisoryTracker::default();

    #[cfg(feature = "debug-capture")]
    let mut dbg_session: Option<DebugCaptureSession> = None;
    #[cfg(feature = "debug-capture")]
    let mut last_saved_frame = Instant::now() - Duration::from_secs(10);
    #[cfg(feature = "debug-capture")]
    let mut modal_captured = false;
    #[cfg(feature = "debug-capture")]
    let mut modal_frames_saved: u32 = 0;
    #[cfg(feature = "debug-capture")]
    let mut unkjob_frames_saved: u32 = 0;
    #[cfg(feature = "debug-capture")]
    let mut cardmiss_frames_saved: u32 = 0;
    #[cfg(feature = "debug-capture")]
    let mut rejected_frames_saved: u32 = 0;
    #[cfg(feature = "debug-capture")]
    let mut lost_win_logged: u32 = 0;
    #[cfg(feature = "debug-capture")]
    let mut last_theme_str = "unknown".to_string();
    #[cfg(feature = "debug-capture")]
    let mut last_res = [0u32, 0u32];
    #[cfg(feature = "debug-capture")]
    let mut logged_first_frame = false;
    #[cfg(feature = "debug-capture")]
    let mut last_reject_log = Instant::now() - Duration::from_secs(10);

    #[cfg(feature = "debug-capture")]
    append_monitor_diag(
        &app_root,
        &format!("monitor_started mode={:?}", capture_mode),
    );

    while !stop_flag.load(Ordering::SeqCst) {
        // Check FF14 Exclusive Fullscreen status on every tick (even during DXGI AccessLost or WGC waits).
        #[cfg(windows)]
        let fs_advisory = fullscreen_tracker.observe(probe_ff14_display_mode());
        #[cfg(not(windows))]
        let fs_advisory = fullscreen_tracker.current_advisory();

        if let Some(ref fs_adv) = fs_advisory {
            if let Ok(mut a) = advisory.lock() {
                *a = Some(fs_adv.clone());
            }
        } else if let Ok(mut a) = advisory.lock() {
            if a.as_ref()
                .is_some_and(|cur| cur.code == "EXCLUSIVE_FULLSCREEN")
            {
                *a = None;
            }
        }

        if provider.is_none() {
            match create_provider(capture_mode) {
                Ok(p) => {
                    provider = Some(p);
                    first_capture_error_at = None;
                    transient_backoff_ms = 1000;
                    if let Ok(mut a) = advisory.lock() {
                        if a.as_ref().is_some_and(|cur| {
                            cur.code == "DXGI_INIT_FAILED" || cur.code == "DXGI_CAPTURE_ERROR"
                        }) {
                            *a = None;
                        }
                    }
                }
                Err(err) => {
                    #[cfg(feature = "debug-capture")]
                    append_monitor_diag(&app_root, &format!("init_error={err}"));
                    if err.is_transient() {
                        first_capture_error_at = None;
                    } else {
                        let started = *first_capture_error_at.get_or_insert_with(Instant::now);
                        if started.elapsed() >= Duration::from_secs(10)
                            && capture_mode == CaptureMode::DxgiDda
                            && fs_advisory.is_none()
                        {
                            if let Ok(mut a) = advisory.lock() {
                                *a = Some(CaptureAdvisory {
                                    code: "DXGI_INIT_FAILED".to_string(),
                                    message: "DXGI でゲーム画面を読み取れませんでした（マルチGPU構成や他ソフトとの競合の可能性があります）。「Windows.Graphics.Capture (WGC)」へ切り替えてお試しください。".to_string(),
                                    suggest_switch_to_wgc: true,
                                });
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(transient_backoff_ms));
                    transient_backoff_ms = (transient_backoff_ms * 2).min(5000);
                    continue;
                }
            }
        }

        let tick_start = Instant::now();
        let t_cap = Instant::now();
        let cap_res = provider.as_mut().unwrap().capture_frame();
        let frame = match cap_res {
            Ok(Some(f)) => {
                first_capture_error_at = None;
                transient_backoff_ms = 1000;
                if fs_advisory.is_none() {
                    if let Ok(mut a) = advisory.lock() {
                        if a.as_ref().is_some_and(|cur| {
                            cur.code == "DXGI_INIT_FAILED" || cur.code == "DXGI_CAPTURE_ERROR"
                        }) {
                            *a = None;
                        }
                    }
                }
                f
            }
            Ok(None) => {
                first_capture_error_at = None;
                transient_backoff_ms = 1000;
                if fs_advisory.is_none() {
                    if let Ok(mut a) = advisory.lock() {
                        if a.as_ref().is_some_and(|cur| {
                            cur.code == "DXGI_INIT_FAILED" || cur.code == "DXGI_CAPTURE_ERROR"
                        }) {
                            *a = None;
                        }
                    }
                }
                let remaining = state_machine
                    .state()
                    .polling_interval()
                    .saturating_sub(tick_start.elapsed());
                if !remaining.is_zero() {
                    thread::sleep(remaining);
                }
                continue;
            }
            Err(CaptureError::WindowNotFound) => {
                first_capture_error_at = None;
                transient_backoff_ms = 1000;
                // Waiting cleanly for FF14 client window (expected in WGC mode before FF14 starts)
                let events = state_machine.on_gameplay_tick(false, Utc::now());
                for ev in events {
                    if let CollectionEvent::LiteRecorded(m) | CollectionEvent::FullFinalized(m) = ev
                    {
                        persist_and_notify_match(
                            &m,
                            &storage,
                            &config_store,
                            &app_handle,
                            &last_error,
                        );
                        let _ =
                            screenshot_buf.save_and_clear(&app_root, &m, save_screenshots_enabled);
                        #[cfg(feature = "debug-capture")]
                        finalize_debug_session(
                            dbg_session.take(),
                            &m,
                            capture_mode,
                            &last_theme_str,
                            last_res,
                            modal_captured,
                        );
                    }
                }
                if let Ok(mut ms) = monitor_state.lock() {
                    *ms = state_machine.state();
                }
                thread::sleep(Duration::from_millis(1500));
                continue;
            }
            Err(err) if err.is_transient() => {
                // Tier 1: Lock screen / UAC / sleep / display mode change / GPU reset.
                // Stay silent in UI and retry quietly with bounded exponential backoff.
                #[cfg(feature = "debug-capture")]
                append_monitor_diag(&app_root, &format!("transient_capture={err}"));
                first_capture_error_at = None;
                if provider.as_mut().unwrap().reset().is_err() {
                    provider = None;
                }
                thread::sleep(Duration::from_millis(transient_backoff_ms));
                transient_backoff_ms = (transient_backoff_ms * 2).min(5000);
                continue;
            }
            Err(err) => {
                // Tier 2 candidate: escalate only after 10s of continuous non-transient errors.
                #[cfg(feature = "debug-capture")]
                append_monitor_diag(&app_root, &format!("capture_error={err}"));
                let _ = err;
                let started = *first_capture_error_at.get_or_insert_with(Instant::now);
                if started.elapsed() >= Duration::from_secs(10)
                    && capture_mode == CaptureMode::DxgiDda
                    && fs_advisory.is_none()
                {
                    if let Ok(mut a) = advisory.lock() {
                        *a = Some(CaptureAdvisory {
                            code: "DXGI_CAPTURE_ERROR".to_string(),
                            message: "DXGI でゲーム画面の読み取りエラーが発生しました。「Windows.Graphics.Capture (WGC)」へ切り替えてお試しください。".to_string(),
                            suggest_switch_to_wgc: true,
                        });
                    }
                }
                thread::sleep(Duration::from_millis(transient_backoff_ms));
                transient_backoff_ms = (transient_backoff_ms * 2).min(5000);
                continue;
            }
        };
        let cap_ms = t_cap.elapsed().as_secs_f64() * 1000.0;

        #[cfg(feature = "debug-capture")]
        if !logged_first_frame {
            logged_first_frame = true;
            append_monitor_diag(
                &app_root,
                &format!(
                    "first_frame dim={}x{} cap_ms={:.1} black={}",
                    frame.image.width(),
                    frame.image.height(),
                    cap_ms,
                    is_black_frame(&frame.image)
                ),
            );
        }

        // Detect persistent pure-black frames (5 consecutive ticks ~= 7.5s, avoiding brief zone-loading screens)
        if is_black_frame(&frame.image) {
            black_frame_streak += 1;
            if capture_mode == CaptureMode::DxgiDda
                && black_frame_streak >= 5
                && fs_advisory.is_none()
            {
                if let Ok(mut a) = advisory.lock() {
                    *a = Some(CaptureAdvisory {
                        code: "DXGI_BLACK_SCREEN".to_string(),
                        message: "DXGI でゲーム画面を読み取れていません（お使いの画面表示自体は正常ですが、ツール側で映像を取得できていない状態です）。FF14 を仮想フルスクリーン／ウィンドウモードにしたうえで、「Windows.Graphics.Capture (WGC)」へ切り替えてお試しください。".to_string(),
                        suggest_switch_to_wgc: true,
                    });
                }
            }
        } else {
            black_frame_streak = 0;
            if fs_advisory.is_none() {
                if let Ok(mut a) = advisory.lock() {
                    if a.is_some() {
                        *a = None;
                    }
                }
            }
        }

        let t_det = Instant::now();
        let t_parse = Instant::now();
        let parsed_opt = parse_result_frame(&frame.image, ocr_provider.as_ref(), &digits);
        let parse_ms = t_parse.elapsed().as_secs_f64() * 1000.0;
        let det_ms = t_det.elapsed().as_secs_f64() * 1000.0;

        if let Some((obs, meta)) = parsed_opt {
            #[cfg(feature = "debug-capture")]
            let win = meta.window_rect;
            #[cfg(feature = "debug-capture")]
            if dbg_session.is_none() {
                let session_id = Uuid::new_v4().to_string();
                dbg_session = DebugCaptureSession::start(&app_root, &session_id).ok();
                modal_captured = false;
                modal_frames_saved = 0;
                unkjob_frames_saved = 0;
                cardmiss_frames_saved = 0;
                rejected_frames_saved = 0;
                lost_win_logged = 0;
                last_saved_frame = Instant::now() - Duration::from_secs(10);
                last_res = [frame.image.width(), frame.image.height()];
                last_theme_str = "unknown".to_string();
            }

            #[cfg(feature = "debug-capture")]
            if let Some(ref mut sess) = dbg_session {
                if let Some(theme) = meta.modal_theme {
                    last_theme_str = format!("{:?}", theme).to_lowercase();
                }
                let unknown_jobs = obs
                    .rows
                    .iter()
                    .filter(|r| r.job_id == allaganeye_core::JobId::Unknown)
                    .count();
                let row_jobs: Vec<&str> = obs.rows.iter().map(|r| r.job_id.as_str()).collect();

                // Trace records ONLY rule/rects/cards/breakdown/scroll/jobs/counts (NEVER player names)
                let _ = sess.append_ocr_trace(&serde_json::json!({
                    "ts": Utc::now().to_rfc3339(),
                    "window_rect": meta.window_rect,
                    "modal_rect": meta.modal_rect,
                    "rule_id": obs.rule_id,
                    "own_gc": obs.own_gc,
                    "duration_sec": obs.duration_sec,
                    "team_cards": obs.team_cards,
                    "team_breakdowns": obs.team_breakdowns,
                    "scroll": obs.scroll,
                    "parsed_rows": meta.parsed_rows,
                    "detected_row_bands": meta.detected_row_bands,
                    "unknown_jobs": unknown_jobs,
                    "row_jobs": row_jobs,
                    "modal_theme": last_theme_str,
                }));

                let now_inst = Instant::now();
                let save_modal = meta.modal_rect.is_some() && modal_frames_saved < 4;
                let save_unkjob = unknown_jobs > 0 && unkjob_frames_saved < 3;
                let save_cardmiss = obs.team_cards.len() < 3 && cardmiss_frames_saved < 2;
                let save_periodic =
                    now_inst.duration_since(last_saved_frame) >= Duration::from_millis(500);

                if save_modal || save_unkjob || save_cardmiss || save_periodic {
                    let crop = image::imageops::crop_imm(&frame.image, win.x, win.y, win.w, win.h)
                        .to_image();
                    let tag = if save_modal {
                        modal_captured = true;
                        modal_frames_saved += 1;
                        "modal"
                    } else if save_unkjob {
                        unkjob_frames_saved += 1;
                        "unkjob"
                    } else if save_cardmiss {
                        cardmiss_frames_saved += 1;
                        "cardmiss"
                    } else {
                        "result"
                    };
                    let _ = sess.save_frame(tag, &crop);
                    last_saved_frame = now_inst;
                    let _ = sess.append_perf(&serde_json::json!({
                        "ts": Utc::now().to_rfc3339(),
                        "state": format!("{:?}", state_machine.state()),
                        "capture_ms": cap_ms,
                        "detect_ms": det_ms,
                        "parse_ms": parse_ms,
                    }));
                }
            }
            #[cfg(not(feature = "debug-capture"))]
            let _ = (cap_ms, det_ms, parse_ms);

            // Refresh cached patch version and screenshot opt-in before creating a new match collector
            if state_machine.state() == MonitorState::Idle
                || state_machine.state() == MonitorState::InMatch
            {
                state_machine.set_patch_version(resolve_cached_patch_version(&storage));
                save_screenshots_enabled = config_store
                    .load_settings()
                    .map(|s| s.save_result_screenshots)
                    .unwrap_or(false);
                screenshot_buf.clear();
            }

            if save_screenshots_enabled {
                screenshot_buf.observe(&frame.image, &obs, &meta);
            }

            let events = state_machine.on_result_observation(obs, frame.captured_at);
            for ev in events {
                if let CollectionEvent::LiteRecorded(m) | CollectionEvent::FullFinalized(m) = ev {
                    persist_and_notify_match(&m, &storage, &config_store, &app_handle, &last_error);
                    let _ = screenshot_buf.save_and_clear(&app_root, &m, save_screenshots_enabled);
                }
            }
        } else {
            #[cfg(feature = "debug-capture")]
            if let Some(cand) = detect_result_window(&frame.image) {
                if let Some(ref mut sess) = dbg_session {
                    if rejected_frames_saved < 3 {
                        rejected_frames_saved += 1;
                        let crop =
                            image::imageops::crop_imm(&frame.image, cand.x, cand.y, cand.w, cand.h)
                                .to_image();
                        let _ = sess.save_frame("rejected", &crop);
                        let _ = sess.append_ocr_trace(&serde_json::json!({
                            "ts": Utc::now().to_rfc3339(),
                            "rejected_result_frame": true,
                            "window_rect": cand,
                        }));
                    }
                }
                if last_reject_log.elapsed() >= Duration::from_secs(5) {
                    last_reject_log = Instant::now();
                    append_monitor_diag(
                        &app_root,
                        &format!(
                            "candidate_rejected rect={}x{}@{},{} frame={}x{}",
                            cand.w,
                            cand.h,
                            cand.x,
                            cand.y,
                            frame.image.width(),
                            frame.image.height()
                        ),
                    );
                }
            } else if let Some(ref mut sess) = dbg_session {
                if lost_win_logged < 8 {
                    lost_win_logged += 1;
                    let _ = sess.append_ocr_trace(&serde_json::json!({
                        "ts": Utc::now().to_rfc3339(),
                        "result_window_lost": true,
                        "frame_w": frame.image.width(),
                        "frame_h": frame.image.height(),
                    }));
                }
            }
            let has_sb = CollectionStateMachine::probe_scorebar_present(&frame.image);
            let events = state_machine.on_gameplay_tick(has_sb, frame.captured_at);
            for ev in events {
                if let CollectionEvent::LiteRecorded(m) | CollectionEvent::FullFinalized(m) = ev {
                    persist_and_notify_match(&m, &storage, &config_store, &app_handle, &last_error);
                    let _ = screenshot_buf.save_and_clear(&app_root, &m, save_screenshots_enabled);
                    #[cfg(feature = "debug-capture")]
                    finalize_debug_session(
                        dbg_session.take(),
                        &m,
                        capture_mode,
                        &last_theme_str,
                        last_res,
                        modal_captured,
                    );
                }
            }
        }

        if let Ok(mut ms) = monitor_state.lock() {
            *ms = state_machine.state();
        }
        let remaining = state_machine
            .state()
            .polling_interval()
            .saturating_sub(tick_start.elapsed());
        if !remaining.is_zero() {
            thread::sleep(remaining);
        }
    }

    // Flush any active result session cleanly on stop so the player doesn't lose a just-viewed match
    if let Some(CollectionEvent::LiteRecorded(m) | CollectionEvent::FullFinalized(m)) =
        state_machine.finalize_active()
    {
        persist_and_notify_match(&m, &storage, &config_store, &app_handle, &last_error);
        let _ = screenshot_buf.save_and_clear(&app_root, &m, save_screenshots_enabled);
        #[cfg(feature = "debug-capture")]
        finalize_debug_session(
            dbg_session.take(),
            &m,
            capture_mode,
            &last_theme_str,
            last_res,
            modal_captured,
        );
    }

    if let Ok(mut ms) = monitor_state.lock() {
        *ms = MonitorState::Idle;
    }
}

#[cfg(feature = "debug-capture")]
fn finalize_debug_session(
    sess_opt: Option<DebugCaptureSession>,
    finalized: &FinalizedMatch,
    capture_mode: CaptureMode,
    theme_str: &str,
    res: [u32; 2],
    modal_captured: bool,
) {
    if let Some(sess) = sess_opt {
        let _ = sess.write_meta(&MatchCaptureMeta {
            build_version: format!("{}-debug", APP_VERSION),
            match_id: finalized.match_id.to_string(),
            rule_id: finalized.rule_id.as_str().to_string(),
            ui_theme: theme_str.to_string(),
            resolution: res,
            capture_mode: format!("{:?}", capture_mode).to_lowercase(),
            final_status: format!("{:?}", finalized.validation_status).to_lowercase(),
            warnings: finalized
                .warnings
                .iter()
                .map(|w| format!("{:?}: {}", w.code, w.detail))
                .collect(),
        });
        let _ = sess.write_validation(&serde_json::json!({
            "collection_mode": finalized.collection_mode,
            "validation_status": finalized.validation_status,
            "rule_id": finalized.rule_id,
            "own_gc": finalized.own_gc,
            "own_rank": finalized.own_rank,
            "duration_sec": finalized.duration_sec,
            "participant_count": finalized.participants.len(),
            "modal_captured": modal_captured,
            "fingerprint": finalized.fingerprint,
            "warnings": finalized.warnings,
        }));
    }
}
