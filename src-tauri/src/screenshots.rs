use allaganeye_core::{FinalizedMatch, FrameObservation, ParsedFrameMeta, Rect};
use chrono::Local;
use image::RgbImage;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Validate `match_id` so screenshot filenames and Explorer selection cannot traverse paths.
pub fn is_safe_match_id(match_id: &str) -> bool {
    !match_id.is_empty()
        && match_id.len() <= 64
        && match_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn crop_window_safe(img: &RgbImage, win: Rect) -> Option<RgbImage> {
    let x = win.x.min(img.width());
    let y = win.y.min(img.height());
    let w = win.w.min(img.width().saturating_sub(x));
    let h = win.h.min(img.height().saturating_sub(y));
    if w == 0 || h == 0 {
        return None;
    }
    Some(image::imageops::crop_imm(img, x, y, w, h).to_image())
}

/// Holds up to 2 best result-window crops per match:
/// 1) main result screen (`_result.png`)
/// 2) `i` breakdown modal screen (`_breakdown.png`)
#[derive(Default)]
pub struct ResultScreenshotBuffer {
    main_crop: Option<RgbImage>,
    main_score: usize,
    breakdown_crop: Option<RgbImage>,
    breakdown_score: usize,
}

impl ResultScreenshotBuffer {
    pub fn clear(&mut self) {
        self.main_crop = None;
        self.main_score = 0;
        self.breakdown_crop = None;
        self.breakdown_score = 0;
    }

    pub fn observe(&mut self, frame: &RgbImage, obs: &FrameObservation, meta: &ParsedFrameMeta) {
        if meta.modal_rect.is_none() {
            let non_occluded = obs.rows.iter().filter(|r| !r.occluded).count();
            let cards_bonus = if obs.team_cards.len() >= 3 { 100 } else { 0 };
            let duration_bonus = if obs.duration_sec.is_some() { 50 } else { 0 };
            let scroll_top_bonus = if obs.scroll.as_ref().is_some_and(|s| s.position <= 0.05) {
                200
            } else {
                0
            };
            let score = 1 + scroll_top_bonus + cards_bonus + duration_bonus + non_occluded;
            if score > self.main_score {
                if let Some(crop) = crop_window_safe(frame, meta.window_rect) {
                    self.main_crop = Some(crop);
                    self.main_score = score;
                }
            }
        } else if let Some(ref bds) = obs.team_breakdowns {
            let score = bds.len();
            if score > self.breakdown_score {
                if let Some(crop) = crop_window_safe(frame, meta.window_rect) {
                    self.breakdown_crop = Some(crop);
                    self.breakdown_score = score;
                }
            }
        }
    }

    pub fn save_and_clear(
        &mut self,
        app_root: &Path,
        finalized: &FinalizedMatch,
        enabled: bool,
    ) -> Result<Vec<PathBuf>, String> {
        let main = self.main_crop.take();
        let breakdown = self.breakdown_crop.take();
        self.main_score = 0;
        self.breakdown_score = 0;

        if !enabled
            || (main.is_none() && breakdown.is_none())
            || !is_safe_match_id(&finalized.match_id)
        {
            return Ok(Vec::new());
        }

        let dir = app_root.join("screenshots");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

        let ts = finalized
            .recorded_at
            .with_timezone(&Local)
            .format("%Y%m%d_%H%M%S");
        let prefix = format!(
            "{}_{}_{}",
            ts,
            finalized.rule_id.as_str(),
            finalized.match_id
        );
        let mut saved = Vec::new();

        if let Some(img) = main {
            let p = dir.join(format!("{}_result.png", prefix));
            img.save(&p).map_err(|e| e.to_string())?;
            saved.push(p);
        }
        if let Some(img) = breakdown {
            let p = dir.join(format!("{}_breakdown.png", prefix));
            img.save(&p).map_err(|e| e.to_string())?;
            saved.push(p);
        }
        Ok(saved)
    }
}

pub fn list_match_screenshots_in_dir(screenshots_dir: &Path, match_id: &str) -> Vec<String> {
    if !is_safe_match_id(match_id) || !screenshots_dir.is_dir() {
        return Vec::new();
    }
    let needle = format!("_{}_", match_id);
    let mut files = Vec::new();
    if let Ok(entries) = fs::read_dir(screenshots_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if name.contains(&needle) && name.ends_with(".png") {
                        files.push(name.to_string());
                    }
                }
            }
        }
    }
    files.sort_by_key(|name| (!name.ends_with("_result.png"), name.clone()));
    files
}

/// Extract `match_id` from `{YYYYMMDD}_{HHMMSS}_{rule_id}_{match_id}_{result|breakdown}.png`.
pub fn extract_match_id_from_filename(name: &str) -> Option<String> {
    let stem = name
        .strip_suffix("_result.png")
        .or_else(|| name.strip_suffix("_breakdown.png"))?;
    let mut parts = stem.splitn(4, '_');
    let date = parts.next()?;
    let time = parts.next()?;
    let rule = parts.next()?;
    let match_id = parts.next()?;
    if date.len() != 8
        || !date.bytes().all(|b| b.is_ascii_digit())
        || time.len() != 6
        || !time.bytes().all(|b| b.is_ascii_digit())
        || rule.is_empty()
        || !is_safe_match_id(match_id)
    {
        return None;
    }
    Some(match_id.to_string())
}

pub fn list_screenshot_map_in_dir(screenshots_dir: &Path) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    if !screenshots_dir.is_dir() {
        return map;
    }
    if let Ok(entries) = fs::read_dir(screenshots_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if let Some(match_id) = extract_match_id_from_filename(name) {
                    map.entry(match_id).or_default().push(name.to_string());
                }
            }
        }
    }
    for files in map.values_mut() {
        files.sort_by_key(|name| (!name.ends_with("_result.png"), name.clone()));
    }
    map
}

pub fn open_match_screenshot_file(
    app_root: &Path,
    match_id: &str,
    file_name: Option<&str>,
) -> Result<(), String> {
    if !is_safe_match_id(match_id) {
        return Err("不正な試合IDです".to_string());
    }
    let dir = app_root.join("screenshots");
    let files = list_match_screenshots_in_dir(&dir, match_id);
    let chosen = match file_name {
        Some(req) => files.iter().find(|f| f.as_str() == req),
        None => files.first(),
    }
    .ok_or_else(|| "この試合のスクリーンショットが見つかりません".to_string())?;
    let target = dir.join(chosen);

    #[cfg(windows)]
    {
        Command::new("explorer.exe")
            .arg(&target)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = target;
        Ok(())
    }
}

pub fn open_screenshots_in_explorer(app_root: &Path, match_id: Option<&str>) -> Result<(), String> {
    let dir = app_root.join("screenshots");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    #[cfg(windows)]
    {
        if let Some(id) = match_id {
            let files = list_match_screenshots_in_dir(&dir, id);
            if let Some(first) = files.first() {
                Command::new("explorer.exe")
                    .arg(format!("/select,{}", dir.join(first).display()))
                    .spawn()
                    .map_err(|e| e.to_string())?;
                return Ok(());
            }
        }
        Command::new("explorer.exe")
            .arg(&dir)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = (dir, match_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use allaganeye_core::{
        AllianceLetter, CollectionMode, FilterTab, GrandCompany, JobId, ObservedRow, RuleId,
        ScrollState, TeamBreakdown, TeamScore, ValidationStatus,
    };
    use chrono::Utc;
    use image::Rgb;
    use std::collections::HashMap;

    fn sample_meta(modal: bool) -> ParsedFrameMeta {
        ParsedFrameMeta {
            window_rect: Rect {
                x: 2,
                y: 2,
                w: 8,
                h: 6,
            },
            modal_rect: modal.then_some(Rect {
                x: 3,
                y: 3,
                w: 4,
                h: 3,
            }),
            modal_theme: None,
            detected_row_bands: 1,
            parsed_rows: 1,
        }
    }

    fn sample_row(occluded: bool) -> ObservedRow {
        ObservedRow {
            is_pinned_self_row: true,
            character_name: "Test".to_string(),
            home_world: "Belias".to_string(),
            gc: GrandCompany::Maelstrom,
            alliance: Some(AllianceLetter::A),
            job_id: JobId::GNB,
            kills: 1,
            deaths: 0,
            assists: 2,
            damage_to_players: 1000,
            damage_to_objects: None,
            damage_taken: 500,
            healing: 300,
            occupations: None,
            hold_time_sec: None,
            confidence: 0.9,
            occluded,
        }
    }

    fn sample_cards() -> Vec<TeamScore> {
        GrandCompany::ALL
            .iter()
            .enumerate()
            .map(|(i, &gc)| TeamScore {
                gc,
                rank: (i + 1) as u8,
                score: 1400 - (i as u32) * 100,
                score_max: 1400,
                breakdown: None,
            })
            .collect()
    }

    fn sample_obs(pos: f32, occluded: bool, with_cards: bool, with_bd: bool) -> FrameObservation {
        let mut bd_map = HashMap::new();
        if with_bd {
            bd_map.insert(
                GrandCompany::Maelstrom,
                TeamBreakdown {
                    pts_occupation: 1000,
                    pts_kills: 400,
                    pts_objectives: None,
                    pts_ko_loss: 0,
                    breakdown_total: 1400,
                },
            );
        }
        FrameObservation {
            rule_id: RuleId::Triumph,
            own_gc: GrandCompany::Maelstrom,
            duration_sec: Some(600),
            team_cards: if with_cards { sample_cards() } else { vec![] },
            team_breakdowns: with_bd.then_some(bd_map),
            scroll: Some(ScrollState {
                tab: FilterTab::All,
                sort_signature: 1,
                position: pos,
                thumb_ratio: 0.2,
            }),
            rows: vec![sample_row(occluded)],
        }
    }

    fn sample_match(match_id: &str) -> FinalizedMatch {
        FinalizedMatch {
            match_id: match_id.to_string(),
            recorded_at: Utc::now(),
            started_at: None,
            ended_at: None,
            duration_sec: Some(600),
            patch_version: Some("7.4".to_string()),
            rule_id: RuleId::Triumph,
            map_id: "onsal_hakair".to_string(),
            collection_mode: CollectionMode::Full,
            validation_status: ValidationStatus::Verified,
            own_gc: GrandCompany::Maelstrom,
            own_rank: 1,
            is_draw: false,
            teams: sample_cards(),
            participants: vec![],
            warnings: vec![],
            self_character_name: None,
            self_home_world: None,
            fingerprint: None,
        }
    }

    #[test]
    fn test_is_safe_match_id() {
        assert!(is_safe_match_id("01JXYZ1234567890ABCDEFGHJK"));
        assert!(is_safe_match_id("match_01-abc"));
        assert!(!is_safe_match_id(""));
        assert!(!is_safe_match_id("../secret"));
        assert!(!is_safe_match_id("a/b"));
        assert!(!is_safe_match_id("a\\b"));
        assert!(!is_safe_match_id(&"a".repeat(65)));
    }

    #[test]
    fn test_buffer_prefers_top_unoccluded_result_and_parsed_breakdown() {
        let mut buf = ResultScreenshotBuffer::default();
        let top_img = RgbImage::from_pixel(16, 12, Rgb([10, 200, 10]));
        let scrolled_img = RgbImage::from_pixel(16, 12, Rgb([200, 10, 10]));
        let bd_raw_img = RgbImage::from_pixel(16, 12, Rgb([10, 10, 100]));
        let bd_parsed_img = RgbImage::from_pixel(16, 12, Rgb([10, 10, 250]));

        buf.observe(
            &top_img,
            &sample_obs(0.0, false, true, false),
            &sample_meta(false),
        );
        // Scrolled-down frame must NOT overwrite top clean result crop
        buf.observe(
            &scrolled_img,
            &sample_obs(0.6, false, true, false),
            &sample_meta(false),
        );
        // Unparsed modal frame (e.g. confirmation dialog) must NOT be saved as breakdown screenshot
        buf.observe(
            &bd_raw_img,
            &sample_obs(0.0, false, true, false),
            &sample_meta(true),
        );
        assert!(buf.breakdown_crop.is_none());
        // Parsed breakdown frame MUST be saved
        buf.observe(
            &bd_parsed_img,
            &sample_obs(0.0, false, true, true),
            &sample_meta(true),
        );

        assert_eq!(
            buf.main_crop.as_ref().unwrap().get_pixel(0, 0),
            &Rgb([10, 200, 10])
        );
        assert_eq!(
            buf.breakdown_crop.as_ref().unwrap().get_pixel(0, 0),
            &Rgb([10, 10, 250])
        );
    }

    #[test]
    fn test_save_and_clear_respects_enabled_and_lists_result_first() {
        let root = std::env::temp_dir().join(format!("ae_ss_{}", uuid::Uuid::new_v4()));
        let img = RgbImage::from_pixel(16, 12, Rgb([20, 40, 60]));
        let m = sample_match("01TESTMATCH000000000000001");

        // Disabled: must create zero files and no screenshots/ directory
        let mut buf = ResultScreenshotBuffer::default();
        buf.observe(
            &img,
            &sample_obs(0.0, false, true, false),
            &sample_meta(false),
        );
        buf.observe(
            &img,
            &sample_obs(0.0, false, true, true),
            &sample_meta(true),
        );
        let saved_off = buf.save_and_clear(&root, &m, false).unwrap();
        assert!(saved_off.is_empty());
        assert!(!root.join("screenshots").exists());

        // Enabled: saves both _result.png and _breakdown.png and lists _result.png first
        buf.observe(
            &img,
            &sample_obs(0.0, false, true, false),
            &sample_meta(false),
        );
        buf.observe(
            &img,
            &sample_obs(0.0, false, true, true),
            &sample_meta(true),
        );
        let saved_on = buf.save_and_clear(&root, &m, true).unwrap();
        assert_eq!(saved_on.len(), 2);

        let listed = list_match_screenshots_in_dir(&root.join("screenshots"), &m.match_id);
        assert_eq!(listed.len(), 2);
        assert!(listed[0].ends_with("_result.png"));
        assert!(listed[1].ends_with("_breakdown.png"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_list_screenshot_map_groups_and_sorts_by_match_id() {
        let root = std::env::temp_dir().join(format!("ae_ss_map_{}", uuid::Uuid::new_v4()));
        let dir = root.join("screenshots");
        fs::create_dir_all(&dir).unwrap();
        for name in [
            "20261227_100000_triumph_match_01-abc_breakdown.png",
            "20261227_100000_triumph_match_01-abc_result.png",
            "20261227_101500_secure_01ULID000000000000000001_result.png",
            "invalid_name.png",
            "20261227_101500_secure_bad.txt",
        ] {
            fs::write(dir.join(name), b"png").unwrap();
        }
        let map = list_screenshot_map_in_dir(&dir);
        assert_eq!(map.len(), 2);
        let m1 = map.get("match_01-abc").unwrap();
        assert_eq!(m1.len(), 2);
        assert!(m1[0].ends_with("_result.png"));
        assert!(m1[1].ends_with("_breakdown.png"));
        let m2 = map.get("01ULID000000000000000001").unwrap();
        assert_eq!(m2.len(), 1);
        assert!(m2[0].ends_with("_result.png"));
        let _ = fs::remove_dir_all(&root);
    }
}
