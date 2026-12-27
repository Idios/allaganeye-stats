use crate::model::UiTheme;
use image::{GrayImage, Luma, RgbImage};

/// Automatically classify the FF14 UI theme of a panel/modal region from border/margin pixels.
pub fn detect_ui_theme(panel: &RgbImage) -> UiTheme {
    let (w, h) = panel.dimensions();
    if w == 0 || h == 0 {
        return UiTheme::Dark;
    }

    let mut lumas = Vec::new();
    let mut r_sum: u64 = 0;
    let mut b_sum: u64 = 0;
    let mut count: u64 = 0;

    // Sample margin strips (top/bottom/left/right 12% bands) where background dominates over text
    let mx = (w / 8).max(1);
    let my = (h / 8).max(1);
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            if x < mx || x >= w.saturating_sub(mx) || y < my || y >= h.saturating_sub(my) {
                let p = panel.get_pixel(x, y);
                let l = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
                lumas.push(l);
                r_sum += p[0] as u64;
                b_sum += p[2] as u64;
                count += 1;
            }
        }
    }
    if lumas.is_empty() || count == 0 {
        return UiTheme::Dark;
    }
    lumas.sort_unstable();
    let median_luma = lumas[lumas.len() / 2];
    let avg_r = (r_sum / count) as i32;
    let avg_b = (b_sum / count) as i32;

    if median_luma >= 110 {
        UiTheme::Light
    } else if avg_b > avg_r + 18 {
        UiTheme::ClearBlue
    } else if avg_b > avg_r + 6 {
        UiTheme::Classic
    } else {
        UiTheme::Dark
    }
}

/// Normalize any of the 4 FF14 UI themes (including semi-transparent backgrounds)
/// into a unified dark-ink-on-light-background grayscale image with local contrast stretching.
pub fn normalize_panel_to_dark_on_light(panel: &RgbImage) -> (UiTheme, GrayImage) {
    let theme = detect_ui_theme(panel);
    let invert = matches!(theme, UiTheme::Dark | UiTheme::Classic | UiTheme::ClearBlue);
    let (w, h) = panel.dimensions();
    let mut raw = Vec::with_capacity((w * h) as usize);

    for p in panel.pixels() {
        let l = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
        let v = if invert { 255u8.saturating_sub(l) } else { l };
        raw.push(v);
    }

    // Stretch contrast between 2nd and 95th percentile to suppress transparency washout
    let mut sorted = raw.clone();
    sorted.sort_unstable();
    let lo = sorted.get((sorted.len() * 2) / 100).copied().unwrap_or(0) as f32;
    let hi = sorted
        .get((sorted.len() * 95) / 100)
        .copied()
        .unwrap_or(255) as f32;
    let span = (hi - lo).max(24.0);

    let mut out = GrayImage::new(w, h);
    for (idx, v) in raw.into_iter().enumerate() {
        let norm = (((v as f32 - lo) / span).clamp(0.0, 1.0) * 255.0).round() as u8;
        let x = (idx as u32) % w;
        let y = (idx as u32) / w;
        out.put_pixel(x, y, Luma([norm]));
    }
    (theme, out)
}
