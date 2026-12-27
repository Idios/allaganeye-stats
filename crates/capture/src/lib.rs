use allaganeye_core::{CollectionMode, FinalizedMatch, FrameObservation, MatchCollector};
use chrono::{DateTime, Utc};
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use thiserror::Error;

#[cfg(windows)]
pub mod windows_impl;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    #[default]
    DxgiDda,
    Wgc,
}

#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub image: RgbImage,
    pub captured_at: DateTime<Utc>,
    pub mode: CaptureMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureAdvisory {
    pub code: String,
    pub message: String,
    pub suggest_switch_to_wgc: bool,
}

/// Non-intrusive classification of FF14's current display mode when foregrounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayModeState {
    /// FF14 is not running or not the foreground window (e.g. user Alt+Tabbed to check the tool).
    NotForeground,
    /// FF14 is foreground in Borderless Windowed (仮想フルスクリーン) or Windowed mode.
    WindowedOrBorderless,
    /// FF14 is foreground in Direct3D Exclusive Fullscreen mode (`QUNS_RUNNING_D3D_FULL_SCREEN`).
    ExclusiveFullscreen,
}

/// Latches an `EXCLUSIVE_FULLSCREEN` advisory so it remains visible even after the user
/// Alt+Tabs away from FF14 to inspect AllaganEye Stats, and auto-clears once FF14 is
/// observed foregrounded in Borderless/Windowed mode.
#[derive(Debug, Default)]
pub struct FullscreenAdvisoryTracker {
    latched: bool,
}

impl FullscreenAdvisoryTracker {
    pub fn observe(&mut self, state: DisplayModeState) -> Option<CaptureAdvisory> {
        match state {
            DisplayModeState::ExclusiveFullscreen => {
                self.latched = true;
            }
            DisplayModeState::WindowedOrBorderless => {
                self.latched = false;
            }
            DisplayModeState::NotForeground => {
                // Keep latched state while user inspects the tool window after Alt+Tab.
            }
        }
        self.current_advisory()
    }

    pub fn current_advisory(&self) -> Option<CaptureAdvisory> {
        self.latched.then(|| CaptureAdvisory {
            code: "EXCLUSIVE_FULLSCREEN".to_string(),
            message: "FF14 がフルスクリーンモードで動作しています。排他フルスクリーンは非対応のため、FF14 の「システムコンフィグ」→「ディスプレイ設定」→「スクリーンモード設定」から「仮想フルスクリーンモード」または「ウィンドウモード」へ変更してください。".to_string(),
            suggest_switch_to_wgc: false,
        })
    }
}

/// Fast sampled black-frame detector (`< 0.05 ms`).
/// Returns `true` if >= 99% of sampled pixels are near-black (`max(R, G, B) <= 4`).
pub fn is_black_frame(img: &RgbImage) -> bool {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return true;
    }
    let step_x = (w / 32).max(1) as usize;
    let step_y = (h / 32).max(1) as usize;
    let mut total = 0u32;
    let mut black = 0u32;
    for y in (0..h).step_by(step_y) {
        for x in (0..w).step_by(step_x) {
            let p = img.get_pixel(x, y);
            total += 1;
            if p[0] <= 4 && p[1] <= 4 && p[2] <= 4 {
                black += 1;
            }
        }
    }
    total > 0 && (black as f32 / total as f32) >= 0.99
}

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("CAP_WINDOW_NOT_FOUND: FF14 ウィンドウが見つかりません")]
    WindowNotFound,
    #[error("CAP_ACCESS_LOST: 画面出力へのアクセスが一時中断されました（再初期化が必要）")]
    AccessLost,
    #[error("CAP_TRANSIENT: 一時的な画面状態変化のため待機中: {0}")]
    Transient(String),
    #[error("CAP_INIT_FAILED: キャプチャ初期化に失敗しました: {0}")]
    InitFailed(String),
    #[error("CAP_UNSUPPORTED: {0}")]
    Unsupported(String),
}

impl CaptureError {
    /// Returns true for expected temporary OS/display transitions (lock screen, UAC, sleep,
    /// HDR/mode change, GPU reset) that should silently retry without surfacing UI errors.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::AccessLost | Self::Transient(_))
    }
}

/// Abstract screen capture interface (DXGI DDA default, WGC fallback, mockable for tests).
/// INVARIANT: Read-only frame acquisition only. Never touches game process memory or input.
pub trait ScreenCaptureProvider: Send {
    fn mode(&self) -> CaptureMode;
    fn capture_frame(&mut self) -> Result<Option<CapturedFrame>, CaptureError>;
    fn reset(&mut self) -> Result<(), CaptureError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorState {
    Idle,
    InMatch,
    ResultDetected,
    LiteSaved,
    FullCollecting,
}

impl MonitorState {
    /// Adaptive polling interval per NFR-02 / architecture spec.
    pub fn polling_interval(&self) -> Duration {
        match self {
            Self::Idle => Duration::from_millis(1500),
            Self::InMatch => Duration::from_millis(1000),
            Self::ResultDetected | Self::LiteSaved | Self::FullCollecting => {
                Duration::from_millis(150)
            }
        }
    }
}

/// Events emitted by the 2-stage collection state machine.
#[derive(Debug, Clone)]
pub enum CollectionEvent {
    MatchStarted { started_at: DateTime<Utc> },
    LiteRecorded(FinalizedMatch),
    FullFinalized(FinalizedMatch),
}

/// Minimum time a result window must stay absent before finalizing a match session,
/// preventing brief dialogs/tooltips/focus switches from splitting one match into multiple rows.
const RESULT_CLOSE_GRACE_SECS: i64 = 4;

/// 2-stage Lite / Full collection state machine (order-independent, mid-match launch capable).
pub struct CollectionStateMachine {
    state: MonitorState,
    started_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
    patch_version: Option<String>,
    collector: Option<MatchCollector>,
    lite_emitted: bool,
    missing_result_streak: u32,
    last_result_seen_at: Option<DateTime<Utc>>,
    result_frames_seen: u32,
}

impl CollectionStateMachine {
    pub fn new(patch_version: Option<String>) -> Self {
        Self {
            state: MonitorState::Idle,
            started_at: None,
            ended_at: None,
            patch_version,
            collector: None,
            lite_emitted: false,
            missing_result_streak: 0,
            last_result_seen_at: None,
            result_frames_seen: 0,
        }
    }

    pub fn state(&self) -> MonitorState {
        self.state
    }

    pub fn set_patch_version(&mut self, patch: Option<String>) {
        self.patch_version = patch;
    }

    /// Lightweight scorebar presence probe (3-region GC color/emblem heuristic).
    pub fn probe_scorebar_present(frame: &RgbImage) -> bool {
        let (w, h) = frame.dimensions();
        if w < 640 || h < 360 {
            return false;
        }
        // Top-center scorebar band (y: 0..6% of height, x: 25%..75% of width)
        let y0 = 0;
        let y1 = ((h as f32) * 0.06).round() as u32;
        let x0 = ((w as f32) * 0.25).round() as u32;
        let x1 = ((w as f32) * 0.75).round() as u32;
        let mut red = 0u32;
        let mut yellow = 0u32;
        let mut blue = 0u32;
        for y in (y0..y1).step_by(2) {
            for x in (x0..x1).step_by(4) {
                let p = frame.get_pixel(x, y);
                let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
                if r > 130 && r - b > 55 && r - g > 40 {
                    red += 1;
                } else if r > 140 && g > 125 && b < 75 {
                    yellow += 1;
                } else if b > 130 && b - r > 50 {
                    blue += 1;
                }
            }
        }
        red >= 15 && yellow >= 15 && blue >= 15
    }

    /// Feed a scorebar probe tick when no result screen is currently visible.
    pub fn on_gameplay_tick(
        &mut self,
        scorebar_present: bool,
        now: DateTime<Utc>,
    ) -> Vec<CollectionEvent> {
        let mut events = Vec::new();
        match self.state {
            MonitorState::Idle => {
                if scorebar_present {
                    self.state = MonitorState::InMatch;
                    self.started_at = Some(now);
                    self.ended_at = None;
                    events.push(CollectionEvent::MatchStarted { started_at: now });
                }
            }
            MonitorState::InMatch => {
                // Remain InMatch until result window appears
            }
            MonitorState::ResultDetected
            | MonitorState::LiteSaved
            | MonitorState::FullCollecting => {
                self.missing_result_streak += 1;
                let grace_elapsed = self
                    .last_result_seen_at
                    .is_none_or(|t| (now - t).num_seconds() >= RESULT_CLOSE_GRACE_SECS);
                // Require both consecutive absent frames and a 4s grace window to avoid splitting
                // one match when dialogs or brief occlusions hide the result screen.
                if self.missing_result_streak >= 3 && grace_elapsed {
                    if let Some(ev) = self.finalize_active() {
                        events.push(ev);
                    }
                }
            }
        }
        events
    }

    /// Feed a parsed result screen observation.
    pub fn on_result_observation(
        &mut self,
        obs: FrameObservation,
        now: DateTime<Utc>,
    ) -> Vec<CollectionEvent> {
        let events = Vec::new();
        self.missing_result_streak = 0;
        self.last_result_seen_at = Some(now);

        if self.collector.is_none() {
            self.ended_at = Some(now);
            self.collector = Some(MatchCollector::new(
                obs.rule_id,
                obs.own_gc,
                self.started_at,
                self.ended_at,
                self.patch_version.clone(),
            ));
            self.state = MonitorState::ResultDetected;
            self.lite_emitted = false;
        }

        if let Some(ref mut collector) = self.collector {
            self.result_frames_seen += 1;
            let has_self_row = obs.rows.iter().any(|r| r.is_pinned_self_row && !r.occluded);
            collector.observe_frame(obs);

            if !self.lite_emitted && has_self_row {
                self.lite_emitted = true;
                self.state = MonitorState::LiteSaved;
            }
            if collector.has_full_activity() {
                self.state = MonitorState::FullCollecting;
            }
        }
        events
    }

    /// Explicitly close the active result session (e.g. result window closed or timeout).
    pub fn finalize_active(&mut self) -> Option<CollectionEvent> {
        let collector = self.collector.take()?;
        let frames_seen = self.result_frames_seen;
        let finalized = collector.finalize();
        self.state = MonitorState::Idle;
        self.started_at = None;
        self.ended_at = None;
        self.lite_emitted = false;
        self.missing_result_streak = 0;
        self.last_result_seen_at = None;
        self.result_frames_seen = 0;

        // Hard final guard: never persist empty 0-participant matches or single-frame 0/0/0 noise.
        if finalized.participants.is_empty() {
            return None;
        }
        if finalized.collection_mode == CollectionMode::Lite
            && finalized.teams.iter().all(|t| t.score == 0)
            && frames_seen < 2
        {
            return None;
        }

        if finalized.collection_mode == CollectionMode::Full {
            Some(CollectionEvent::FullFinalized(finalized))
        } else {
            Some(CollectionEvent::LiteRecorded(finalized))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use allaganeye_core::{
        AllianceLetter, FilterTab, GrandCompany, JobId, ObservedRow, RuleId, ScrollState,
        TeamBreakdown, TeamScore, ValidationStatus,
    };
    use std::collections::HashMap;

    #[test]
    fn test_is_black_frame_detects_pure_black_and_ignores_normal_scene() {
        let black = RgbImage::from_pixel(1280, 720, image::Rgb([0, 0, 0]));
        assert!(is_black_frame(&black));

        let near_black = RgbImage::from_pixel(1280, 720, image::Rgb([2, 3, 2]));
        assert!(is_black_frame(&near_black));

        let normal = RgbImage::from_pixel(1280, 720, image::Rgb([40, 55, 70]));
        assert!(!is_black_frame(&normal));
    }

    #[test]
    fn test_fullscreen_advisory_latches_on_alt_tab_and_clears_on_borderless() {
        let mut tracker = FullscreenAdvisoryTracker::default();
        assert!(tracker.observe(DisplayModeState::NotForeground).is_none());
        assert!(tracker
            .observe(DisplayModeState::WindowedOrBorderless)
            .is_none());

        // Detecting exclusive fullscreen raises the warning (without WGC switch suggestion)
        let adv = tracker
            .observe(DisplayModeState::ExclusiveFullscreen)
            .expect("exclusive fullscreen must emit advisory");
        assert_eq!(adv.code, "EXCLUSIVE_FULLSCREEN");
        assert!(!adv.suggest_switch_to_wgc);
        assert!(adv.message.contains("仮想フルスクリーン"));

        // Alt+Tabbing to AllaganEye Stats keeps the warning visible
        let kept = tracker
            .observe(DisplayModeState::NotForeground)
            .expect("advisory must stay latched while inspecting the tool");
        assert_eq!(kept.code, "EXCLUSIVE_FULLSCREEN");

        // Switching FF14 to Borderless/Windowed clears the warning automatically
        assert!(tracker
            .observe(DisplayModeState::WindowedOrBorderless)
            .is_none());
        assert!(tracker.observe(DisplayModeState::NotForeground).is_none());
    }

    #[test]
    fn test_state_machine_mid_match_launch_lite_and_full() {
        let mut sm = CollectionStateMachine::new(Some("7.4".to_string()));
        assert_eq!(sm.state(), MonitorState::Idle);
        assert_eq!(sm.state().polling_interval(), Duration::from_millis(1500));

        // Mid-match launch directly into ResultDetected!
        let now = Utc::now();
        let obs = FrameObservation {
            rule_id: RuleId::Triumph,
            own_gc: GrandCompany::Adder,
            duration_sec: Some(924),
            team_cards: vec![
                TeamScore {
                    gc: GrandCompany::Maelstrom,
                    rank: 2,
                    score: 1384,
                    score_max: 1400,
                    breakdown: None,
                },
                TeamScore {
                    gc: GrandCompany::Adder,
                    rank: 1,
                    score: 1400,
                    score_max: 1400,
                    breakdown: None,
                },
                TeamScore {
                    gc: GrandCompany::Flames,
                    rank: 3,
                    score: 1104,
                    score_max: 1400,
                    breakdown: None,
                },
            ],
            team_breakdowns: None,
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: 0.0,
                thumb_ratio: 0.14,
            }),
            rows: vec![ObservedRow {
                is_pinned_self_row: true,
                character_name: "Self Hero".to_string(),
                home_world: "Belias".to_string(),
                gc: GrandCompany::Adder,
                alliance: Some(AllianceLetter::A),
                job_id: JobId::GNB,
                kills: 4,
                deaths: 2,
                assists: 28,
                damage_to_players: 1465344,
                damage_to_objects: None,
                damage_taken: 1309571,
                healing: 1511456,
                occupations: None,
                hold_time_sec: None,
                confidence: 0.95,
                occluded: false,
            }],
        };

        sm.on_result_observation(obs, now);
        assert_eq!(sm.state(), MonitorState::LiteSaved);
        assert_eq!(sm.state().polling_interval(), Duration::from_millis(150));

        // 3 missing ticks advancing past the 4s close grace -> emits LiteRecorded with duration_sec=924 even on mid-match start
        assert!(sm
            .on_gameplay_tick(false, now + chrono::Duration::seconds(1))
            .is_empty());
        assert!(sm
            .on_gameplay_tick(false, now + chrono::Duration::seconds(2))
            .is_empty());
        let evs = sm.on_gameplay_tick(false, now + chrono::Duration::seconds(4));
        assert_eq!(evs.len(), 1);
        match &evs[0] {
            CollectionEvent::LiteRecorded(m) => {
                assert_eq!(m.collection_mode, CollectionMode::Lite);
                assert_eq!(m.validation_status, ValidationStatus::LiteOnly);
                assert_eq!(m.duration_sec, Some(924));
                assert_eq!(m.participants.len(), 1);
            }
            other => panic!("expected LiteRecorded, got {:?}", other),
        }
        assert_eq!(sm.state(), MonitorState::Idle);
    }

    #[test]
    fn test_state_machine_survives_brief_occlusion_without_splitting() {
        let mut sm = CollectionStateMachine::new(Some("7.4".to_string()));
        let t0 = Utc::now();
        let make_obs = || FrameObservation {
            rule_id: RuleId::Naadam,
            own_gc: GrandCompany::Adder,
            duration_sec: Some(785),
            team_cards: vec![TeamScore {
                gc: GrandCompany::Adder,
                rank: 1,
                score: 1400,
                score_max: 1400,
                breakdown: None,
            }],
            team_breakdowns: None,
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: 0.0,
                thumb_ratio: 0.14,
            }),
            rows: vec![ObservedRow {
                is_pinned_self_row: true,
                character_name: "Self Hero".to_string(),
                home_world: "Belias".to_string(),
                gc: GrandCompany::Adder,
                alliance: Some(AllianceLetter::A),
                job_id: JobId::MNK,
                kills: 4,
                deaths: 1,
                assists: 20,
                damage_to_players: 1_200_000,
                damage_to_objects: None,
                damage_taken: 800_000,
                healing: 500_000,
                occupations: None,
                hold_time_sec: Some(30),
                confidence: 0.95,
                occluded: false,
            }],
        };

        sm.on_result_observation(make_obs(), t0);
        assert_eq!(sm.state(), MonitorState::LiteSaved);

        // 5 absent ticks within 3 seconds must NOT finalize or split the session
        for ms in [500i64, 1000, 1500, 2000, 3000] {
            assert!(sm
                .on_gameplay_tick(false, t0 + chrono::Duration::milliseconds(ms))
                .is_empty());
            assert_eq!(sm.state(), MonitorState::LiteSaved);
        }

        // Result screen reappears at t0 + 3s -> resets streak and grace timer inside same session
        sm.on_result_observation(make_obs(), t0 + chrono::Duration::seconds(3));
        assert_eq!(sm.state(), MonitorState::LiteSaved);

        assert!(sm
            .on_gameplay_tick(false, t0 + chrono::Duration::seconds(4))
            .is_empty());
        assert!(sm
            .on_gameplay_tick(false, t0 + chrono::Duration::seconds(6))
            .is_empty());
        let evs = sm.on_gameplay_tick(false, t0 + chrono::Duration::seconds(8));
        assert_eq!(evs.len(), 1);
        assert_eq!(sm.state(), MonitorState::Idle);
    }

    #[test]
    fn test_state_machine_transitions_to_full_collecting_on_breakdown() {
        let mut sm = CollectionStateMachine::new(Some("7.4".to_string()));
        let now = Utc::now();
        let evs = sm.on_gameplay_tick(true, now);
        assert_eq!(sm.state(), MonitorState::InMatch);
        assert_eq!(evs.len(), 1);

        let mut bd = HashMap::new();
        bd.insert(
            GrandCompany::Maelstrom,
            TeamBreakdown {
                pts_occupation: 1000,
                pts_kills: 200,
                pts_objectives: None,
                pts_ko_loss: -100,
                breakdown_total: 1100,
            },
        );
        sm.on_result_observation(
            FrameObservation {
                rule_id: RuleId::Triumph,
                own_gc: GrandCompany::Maelstrom,
                duration_sec: Some(600),
                team_cards: vec![],
                team_breakdowns: Some(bd),
                scroll: None,
                rows: vec![],
            },
            now,
        );
        assert_eq!(sm.state(), MonitorState::FullCollecting);
    }

    #[test]
    fn test_finalize_active_drops_zero_participant_match() {
        let mut sm = CollectionStateMachine::new(Some("7.4".to_string()));
        let now = Utc::now();
        sm.on_result_observation(
            FrameObservation {
                rule_id: RuleId::Triumph,
                own_gc: GrandCompany::Maelstrom,
                duration_sec: Some(120),
                team_cards: vec![TeamScore {
                    gc: GrandCompany::Maelstrom,
                    rank: 1,
                    score: 1400,
                    score_max: 1400,
                    breakdown: None,
                }],
                team_breakdowns: None,
                scroll: None,
                rows: vec![],
            },
            now,
        );
        assert!(sm.finalize_active().is_none());
        assert_eq!(sm.state(), MonitorState::Idle);
    }
}
