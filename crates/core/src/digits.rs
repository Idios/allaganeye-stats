use crate::layout::Rect;
use image::GrayImage;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrWord {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Pure-Rust fixed-font digit & symbol recognizer using bilinear normalized NCC.
#[derive(Debug, Clone)]
pub struct DigitRecognizer {
    templates: Vec<(char, Vec<f32>)>,
}

impl DigitRecognizer {
    pub const TW: u32 = 12;
    pub const TH: u32 = 16;

    pub fn new(templates: Vec<(char, Vec<f32>)>) -> Self {
        Self { templates }
    }

    /// Built-in FF14 parchment fixed-font digit (`0-9`) and colon (`:`) recognizer.
    pub fn builtin() -> Self {
        let templates = crate::digit_templates::BUILTIN_DIGIT_TEMPLATES
            .iter()
            .map(|(ch, arr)| (*ch, arr.to_vec()))
            .collect();
        Self { templates }
    }

    pub fn is_empty(&self) -> bool {
        self.templates.is_empty()
    }

    /// Extract a bilinearly resampled, zero-mean, unit-norm 12x16 glyph vector (dark ink = positive).
    pub fn extract_glyph_vec(gray: &GrayImage, rect: Rect) -> Vec<f32> {
        let (iw, ih) = gray.dimensions();
        let mut vec = vec![0.0f32; (Self::TW * Self::TH) as usize];
        let gw = rect.w.max(1) as f32;
        let gh = rect.h.max(1) as f32;

        for ty in 0..Self::TH {
            let sy = rect.y as f32 + (ty as f32 + 0.5) * gh / (Self::TH as f32) - 0.5;
            let y0 = sy.floor().clamp(0.0, (ih - 1) as f32) as u32;
            let y1 = (y0 + 1).min(ih - 1);
            let fy = (sy - y0 as f32).clamp(0.0, 1.0);
            for tx in 0..Self::TW {
                let sx = rect.x as f32 + (tx as f32 + 0.5) * gw / (Self::TW as f32) - 0.5;
                let x0 = sx.floor().clamp(0.0, (iw - 1) as f32) as u32;
                let x1 = (x0 + 1).min(iw - 1);
                let fx = (sx - x0 as f32).clamp(0.0, 1.0);

                let p00 = gray.get_pixel(x0, y0)[0] as f32;
                let p10 = gray.get_pixel(x1, y0)[0] as f32;
                let p01 = gray.get_pixel(x0, y1)[0] as f32;
                let p11 = gray.get_pixel(x1, y1)[0] as f32;
                let top = p00 * (1.0 - fx) + p10 * fx;
                let bot = p01 * (1.0 - fx) + p11 * fx;
                let luma = top * (1.0 - fy) + bot * fy;
                vec[(ty * Self::TW + tx) as usize] = 255.0 - luma;
            }
        }

        let mean = vec.iter().sum::<f32>() / vec.len() as f32;
        let mut norm2 = 0.0f32;
        for v in &mut vec {
            *v -= mean;
            norm2 += *v * *v;
        }
        let norm = norm2.sqrt().max(1e-6);
        for v in &mut vec {
            *v /= norm;
        }
        vec
    }

    /// Segment individual glyph bounding boxes inside a numeric cell using local 85th-percentile background.
    pub fn segment_glyphs(gray: &GrayImage, cell: Rect) -> Vec<Rect> {
        let (iw, ih) = gray.dimensions();
        let x1 = (cell.x + cell.w).min(iw);
        let y1 = (cell.y + cell.h).min(ih);
        if x1 <= cell.x || y1 <= cell.y {
            return Vec::new();
        }
        let rw = x1 - cell.x;
        let rh = y1 - cell.y;

        let mut vals = Vec::with_capacity((rw * rh) as usize);
        for y in cell.y..y1 {
            for x in cell.x..x1 {
                vals.push(gray.get_pixel(x, y)[0]);
            }
        }
        vals.sort_unstable();
        let bg = vals[(vals.len() * 85) / 100] as i32;
        let thresh = (bg - 42).max(20) as u8;

        let mut col_ink = vec![false; rw as usize];
        for x in 0..rw {
            for y in 0..rh {
                if gray.get_pixel(cell.x + x, cell.y + y)[0] < thresh {
                    col_ink[x as usize] = true;
                    break;
                }
            }
        }

        let mut boxes = Vec::new();
        let mut start: Option<u32> = None;
        for x in 0..=rw {
            let has = x < rw && col_ink[x as usize];
            if has && start.is_none() {
                start = Some(x);
            } else if !has && start.is_some() {
                let sx = start.unwrap();
                let ex = x;
                start = None;
                let gw = ex - sx;
                if gw >= 1 {
                    let mut top = rh;
                    let mut bot = 0;
                    for yy in 0..rh {
                        for xx in sx..ex {
                            if gray.get_pixel(cell.x + xx, cell.y + yy)[0] < thresh {
                                top = top.min(yy);
                                bot = bot.max(yy + 1);
                            }
                        }
                    }
                    if bot > top && (bot - top) >= 4 && (gw >= 2 || (bot - top) >= 5) {
                        let gh = bot - top;
                        if (gw as f32) > (gh as f32) * 1.15 {
                            let pieces = ((gw as f32) / (gh as f32 * 0.72)).round().max(2.0) as u32;
                            let step = gw as f32 / pieces as f32;
                            for p in 0..pieces {
                                let px0 = sx + (p as f32 * step).floor() as u32;
                                let px1 =
                                    sx + (((p + 1) as f32) * step).ceil().min(gw as f32) as u32;
                                if px1 > px0 + 1 {
                                    boxes.push(Rect {
                                        x: cell.x + px0,
                                        y: cell.y + top,
                                        w: px1 - px0,
                                        h: gh,
                                    });
                                }
                            }
                        } else {
                            boxes.push(Rect {
                                x: cell.x + sx,
                                y: cell.y + top,
                                w: gw,
                                h: gh,
                            });
                        }
                    }
                }
            }
        }
        boxes
    }

    /// Recognize a numeric string in a cell using ±1px shift-tolerant NCC.
    pub fn recognize_cell(&self, gray: &GrayImage, cell: Rect) -> (String, f32) {
        let boxes = Self::segment_glyphs(gray, cell);
        if boxes.is_empty() || self.templates.is_empty() {
            return (String::new(), 0.0);
        }
        let (iw, ih) = gray.dimensions();
        let mut out = String::with_capacity(boxes.len());
        let mut min_conf = 1.0f32;

        for b in boxes {
            let mut best_ch = '?';
            let mut best_score = -1.0f32;
            for dx in [-1i32, 0, 1] {
                for dy in [-1i32, 0, 1] {
                    let nx = (b.x as i32 + dx).clamp(0, iw.saturating_sub(b.w) as i32) as u32;
                    let ny = (b.y as i32 + dy).clamp(0, ih.saturating_sub(b.h) as i32) as u32;
                    let v = Self::extract_glyph_vec(
                        gray,
                        Rect {
                            x: nx,
                            y: ny,
                            w: b.w,
                            h: b.h,
                        },
                    );
                    for (ch, tv) in &self.templates {
                        let s: f32 = v.iter().zip(tv.iter()).map(|(a, b)| a * b).sum();
                        if s > best_score {
                            best_score = s;
                            best_ch = *ch;
                        }
                    }
                }
            }
            out.push(best_ch);
            min_conf = min_conf.min(best_score);
        }
        (out, min_conf.max(0.0))
    }

    /// Build averaged multi-sample templates from labeled `(char, gray, rect)` pairs.
    pub fn train_from_samples(samples: &[(char, &GrayImage, Rect)]) -> Self {
        let mut grouped: std::collections::BTreeMap<char, Vec<Vec<f32>>> =
            std::collections::BTreeMap::new();
        for &(ch, img, rect) in samples {
            grouped
                .entry(ch)
                .or_default()
                .push(Self::extract_glyph_vec(img, rect));
        }
        let mut templates = Vec::new();
        for (ch, vecs) in grouped {
            let len = (Self::TW * Self::TH) as usize;
            let mut avg = vec![0.0f32; len];
            for v in &vecs {
                for (a, &b) in avg.iter_mut().zip(v.iter()) {
                    *a += b;
                }
            }
            let mean = avg.iter().sum::<f32>() / len as f32;
            let mut norm2 = 0.0f32;
            for a in &mut avg {
                *a -= mean;
                norm2 += *a * *a;
            }
            let norm = norm2.sqrt().max(1e-6);
            for a in &mut avg {
                *a /= norm;
            }
            templates.push((ch, avg));
        }
        Self { templates }
    }
}

/// Parse `MM:SS` or `M:SS` elapsed / hold time strings (tolerates OCR spaces around `:`).
pub fn parse_mm_ss(raw: &str) -> Option<u32> {
    let compact: String = raw
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == ':')
        .collect();
    let (m_str, s_str) = compact.split_once(':')?;
    let mins: u32 = m_str.parse().ok()?;
    let secs: u32 = s_str.parse().ok()?;
    if secs >= 60 {
        return None;
    }
    Some(mins * 60 + secs)
}

/// Parse `SCORE/MAX` score card strings (e.g. `1384/1400`, tolerates OCR spaces around `/`).
pub fn parse_score_ratio(raw: &str) -> Option<(u32, u32)> {
    let compact: String = raw
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '/')
        .collect();
    let (a, b) = compact.split_once('/')?;
    let score: u32 = a.parse().ok()?;
    let max: u32 = b.parse().ok()?;
    if max == 0 || score > max {
        return None;
    }
    Some((score, max))
}
