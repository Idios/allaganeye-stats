use crate::job_templates::BUILTIN_JOB_ICON_TEMPLATES;
use crate::model::{GrandCompany, JobId};
use image::{imageops::FilterType, RgbImage};

/// Classify Grand Company from the RGB color of the alliance badge (`A`/`B`/`C` box) next to the job icon.
pub fn classify_gc_from_rgb(r: u8, g: u8, b: u8) -> Option<GrandCompany> {
    let (ri, gi, bi) = (r as i32, g as i32, b as i32);
    if ri > 130 && ri - bi > 45 && ri - gi > 25 {
        Some(GrandCompany::Maelstrom)
    } else if ri > 135 && gi > 115 && bi < 105 && (ri + gi) / 2 - bi > 40 {
        Some(GrandCompany::Adder)
    } else if bi > 115 && bi - ri > 30 {
        Some(GrandCompany::Flames)
    } else {
        None
    }
}

/// Center-weighted Normalized Cross-Correlation (NCC) for icon matching (16x16 patches).
/// Outer 2px border is down-weighted to be invariant to UI frame/border styling differences.
pub fn weighted_ncc(a: &[f32], b: &[f32], weights: &[f32]) -> f32 {
    if a.len() != b.len() || a.len() != weights.len() || a.is_empty() {
        return -1.0;
    }
    let wsum: f32 = weights.iter().sum();
    if wsum <= 1e-6 {
        return -1.0;
    }
    let mean_a: f32 = a.iter().zip(weights).map(|(x, w)| x * w).sum::<f32>() / wsum;
    let mean_b: f32 = b.iter().zip(weights).map(|(y, w)| y * w).sum::<f32>() / wsum;

    let mut num = 0.0f32;
    let mut da2 = 0.0f32;
    let mut db2 = 0.0f32;
    for ((&x, &y), &w) in a.iter().zip(b).zip(weights) {
        let dx = x - mean_a;
        let dy = y - mean_b;
        num += w * dx * dy;
        da2 += w * dx * dx;
        db2 += w * dy * dy;
    }
    let denom = (da2 * db2).sqrt();
    if denom <= 1e-6 {
        0.0
    } else {
        (num / denom).clamp(-1.0, 1.0)
    }
}

pub struct IconMatcher {
    templates: Vec<(JobId, Vec<f32>)>,
    weights: Vec<f32>,
}

impl IconMatcher {
    pub const PATCH_SIZE: u32 = 16;

    pub fn new(templates: Vec<(JobId, Vec<f32>)>) -> Self {
        let mut weights = Vec::with_capacity((Self::PATCH_SIZE * Self::PATCH_SIZE * 3) as usize);
        let center = (Self::PATCH_SIZE as f32 - 1.0) * 0.5;
        let sigma2 = 2.0 * 5.2 * 5.2;
        for y in 0..Self::PATCH_SIZE {
            for x in 0..Self::PATCH_SIZE {
                let dx = x as f32 - center;
                let dy = y as f32 - center;
                let w = (-(dx * dx + dy * dy) / sigma2).exp().max(0.15);
                weights.push(w);
                weights.push(w);
                weights.push(w);
            }
        }
        Self { templates, weights }
    }

    pub fn builtin() -> Self {
        let templates = BUILTIN_JOB_ICON_TEMPLATES
            .iter()
            .map(|(job, bytes)| {
                let vec: Vec<f32> = bytes.iter().map(|&b| b as f32 / 255.0).collect();
                (*job, vec)
            })
            .collect();
        Self::new(templates)
    }

    pub fn patch_to_vec(patch: &RgbImage) -> Vec<f32> {
        let resized = image::imageops::resize(
            patch,
            Self::PATCH_SIZE,
            Self::PATCH_SIZE,
            FilterType::Triangle,
        );
        resized
            .pixels()
            .flat_map(|p| {
                [
                    p[0] as f32 / 255.0,
                    p[1] as f32 / 255.0,
                    p[2] as f32 / 255.0,
                ]
            })
            .collect()
    }

    /// Match a job icon patch against all registered templates.
    /// Returns `(JobId, best_score)` or `(JobId::Unknown, score)` if below threshold/margin.
    pub fn match_job(&self, patch: &RgbImage) -> (JobId, f32) {
        if self.templates.is_empty() {
            return (JobId::Unknown, 0.0);
        }
        let vec = Self::patch_to_vec(patch);
        let mut best_job = JobId::Unknown;
        let mut best_score = -1.0f32;
        let mut second_score = -1.0f32;

        for (job, tmpl) in &self.templates {
            let s = weighted_ncc(&vec, tmpl, &self.weights);
            if s > best_score {
                second_score = best_score;
                best_score = s;
                best_job = *job;
            } else if s > second_score {
                second_score = s;
            }
        }

        if (best_score >= 0.58 && (best_score - second_score) >= 0.04)
            || (best_score >= 0.44 && (best_score - second_score) >= 0.10)
        {
            (best_job, best_score)
        } else {
            (JobId::Unknown, best_score.max(0.0))
        }
    }
}

/// Official FF14 Japanese Data Center Worlds (Elemental / Gaia / Mana / Meteor) + common international worlds.
const KNOWN_WORLDS: &[&str] = &[
    // Elemental
    "Aegis",
    "Atomos",
    "Carbuncle",
    "Garuda",
    "Gungnir",
    "Kujata",
    "Tonberry",
    "Typhon",
    // Gaia
    "Alexander",
    "Bahamut",
    "Durandal",
    "Fenrir",
    "Ifrit",
    "Ridill",
    "Tiamat",
    "Ultima",
    // Mana
    "Anima",
    "Asura",
    "Chocobo",
    "Hades",
    "Ixion",
    "Masamune",
    "Pandaemonium",
    "Titan",
    // Meteor
    "Belias",
    "Mandragora",
    "Ramuh",
    "Shinryu",
    "Unicorn",
    "Valefor",
    "Yojimbo",
    "Zeromus",
];

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

/// Normalize an OCR'd home world name against the official FF14 world dictionary (edit distance <= 1).
pub fn normalize_home_world(raw: &str) -> String {
    let trimmed: String = raw.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    for &w in KNOWN_WORLDS {
        if w.eq_ignore_ascii_case(&lower) {
            return w.to_string();
        }
    }
    let mut best: Option<(&str, usize)> = None;
    for &w in KNOWN_WORLDS {
        let d = levenshtein(&lower, &w.to_ascii_lowercase());
        if d <= 1 && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((w, d));
        }
    }
    best.map(|(w, _)| w.to_string()).unwrap_or(trimmed)
}
