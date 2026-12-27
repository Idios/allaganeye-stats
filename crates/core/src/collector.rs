use crate::digits::OcrWord;
use crate::icons::normalize_home_world;
use crate::model::{
    generate_ulid, AllianceLetter, CollectionMode, FinalizedMatch, GrandCompany, JobId,
    MatchWarning, ParticipantStats, RuleId, TeamBreakdown, TeamScore, ValidationStatus,
    WarningCode,
};
use crate::verifier::{compute_match_fingerprint, verify_match};
use chrono::{DateTime, Utc};
use image::GrayImage;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// OS-independent text OCR abstraction (implemented by WinRT `Windows.Media.Ocr (ja)` in `crates/capture`).
pub trait TextOcrProvider: Send + Sync {
    fn recognize_words(&self, gray: &GrayImage) -> Result<Vec<OcrWord>, String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterTab {
    All,
    Maelstrom,
    Adder,
    Flames,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScrollState {
    pub tab: FilterTab,
    pub sort_signature: u32,
    pub position: f32,
    pub thumb_ratio: f32,
}

/// A single row observed in a result frame.
/// Character name and home world exist ONLY inside live collection frames and are NEVER persisted for other players.
#[derive(Debug, Clone, PartialEq)]
pub struct ObservedRow {
    pub is_pinned_self_row: bool,
    pub character_name: String,
    pub home_world: String,
    pub gc: GrandCompany,
    pub alliance: Option<AllianceLetter>,
    pub job_id: JobId,
    pub kills: u32,
    pub deaths: u32,
    pub assists: u32,
    pub damage_to_players: u64,
    pub damage_to_objects: Option<u64>,
    pub damage_taken: u64,
    pub healing: u64,
    pub occupations: Option<u32>,
    pub hold_time_sec: Option<u32>,
    pub confidence: f32,
    pub occluded: bool,
}

#[derive(Debug, Clone)]
pub struct FrameObservation {
    pub rule_id: RuleId,
    pub own_gc: GrandCompany,
    pub duration_sec: Option<u32>,
    pub team_cards: Vec<TeamScore>,
    pub team_breakdowns: Option<HashMap<GrandCompany, TeamBreakdown>>,
    pub scroll: Option<ScrollState>,
    pub rows: Vec<ObservedRow>,
}

/// Private in-memory deduplication key. Dropped on `MatchCollector::finalize()`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct PlayerRowKey {
    normalized_name: String,
    home_world: String,
}

fn canonical_key_pair(a: &PlayerRowKey, b: &PlayerRowKey) -> (PlayerRowKey, PlayerRowKey) {
    if a <= b {
        (a.clone(), b.clone())
    } else {
        (b.clone(), a.clone())
    }
}

#[derive(Debug)]
struct WeightedVotes<T: Eq + std::hash::Hash + Copy> {
    scores: HashMap<T, f32>,
}

impl<T: Eq + std::hash::Hash + Copy> Default for WeightedVotes<T> {
    fn default() -> Self {
        Self {
            scores: HashMap::new(),
        }
    }
}

impl<T: Eq + std::hash::Hash + Copy> WeightedVotes<T> {
    fn add(&mut self, value: T, weight: f32) {
        if weight > 0.0 {
            *self.scores.entry(value).or_insert(0.0) += weight;
        }
    }

    fn winner(&self) -> Option<T> {
        self.scores
            .iter()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(&k, _)| k)
    }

    fn merge_from(&mut self, other: Self) {
        for (value, weight) in other.scores {
            self.add(value, weight);
        }
    }
}

type StatSignature = (GrandCompany, u32, u32, u32, u64, Option<u64>, u64, u64);

#[allow(clippy::too_many_arguments)]
fn make_stat_signature(
    gc: GrandCompany,
    kills: u32,
    deaths: u32,
    assists: u32,
    damage_to_players: u64,
    damage_to_objects: Option<u64>,
    damage_taken: u64,
    healing: u64,
) -> Option<StatSignature> {
    // Require at least 2 non-zero major volume stats so all-zero AFK players are never merged.
    let nonzero_major = usize::from(damage_to_players > 0)
        + usize::from(damage_taken > 0)
        + usize::from(healing > 0);
    if nonzero_major < 2 {
        return None;
    }
    Some((
        gc,
        kills,
        deaths,
        assists,
        damage_to_players,
        damage_to_objects,
        damage_taken,
        healing,
    ))
}

#[derive(Debug, Default)]
struct RowAccumulator {
    is_self: bool,
    gc: WeightedVotes<GrandCompany>,
    alliance: WeightedVotes<AllianceLetter>,
    job_id: WeightedVotes<JobId>,
    kills: WeightedVotes<u32>,
    deaths: WeightedVotes<u32>,
    assists: WeightedVotes<u32>,
    damage_to_players: WeightedVotes<u64>,
    damage_to_objects: WeightedVotes<u64>,
    damage_taken: WeightedVotes<u64>,
    healing: WeightedVotes<u64>,
    occupations: WeightedVotes<u32>,
    hold_time_sec: WeightedVotes<u32>,
    observed_identities: HashSet<(GrandCompany, JobId)>,
    max_confidence: f32,
}

impl RowAccumulator {
    fn winning_stat_signature(&self, rule_has_obj: bool) -> Option<StatSignature> {
        let gc = self.gc.winner()?;
        let kills = self.kills.winner()?;
        let deaths = self.deaths.winner()?;
        let assists = self.assists.winner()?;
        let dmg_p = self.damage_to_players.winner()?;
        let dmg_o = if rule_has_obj {
            self.damage_to_objects.winner()
        } else {
            None
        };
        let dmg_t = self.damage_taken.winner()?;
        let heal = self.healing.winner()?;
        make_stat_signature(gc, kills, deaths, assists, dmg_p, dmg_o, dmg_t, heal)
    }

    fn merge_from(&mut self, other: Self) {
        self.is_self |= other.is_self;
        self.max_confidence = self.max_confidence.max(other.max_confidence);
        self.gc.merge_from(other.gc);
        self.alliance.merge_from(other.alliance);
        self.job_id.merge_from(other.job_id);
        self.kills.merge_from(other.kills);
        self.deaths.merge_from(other.deaths);
        self.assists.merge_from(other.assists);
        self.damage_to_players.merge_from(other.damage_to_players);
        self.damage_to_objects.merge_from(other.damage_to_objects);
        self.damage_taken.merge_from(other.damage_taken);
        self.healing.merge_from(other.healing);
        self.occupations.merge_from(other.occupations);
        self.hold_time_sec.merge_from(other.hold_time_sec);
        self.observed_identities.extend(other.observed_identities);
    }
}

#[derive(Debug, Default)]
struct TabScrollTracker {
    top_reached: bool,
    bottom_reached: bool,
    gap_detected: bool,
    initial_pos: Option<f32>,
    moved_frames: u32,
    last_sort_sig: Option<u32>,
    last_keys: HashSet<PlayerRowKey>,
    last_pos: Option<f32>,
    frames_seen: u32,
}

/// In-memory order-independent match collector.
/// Consumed by value in `finalize()` so other players' names/worlds cannot survive beyond collection.
pub struct MatchCollector {
    match_id: String,
    rule_id: RuleId,
    own_gc: GrandCompany,
    rule_votes: WeightedVotes<RuleId>,
    own_gc_votes: WeightedVotes<GrandCompany>,
    started_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
    patch_version: Option<String>,
    duration_votes: WeightedVotes<u32>,
    team_card_votes: HashMap<GrandCompany, WeightedVotes<(u32, u32)>>,
    team_breakdowns: HashMap<GrandCompany, TeamBreakdown>,
    self_key: Option<PlayerRowKey>,
    rows: HashMap<PlayerRowKey, RowAccumulator>,
    co_occurred_pairs: HashSet<(PlayerRowKey, PlayerRowKey)>,
    scroll_trackers: HashMap<FilterTab, TabScrollTracker>,
    saw_full_activity: bool,
    name_collision_risk: bool,
}

fn normalize_name(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn looks_abbreviated(name: &str) -> bool {
    name.contains('.')
}

fn breakdown_is_consistent(bd: &TeamBreakdown) -> bool {
    bd.pts_occupation + bd.pts_kills + bd.pts_objectives.unwrap_or(0) + bd.pts_ko_loss
        == bd.breakdown_total
}

impl MatchCollector {
    pub fn new(
        rule_id: RuleId,
        own_gc: GrandCompany,
        started_at: Option<DateTime<Utc>>,
        ended_at: Option<DateTime<Utc>>,
        patch_version: Option<String>,
    ) -> Self {
        Self {
            match_id: generate_ulid(),
            rule_id,
            own_gc,
            rule_votes: WeightedVotes::default(),
            own_gc_votes: WeightedVotes::default(),
            started_at,
            ended_at,
            patch_version,
            duration_votes: WeightedVotes::default(),
            team_card_votes: HashMap::new(),
            team_breakdowns: HashMap::new(),
            self_key: None,
            rows: HashMap::new(),
            co_occurred_pairs: HashSet::new(),
            scroll_trackers: HashMap::new(),
            saw_full_activity: false,
            name_collision_risk: false,
        }
    }

    pub fn match_id(&self) -> &str {
        &self.match_id
    }

    pub fn unique_participant_count(&self) -> usize {
        self.rows.len()
    }

    pub fn has_full_activity(&self) -> bool {
        self.saw_full_activity
    }

    pub fn observe_frame(&mut self, obs: FrameObservation) {
        let rule_w = if obs.team_cards.len() >= 2 { 3.0 } else { 1.0 };
        self.rule_votes.add(obs.rule_id, rule_w);
        let gc_w = if obs
            .rows
            .iter()
            .any(|r| r.is_pinned_self_row && !r.occluded && r.confidence >= 0.55)
        {
            3.0
        } else {
            1.0
        };
        self.own_gc_votes.add(obs.own_gc, gc_w);

        if let Some(dur) = obs.duration_sec {
            self.duration_votes.add(dur, 1.0);
        }

        let any_existing_nonzero = self
            .team_card_votes
            .values()
            .any(|wv| wv.scores.keys().any(|&(s, _)| s > 0));
        let batch_any_nonzero = obs.team_cards.iter().any(|c| c.score > 0);
        if !any_existing_nonzero || batch_any_nonzero {
            for card in obs.team_cards {
                if card.score_max > 0 && card.score <= card.score_max {
                    self.team_card_votes
                        .entry(card.gc)
                        .or_default()
                        .add((card.score, card.score_max), 1.0);
                }
            }
        }
        let has_breakdown_this_frame = obs.team_breakdowns.as_ref().is_some_and(|b| !b.is_empty());
        if let Some(breakdowns) = obs.team_breakdowns {
            if !breakdowns.is_empty() {
                self.saw_full_activity = true;
            }
            for (gc, bd) in breakdowns {
                let should_insert = match self.team_breakdowns.get(&gc) {
                    None => true,
                    Some(existing) => {
                        breakdown_is_consistent(&bd) || !breakdown_is_consistent(existing)
                    }
                };
                if should_insert {
                    self.team_breakdowns.insert(gc, bd);
                }
            }
        }

        let rule_has_obj = obs.rule_id.has_pvp_object_split();
        let mut scrollable_keys = HashSet::new();
        let mut frame_non_self_keys: HashSet<PlayerRowKey> = HashSet::new();
        for row in obs.rows {
            if row.occluded || row.confidence < 0.55 {
                continue;
            }
            let norm_name = normalize_name(&row.character_name);
            let norm_world = normalize_home_world(&row.home_world);
            if norm_name.is_empty() || norm_world.is_empty() {
                continue;
            }
            let key = PlayerRowKey {
                normalized_name: norm_name.clone(),
                home_world: norm_world,
            };
            let row_sig = make_stat_signature(
                row.gc,
                row.kills,
                row.deaths,
                row.assists,
                row.damage_to_players,
                if rule_has_obj {
                    row.damage_to_objects
                } else {
                    None
                },
                row.damage_taken,
                row.healing,
            );

            // Guarantee a single `is_self` row even when OCR flickers 1 char, and merge OCR name
            // flicker on non-self rows when the exact multi-metric stat signature matches.
            let resolved_key = if row.is_pinned_self_row {
                if let Some(ref existing) = self.self_key {
                    existing.clone()
                } else {
                    let promoted = row_sig.and_then(|sig| {
                        self.rows
                            .iter()
                            .find(|(_, acc)| acc.winning_stat_signature(rule_has_obj) == Some(sig))
                            .map(|(k, _)| k.clone())
                    });
                    let target = promoted.unwrap_or(key);
                    self.self_key = Some(target.clone());
                    target
                }
            } else if self.rows.contains_key(&key) {
                key
            } else if let Some(sig) = row_sig {
                self.rows
                    .iter()
                    .find(|(k, acc)| {
                        !frame_non_self_keys.contains(*k)
                            && acc.winning_stat_signature(rule_has_obj) == Some(sig)
                    })
                    .map(|(k, _)| k.clone())
                    .unwrap_or(key)
            } else {
                key
            };

            if !row.is_pinned_self_row {
                frame_non_self_keys.insert(resolved_key.clone());
                scrollable_keys.insert(resolved_key.clone());
            }

            let acc = self.rows.entry(resolved_key).or_default();
            if row.is_pinned_self_row {
                acc.is_self = true;
            }
            let w = row.confidence;
            acc.max_confidence = acc.max_confidence.max(w);
            acc.gc.add(row.gc, w);
            if let Some(al) = row.alliance {
                acc.alliance.add(al, w);
            }
            if row.job_id != JobId::Unknown {
                acc.job_id.add(row.job_id, w);
                acc.observed_identities.insert((row.gc, row.job_id));
                if looks_abbreviated(&norm_name) && acc.observed_identities.len() > 1 {
                    self.name_collision_risk = true;
                }
            }
            acc.kills.add(row.kills, w);
            acc.deaths.add(row.deaths, w);
            acc.assists.add(row.assists, w);
            acc.damage_to_players.add(row.damage_to_players, w);
            if let Some(obj) = row.damage_to_objects {
                acc.damage_to_objects.add(obj, w);
            }
            acc.damage_taken.add(row.damage_taken, w);
            acc.healing.add(row.healing, w);
            if let Some(occ) = row.occupations {
                acc.occupations.add(occ, w);
            }
            if let Some(hold) = row.hold_time_sec {
                acc.hold_time_sec.add(hold, w);
            }
        }

        let frame_keys_vec: Vec<&PlayerRowKey> = frame_non_self_keys.iter().collect();
        for i in 0..frame_keys_vec.len() {
            for j in (i + 1)..frame_keys_vec.len() {
                self.co_occurred_pairs
                    .insert(canonical_key_pair(frame_keys_vec[i], frame_keys_vec[j]));
            }
        }

        if let Some(scroll) = obs.scroll {
            let tracker = self.scroll_trackers.entry(scroll.tab).or_default();
            tracker.frames_seen += 1;
            let frame_occluded_by_modal = (has_breakdown_this_frame && scrollable_keys.len() < 7)
                || (scrollable_keys.len() < 4 && tracker.last_keys.len() >= 6);
            if scroll.thumb_ratio >= 0.95 {
                tracker.top_reached = true;
                tracker.bottom_reached = true;
            } else if scroll.thumb_ratio < 0.90 {
                if scroll.position <= 0.03 {
                    tracker.top_reached = true;
                }
                if scroll.position >= 0.97 {
                    tracker.bottom_reached = true;
                }
                let init_pos = *tracker.initial_pos.get_or_insert(scroll.position);
                let dist_from_init = (scroll.position - init_pos).abs();
                if dist_from_init >= 0.08 {
                    tracker.moved_frames += 1;
                }
                if let Some(prev_pos) = tracker.last_pos {
                    let step_delta = (scroll.position - prev_pos).abs();
                    if (dist_from_init >= 0.08 && tracker.moved_frames >= 2)
                        || dist_from_init >= 0.25
                    {
                        self.saw_full_activity = true;
                    }
                    // Adjacent frame overlap check only on real scroll movement within the same sort order
                    // and never across modal-occluded frames where middle rows are hidden.
                    if !frame_occluded_by_modal
                        && step_delta >= 0.08
                        && tracker.last_sort_sig == Some(scroll.sort_signature)
                        && !tracker.last_keys.is_empty()
                        && !scrollable_keys.is_empty()
                    {
                        let overlap = tracker.last_keys.intersection(&scrollable_keys).count();
                        if overlap == 0 {
                            tracker.gap_detected = true;
                        }
                    }
                }
            }
            if !frame_occluded_by_modal && !scrollable_keys.is_empty() {
                tracker.last_keys = scrollable_keys;
                tracker.last_pos = Some(scroll.position);
                tracker.last_sort_sig = Some(scroll.sort_signature);
            }
        }
    }

    fn evaluate_scroll_continuity(&self) -> Vec<MatchWarning> {
        let mut warnings = Vec::new();
        if let Some(all_tr) = self.scroll_trackers.get(&FilterTab::All) {
            if all_tr.frames_seen > 0 {
                if !all_tr.top_reached {
                    warnings.push(MatchWarning {
                        code: WarningCode::ScrollTopMissing,
                        detail: "スクロール先頭（0%）が未観測です".to_string(),
                    });
                }
                if !all_tr.bottom_reached {
                    warnings.push(MatchWarning {
                        code: WarningCode::ScrollBottomMissing,
                        detail: "スクロール末尾（100%）に到達する前にリザルトが閉じられました"
                            .to_string(),
                    });
                }
                if all_tr.gap_detected {
                    warnings.push(MatchWarning {
                        code: WarningCode::ScrollGapDetected,
                        detail: "高速スクロールによりフレーム間の重複行が途切れました（行飛びの可能性あり）"
                            .to_string(),
                    });
                }
                return warnings;
            }
        }

        // Fallback: 3GC individual tabs mode
        let gc_tabs = [FilterTab::Maelstrom, FilterTab::Adder, FilterTab::Flames];
        let mut all_tabs_complete = true;
        let mut any_gap = false;
        for tab in gc_tabs {
            match self.scroll_trackers.get(&tab) {
                Some(tr) if tr.top_reached && tr.bottom_reached => {
                    if tr.gap_detected {
                        any_gap = true;
                    }
                }
                _ => {
                    all_tabs_complete = false;
                }
            }
        }
        if !all_tabs_complete {
            warnings.push(MatchWarning {
                code: WarningCode::ScrollBottomMissing,
                detail: "3GC個別タブのいずれかで先頭〜末尾のスクロールが完了していません"
                    .to_string(),
            });
        }
        if any_gap {
            warnings.push(MatchWarning {
                code: WarningCode::ScrollGapDetected,
                detail: "3GC個別タブのスクロール中に重複行の途切れを検知しました".to_string(),
            });
        }
        warnings
    }

    /// Consume the collector, drop ALL other players' names/worlds, verify continuity & math,
    /// and produce a finalized anonymized match record.
    pub fn finalize(self) -> FinalizedMatch {
        let collection_mode = if self.saw_full_activity {
            CollectionMode::Full
        } else {
            CollectionMode::Lite
        };

        let mut warnings = Vec::new();
        if self.name_collision_risk {
            warnings.push(MatchWarning {
                code: WarningCode::NameCollisionRisk,
                detail: "短縮キャラクター名による同ワールド内重複の可能性を検知しました"
                    .to_string(),
            });
        }
        if collection_mode == CollectionMode::Full {
            warnings.extend(self.evaluate_scroll_continuity());
        }

        // Preserve optional self metadata ONLY for local privacy-maskable display (NEVER uploaded)
        let (self_character_name, self_home_world) = self
            .self_key
            .as_ref()
            .map(|k| (Some(k.normalized_name.clone()), Some(k.home_world.clone())))
            .unwrap_or((None, None));

        let rule_id = self.rule_votes.winner().unwrap_or(self.rule_id);
        let own_gc = self.own_gc_votes.winner().unwrap_or(self.own_gc);

        // Build teams in fixed GC order from majority-voted valid cards and recompute ranks.
        let mut teams = Vec::with_capacity(3);
        for gc in GrandCompany::ALL {
            let (score, score_max) = self
                .team_card_votes
                .get(&gc)
                .and_then(|wv| wv.winner())
                .unwrap_or((0, rule_id.score_max()));
            teams.push(TeamScore {
                gc,
                rank: 3,
                score,
                score_max,
                breakdown: self.team_breakdowns.get(&gc).cloned(),
            });
        }
        let mut order: Vec<usize> = (0..3).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(teams[i].score));
        for pos in 0..3 {
            let idx = order[pos];
            if pos > 0 && teams[idx].score == teams[order[pos - 1]].score {
                teams[idx].rank = teams[order[pos - 1]].rank;
            } else {
                teams[idx].rank = (pos + 1) as u8;
            }
        }

        let own_rank = teams
            .iter()
            .find(|t| t.gc == own_gc)
            .map(|t| t.rank)
            .unwrap_or(3);
        let is_draw = {
            let s0 = teams[0].score;
            let s1 = teams[1].score;
            let s2 = teams[2].score;
            s0 == s1 || s1 == s2 || s0 == s2
        };

        // Post-majority-vote consolidation: merge non-co-occurring keys whose finalized
        // multi-metric stat signatures match identically (e.g. first-frame 1-digit glitch + name flicker),
        // then drop ALL other players' PlayerRowKeys.
        let rule_has_obj = rule_id.has_pvp_object_split();
        let co_occurred = self.co_occurred_pairs;
        let mut rows_vec: Vec<(PlayerRowKey, RowAccumulator)> = self.rows.into_iter().collect();
        rows_vec.sort_by(|a, b| a.0.cmp(&b.0));

        let mut consolidated: Vec<(Vec<PlayerRowKey>, RowAccumulator)> = Vec::new();
        for (key, acc) in rows_vec {
            let sig = acc.winning_stat_signature(rule_has_obj);
            let target = sig.and_then(|s| {
                consolidated.iter_mut().find(|(ekeys, eacc)| {
                    if eacc.winning_stat_signature(rule_has_obj) != Some(s) {
                        return false;
                    }
                    if ekeys
                        .iter()
                        .any(|ek| co_occurred.contains(&canonical_key_pair(ek, &key)))
                    {
                        return false;
                    }
                    let occ_ok = match (eacc.occupations.winner(), acc.occupations.winner()) {
                        (Some(a), Some(b)) => a == b,
                        _ => true,
                    };
                    let hold_ok = match (eacc.hold_time_sec.winner(), acc.hold_time_sec.winner()) {
                        (Some(a), Some(b)) => a == b,
                        _ => true,
                    };
                    occ_ok && hold_ok
                })
            });
            if let Some((ekeys, eacc)) = target {
                eacc.merge_from(acc);
                ekeys.push(key);
            } else {
                consolidated.push((vec![key], acc));
            }
        }

        // Convert rows into anonymized ParticipantStats (DROP ALL other players' PlayerRowKey!)
        let mut participants: Vec<ParticipantStats> = Vec::new();
        for (_keys, acc) in consolidated {
            if collection_mode == CollectionMode::Lite && !acc.is_self {
                continue;
            }
            let damage_to_players = acc.damage_to_players.winner().unwrap_or(0);
            let damage_to_objects = if rule_id.has_pvp_object_split() {
                acc.damage_to_objects.winner()
            } else {
                None
            };
            participants.push(ParticipantStats {
                participant_idx: 0,
                is_self: acc.is_self,
                gc: acc.gc.winner().unwrap_or(own_gc),
                alliance: acc.alliance.winner(),
                job_id: acc.job_id.winner().unwrap_or(JobId::Unknown),
                kills: acc.kills.winner().unwrap_or(0),
                deaths: acc.deaths.winner().unwrap_or(0),
                assists: acc.assists.winner().unwrap_or(0),
                damage_to_players,
                damage_to_objects,
                damage_taken: acc.damage_taken.winner().unwrap_or(0),
                healing: acc.healing.winner().unwrap_or(0),
                occupations: if rule_id.has_occupations() {
                    acc.occupations.winner()
                } else {
                    None
                },
                hold_time_sec: if rule_id.has_hold_time() {
                    acc.hold_time_sec.winner()
                } else {
                    None
                },
            });
        }

        // Deterministic sort (eliminates original alphabetical order before assigning participant_idx)
        participants.sort_by_key(|p| {
            (
                !p.is_self,
                p.gc,
                p.job_id,
                std::cmp::Reverse(p.damage_to_players),
                std::cmp::Reverse(p.kills),
                p.deaths,
                p.assists,
            )
        });
        for (i, p) in participants.iter_mut().enumerate() {
            p.participant_idx = i as u32;
        }

        // Determine duration_sec: prefer result screen `経過時間`, fallback to scorebar delta, else None
        let duration_sec =
            self.duration_votes
                .winner()
                .or_else(|| match (self.started_at, self.ended_at) {
                    (Some(s), Some(e)) if e > s => Some((e - s).num_seconds() as u32),
                    _ => None,
                });

        let mut finalized = FinalizedMatch {
            match_id: self.match_id,
            recorded_at: Utc::now(),
            started_at: self.started_at,
            ended_at: self.ended_at,
            duration_sec,
            patch_version: self.patch_version,
            rule_id,
            map_id: rule_id.map_id().to_string(),
            collection_mode,
            validation_status: ValidationStatus::LiteOnly,
            own_gc,
            own_rank,
            is_draw,
            teams,
            participants,
            warnings,
            self_character_name,
            self_home_world,
            fingerprint: None,
        };

        if collection_mode == CollectionMode::Full {
            let report = verify_match(&finalized);
            finalized.warnings.extend(report.warnings);
            if finalized.warnings.is_empty() {
                finalized.validation_status = ValidationStatus::Verified;
                finalized.fingerprint = compute_match_fingerprint(&finalized);
            } else {
                finalized.validation_status = ValidationStatus::Warning;
            }
        }

        finalized
    }
}
