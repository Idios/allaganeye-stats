use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const ULID_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Generate a 26-character Crockford Base32 ULID (`^[0-9A-HJKMNP-TV-Z]{26}$`).
pub fn generate_ulid() -> String {
    let ms = Utc::now().timestamp_millis().max(0) as u64;
    let rand_bytes = *Uuid::new_v4().as_bytes();
    let mut out = [0u8; 26];

    // 48-bit timestamp -> 10 base32 chars (MSB first)
    let mut t = ms;
    for i in (0..10).rev() {
        out[i] = ULID_ALPHABET[(t & 31) as usize];
        t >>= 5;
    }

    // 80-bit randomness (10 bytes) -> 16 base32 chars
    let mut r_hi: u64 = 0;
    for &b in &rand_bytes[0..5] {
        r_hi = (r_hi << 8) | u64::from(b);
    }
    let mut r_lo: u64 = 0;
    for &b in &rand_bytes[5..10] {
        r_lo = (r_lo << 8) | u64::from(b);
    }
    for i in (10..18).rev() {
        out[i] = ULID_ALPHABET[(r_hi & 31) as usize];
        r_hi >>= 5;
    }
    for i in (18..26).rev() {
        out[i] = ULID_ALPHABET[(r_lo & 31) as usize];
        r_lo >>= 5;
    }

    String::from_utf8(out.to_vec()).expect("ASCII ULID")
}

/// Validate a 26-character Crockford Base32 ULID (`^[0-9A-HJKMNP-TV-Z]{26}$`).
pub fn is_valid_ulid(s: &str) -> bool {
    s.len() == 26
        && s.bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'H' | b'J'..=b'K' | b'M'..=b'N' | b'P'..=b'T' | b'V'..=b'Z'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleId {
    Secure,
    Seize,
    Shatter,
    Triumph,
    Naadam,
}

impl RuleId {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Secure => "secure",
            Self::Seize => "seize",
            Self::Shatter => "shatter",
            Self::Triumph => "triumph",
            Self::Naadam => "naadam",
        }
    }

    pub fn map_id(&self) -> &'static str {
        match self {
            Self::Secure => "borderland_ruins",
            Self::Seize => "seal_rock",
            Self::Shatter => "fields_of_glory",
            Self::Triumph => "onsal_hakair",
            Self::Naadam => "worqor_chate",
        }
    }

    pub fn score_max(&self) -> u32 {
        match self {
            Self::Secure => 2400,
            Self::Seize => 700,
            Self::Shatter => 1600,
            Self::Triumph | Self::Naadam => 1400,
        }
    }

    pub fn has_pvp_object_split(&self) -> bool {
        matches!(self, Self::Shatter)
    }

    pub fn has_occupations(&self) -> bool {
        matches!(self, Self::Secure | Self::Seize)
    }

    pub fn has_hold_time(&self) -> bool {
        matches!(self, Self::Naadam)
    }

    pub fn has_object_damage_in_conservation(&self) -> bool {
        matches!(self, Self::Secure | Self::Shatter)
    }

    pub fn from_score_max_and_columns(score_max: u32, column_count: usize) -> Option<Self> {
        match score_max {
            2400 => Some(Self::Secure),
            700 => Some(Self::Seize),
            1600 => Some(Self::Shatter),
            1400 => {
                if column_count <= 9 {
                    Some(Self::Triumph)
                } else {
                    Some(Self::Naadam)
                }
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrandCompany {
    Maelstrom,
    Adder,
    Flames,
}

impl GrandCompany {
    pub const ALL: [GrandCompany; 3] = [Self::Maelstrom, Self::Adder, Self::Flames];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Maelstrom => "maelstrom",
            Self::Adder => "adder",
            Self::Flames => "flames",
        }
    }

    /// Public API team slot (`1` = Maelstrom, `2` = Twin Adder, `3` = Immortal Flames).
    pub fn team_slot(&self) -> u8 {
        match self {
            Self::Maelstrom => 1,
            Self::Adder => 2,
            Self::Flames => 3,
        }
    }

    /// Public API alliance identifier (`maelstrom` / `twin_adder` / `immortal_flames`).
    pub fn alliance_api_str(&self) -> &'static str {
        match self {
            Self::Maelstrom => "maelstrom",
            Self::Adder => "twin_adder",
            Self::Flames => "immortal_flames",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AllianceLetter {
    A,
    B,
    C,
}

impl AllianceLetter {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum JobId {
    PLD,
    WAR,
    DRK,
    GNB,
    WHM,
    SCH,
    AST,
    SGE,
    MNK,
    DRG,
    NIN,
    SAM,
    RPR,
    VPR,
    BRD,
    MCH,
    DNC,
    BLM,
    SMN,
    RDM,
    PCT,
    #[serde(rename = "UNKNOWN")]
    Unknown,
}

impl JobId {
    pub const ALL_JOBS: [JobId; 21] = [
        Self::PLD,
        Self::WAR,
        Self::DRK,
        Self::GNB,
        Self::WHM,
        Self::SCH,
        Self::AST,
        Self::SGE,
        Self::MNK,
        Self::DRG,
        Self::NIN,
        Self::SAM,
        Self::RPR,
        Self::VPR,
        Self::BRD,
        Self::MCH,
        Self::DNC,
        Self::BLM,
        Self::SMN,
        Self::RDM,
        Self::PCT,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PLD => "PLD",
            Self::WAR => "WAR",
            Self::DRK => "DRK",
            Self::GNB => "GNB",
            Self::WHM => "WHM",
            Self::SCH => "SCH",
            Self::AST => "AST",
            Self::SGE => "SGE",
            Self::MNK => "MNK",
            Self::DRG => "DRG",
            Self::NIN => "NIN",
            Self::SAM => "SAM",
            Self::RPR => "RPR",
            Self::VPR => "VPR",
            Self::BRD => "BRD",
            Self::MCH => "MCH",
            Self::DNC => "DNC",
            Self::BLM => "BLM",
            Self::SMN => "SMN",
            Self::RDM => "RDM",
            Self::PCT => "PCT",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiTheme {
    Dark,
    Light,
    Classic,
    ClearBlue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionMode {
    Lite,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationStatus {
    LiteOnly,
    Verified,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WarningCode {
    ScrollTopMissing,
    ScrollBottomMissing,
    ScrollGapDetected,
    BreakdownMissing,
    BreakdownSumMismatch,
    CardTotalMismatch,
    RankOrderInvalid,
    ConservationOutlier,
    ValueOutOfRange,
    LowOcrConfidence,
    NameCollisionRisk,
    ParticipantCountOutOfRange,
    UnknownJobDetected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchWarning {
    pub code: WarningCode,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamBreakdown {
    pub pts_occupation: i32,
    pub pts_kills: i32,
    pub pts_objectives: Option<i32>,
    /// Signed negative integer (e.g., -810)
    pub pts_ko_loss: i32,
    pub breakdown_total: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamScore {
    pub gc: GrandCompany,
    pub rank: u8,
    pub score: u32,
    pub score_max: u32,
    pub breakdown: Option<TeamBreakdown>,
}

/// Anonymized participant statistics.
/// INVARIANT: Never contains other players' character names or home worlds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticipantStats {
    pub participant_idx: u32,
    pub is_self: bool,
    pub gc: GrandCompany,
    pub alliance: Option<AllianceLetter>,
    pub job_id: JobId,
    pub kills: u32,
    pub deaths: u32,
    pub assists: u32,
    /// Damage dealt to players (or the single damage dealt column on non-Shatter rules).
    pub damage_to_players: u64,
    /// Object damage dealt (`対物与ダメージ量` on Shatter only; `None` on other rules, never zero-filled).
    pub damage_to_objects: Option<u64>,
    pub damage_taken: u64,
    pub healing: u64,
    /// Present only for Secure / Seize, `None` for other rules.
    pub occupations: Option<u32>,
    /// Present only for Naadam (`総確保時間` in seconds), `None` for other rules.
    pub hold_time_sec: Option<u32>,
}

/// Finalized match record produced after dropping all other players' names/worlds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinalizedMatch {
    /// 26-character ULID (`^[0-9A-HJKMNP-TV-Z]{26}$`).
    pub match_id: String,
    pub recorded_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_sec: Option<u32>,
    pub patch_version: Option<String>,
    pub rule_id: RuleId,
    pub map_id: String,
    pub collection_mode: CollectionMode,
    pub validation_status: ValidationStatus,
    pub own_gc: GrandCompany,
    pub own_rank: u8,
    pub is_draw: bool,
    pub teams: Vec<TeamScore>,
    pub participants: Vec<ParticipantStats>,
    pub warnings: Vec<MatchWarning>,
    /// Optional local-only metadata for self (NEVER displayed in UI and NEVER uploaded).
    pub self_character_name: Option<String>,
    /// Optional local-only metadata for self (NEVER displayed in UI and NEVER uploaded).
    pub self_home_world: Option<String>,
    pub fingerprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestObjectivePayload {
    pub metric: String,
    pub value: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnonymousTeamPayload {
    pub slot: u8,
    pub alliance: String,
    pub placement: u8,
    pub score: Option<u32>,
    pub occupation_points: Option<u32>,
    pub enemy_kill_points: Option<u32>,
    pub drone_points: Option<u32>,
    pub ice_points: Option<u32>,
    pub ko_point_losses: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnonymousParticipantPayload {
    pub team_slot: u8,
    pub job: JobId,
    pub kills: u32,
    pub deaths: u32,
    pub assists: u32,
    pub damage_dealt: u64,
    pub damage_dealt_players: Option<u64>,
    pub damage_dealt_objects: Option<u64>,
    pub damage_taken: u64,
    pub healing_done: u64,
    pub healing_taken: Option<u64>,
    pub occupations: Option<u32>,
    pub objectives: Vec<IngestObjectivePayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestMatchPayload {
    pub match_id: String,
    pub map_id: String,
    pub ruleset: RuleId,
    pub patch: String,
    pub played_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_sec: Option<u32>,
    pub team_size: Option<u32>,
    pub coverage: String,
    pub own_team_slot: Option<u8>,
    pub collector_version: String,
    pub teams: Vec<AnonymousTeamPayload>,
    pub players: Vec<AnonymousParticipantPayload>,
}

/// Strictly anonymized upload envelope for `POST /api/ingest`.
/// INVARIANT: Contains NO character names, NO world names, NO DC names, NO memos/tags, NO `isSelf`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnonymousUploadPayload {
    pub schema_version: u32,
    pub matches: Vec<IngestMatchPayload>,
}

impl FinalizedMatch {
    /// Convert a verified Full match into a strictly anonymized `POST /api/ingest` envelope.
    /// Returns `None` if not `Full` + `Verified`, missing registered `patch_version`,
    /// invalid ULID, or containing any `JobId::Unknown` participant.
    pub fn to_anonymous_upload_payload(
        &self,
        client_version: &str,
    ) -> Option<AnonymousUploadPayload> {
        if self.collection_mode != CollectionMode::Full
            || self.validation_status != ValidationStatus::Verified
        {
            return None;
        }
        if !is_valid_ulid(&self.match_id) {
            return None;
        }
        let patch = self.patch_version.as_deref()?.trim();
        if patch.is_empty() {
            return None;
        }
        if self.participants.is_empty() || self.participants.len() > 72 {
            return None;
        }

        let mut teams = Vec::with_capacity(3);
        for gc in GrandCompany::ALL {
            let team = self.teams.iter().find(|t| t.gc == gc)?;
            let bd = team.breakdown.as_ref()?;
            let (drone_points, ice_points) = match self.rule_id {
                RuleId::Secure => (bd.pts_objectives.map(|v| v.max(0) as u32), None),
                RuleId::Shatter => (None, bd.pts_objectives.map(|v| v.max(0) as u32)),
                _ => (None, None),
            };
            teams.push(AnonymousTeamPayload {
                slot: team.gc.team_slot(),
                alliance: team.gc.alliance_api_str().to_string(),
                placement: team.rank,
                score: Some(team.score),
                occupation_points: Some(bd.pts_occupation.max(0) as u32),
                enemy_kill_points: Some(bd.pts_kills.max(0) as u32),
                drone_points,
                ice_points,
                ko_point_losses: Some(bd.pts_ko_loss.unsigned_abs()),
            });
        }

        let mut players: Vec<AnonymousParticipantPayload> =
            Vec::with_capacity(self.participants.len());
        for p in &self.participants {
            if p.job_id == JobId::Unknown {
                return None;
            }
            let (damage_dealt, damage_dealt_players, damage_dealt_objects) = match self.rule_id {
                RuleId::Shatter => {
                    let obj = p.damage_to_objects?;
                    (
                        p.damage_to_players.saturating_add(obj),
                        Some(p.damage_to_players),
                        Some(obj),
                    )
                }
                RuleId::Seize | RuleId::Triumph | RuleId::Naadam => {
                    (p.damage_to_players, Some(p.damage_to_players), Some(0))
                }
                RuleId::Secure => (p.damage_to_players, None, None),
            };

            let (occupations, objectives) = match self.rule_id {
                RuleId::Secure => {
                    let objs = match p.occupations {
                        Some(v) if v > 0 => vec![IngestObjectivePayload {
                            metric: "flag_captures".to_string(),
                            value: v,
                        }],
                        _ => Vec::new(),
                    };
                    (p.occupations, objs)
                }
                RuleId::Seize => {
                    let objs = match p.occupations {
                        Some(v) if v > 0 => vec![IngestObjectivePayload {
                            metric: "tomelith_captures".to_string(),
                            value: v,
                        }],
                        _ => Vec::new(),
                    };
                    (p.occupations, objs)
                }
                RuleId::Naadam => {
                    let objs = match p.hold_time_sec {
                        Some(v) => vec![IngestObjectivePayload {
                            metric: "ovoo_claim_time".to_string(),
                            value: v,
                        }],
                        None => Vec::new(),
                    };
                    (p.hold_time_sec, objs)
                }
                RuleId::Triumph | RuleId::Shatter => (None, Vec::new()),
            };

            players.push(AnonymousParticipantPayload {
                team_slot: p.gc.team_slot(),
                job: p.job_id,
                kills: p.kills,
                deaths: p.deaths,
                assists: p.assists,
                damage_dealt,
                damage_dealt_players,
                damage_dealt_objects,
                damage_taken: p.damage_taken,
                healing_done: p.healing,
                healing_taken: None,
                occupations,
                objectives,
            });
        }

        // Deterministic ordering independent of original alphabetical name order and self position
        players.sort_by_key(|p| {
            (
                p.team_slot,
                p.job,
                p.kills,
                p.deaths,
                p.assists,
                p.damage_dealt,
                p.damage_dealt_players,
                p.damage_dealt_objects,
                p.damage_taken,
                p.healing_done,
                p.occupations,
            )
        });

        let duration_sec = self.duration_sec.filter(|&d| (1..=3600).contains(&d));
        let played_at = self.ended_at.unwrap_or(self.recorded_at);

        Some(AnonymousUploadPayload {
            schema_version: 1,
            matches: vec![IngestMatchPayload {
                match_id: self.match_id.clone(),
                map_id: self.map_id.clone(),
                ruleset: self.rule_id,
                patch: patch.to_string(),
                played_at,
                started_at: self.started_at,
                ended_at: self.ended_at,
                duration_sec,
                team_size: Some(24),
                coverage: "full".to_string(),
                own_team_slot: Some(self.own_gc.team_slot()),
                collector_version: client_version.to_string(),
                teams,
                players,
            }],
        })
    }
}
