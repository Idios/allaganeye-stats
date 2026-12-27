export type RuleId = 'secure' | 'seize' | 'shatter' | 'triumph' | 'naadam';
export type GrandCompany = 'maelstrom' | 'adder' | 'flames';
export type CollectionMode = 'lite' | 'full';
export type ValidationStatus = 'lite_only' | 'verified' | 'warning';
export type OutboxStatus =
  'pending' | 'sending' | 'sent' | 'deduplicated' | 'held_upgrade' | 'failed_permanent';
export type MonitorState =
  'idle' | 'in_match' | 'result_detected' | 'lite_saved' | 'full_collecting';

export interface BuildInfo {
  version: string;
  isDebugCaptureBuild: boolean;
  windowTitle: string;
}

export interface CaptureAdvisory {
  code: string;
  message: string;
  suggestSwitchToWgc: boolean;
}

export interface FlushReport {
  sent: number;
  deduplicated: number;
  heldUpgrade: number;
  retriedLater: number;
  failedPermanent: number;
  unauthorized: boolean;
}

export interface MonitorStatusDto {
  running: boolean;
  state: MonitorState;
  captureMode: string;
  pendingOutboxCount: number;
  heldUpgradeCount: number;
  lastError?: string | null;
  advisory?: CaptureAdvisory | null;
}

export interface AppSettings {
  captureMode: 'dxgi_dda' | 'wgc';
  uploadEnabled: boolean;
  privacyMaskEnabled: boolean;
  saveResultScreenshots: boolean;
  apiBaseUrl: string;
  allowLocalMock: boolean;
}

export interface AuthStatusDto {
  authenticated: boolean;
  lodestoneId: string | null;
  regionVerified: string | null;
  verifiedAt: string | null;
}

export interface AuthChallengeResponse {
  challengeId: string;
  lodestoneId: string;
  oneTimeCode: string;
  expiresAt: string;
}

export interface MatchListItem {
  matchId: string;
  recordedAt: string;
  durationSec: number | null;
  patchVersion: string | null;
  ruleId: RuleId;
  collectionMode: CollectionMode;
  validationStatus: ValidationStatus;
  ownGc: GrandCompany;
  ownRank: number;
  isDraw: boolean;
  participantCount: number;
  selfJobId: string;
  selfKills: number;
  selfDeaths: number;
  selfAssists: number;
  selfDamageToPlayers: number;
  selfDamageToObjects: number | null;
  selfDamageTaken: number;
  selfHealing: number;
  warningCount: number;
  uploadStatus: OutboxStatus | null;
  tags: string[];
}

export interface TeamBreakdown {
  pts_occupation: number;
  pts_kills: number;
  pts_objectives: number | null;
  pts_ko_loss: number;
  breakdown_total: number;
}

export interface TeamScore {
  gc: GrandCompany;
  rank: number;
  score: number;
  score_max: number;
  breakdown: TeamBreakdown | null;
}

export interface ParticipantStats {
  participant_idx: number;
  is_self: boolean;
  gc: GrandCompany;
  alliance: string | null;
  job_id: string;
  kills: number;
  deaths: number;
  assists: number;
  damage_to_players: number;
  damage_to_objects: number | null;
  damage_taken: number;
  healing: number;
  occupations: number | null;
  hold_time_sec: number | null;
}

export interface MatchWarning {
  code: string;
  detail: string;
}

export interface FinalizedMatch {
  match_id: string;
  recorded_at: string;
  duration_sec: number | null;
  patch_version: string | null;
  rule_id: RuleId;
  map_id: string;
  collection_mode: CollectionMode;
  validation_status: ValidationStatus;
  own_gc: GrandCompany;
  own_rank: number;
  is_draw: boolean;
  teams: TeamScore[];
  participants: ParticipantStats[];
  warnings: MatchWarning[];
  self_character_name: string | null;
  self_home_world: string | null;
  fingerprint: string | null;
}

export interface MatchDetail {
  matchRecord: FinalizedMatch;
  memo: string;
  tags: string[];
  uploadStatus: OutboxStatus | null;
}

export interface PersonalSummary {
  totalMatches: number;
  fullMatches: number;
  liteMatches: number;
  warningMatches: number;
  winRate: number;
  avgKills: number;
  avgDeaths: number;
  avgAssists: number;
  avgDamageToPlayers: number;
  avgDamageToObjects: number | null;
  avgDamageTaken: number;
  avgHealing: number;
}

export interface PublicPatchInfo {
  patch: string;
  label: string;
  releasedAt: string;
}

export interface PublicPatchesResponse {
  currentPatch: string;
  patches: PublicPatchInfo[];
}

export interface PublicOverallStats {
  winRate: number;
  avgKills: number;
  avgDeaths: number;
  avgAssists: number;
  avgDamageToPlayers: number;
  avgDamageToObjects: number | null;
  avgDamageTaken: number;
  avgHealing: number;
}

export interface PublicJobSummary extends PublicOverallStats {
  jobId: string;
  sampleRows: number;
}

export interface PublicSummaryResponse {
  patch: string;
  ruleId: string;
  sampleMatches: number;
  updatedAt: string;
  overall: PublicOverallStats;
  byJob: PublicJobSummary[];
}

export const RULE_LABELS: Record<RuleId, string> = {
  secure: '外縁遺跡群（制圧戦）',
  seize: 'シールロック（争奪戦）',
  shatter: 'フィールド・オブ・グローリー（砕氷戦）',
  triumph: 'オンサル・ハカイル（終節戦）',
  naadam: 'ウォーコー・チーテ（演習戦）',
};

export const GC_LABELS: Record<GrandCompany, string> = {
  maelstrom: '黒渦団',
  adder: '双蛇党',
  flames: '不滅隊',
};

export const ALL_JOBS: readonly string[] = [
  'PLD',
  'WAR',
  'DRK',
  'GNB',
  'WHM',
  'SCH',
  'AST',
  'SGE',
  'MNK',
  'DRG',
  'NIN',
  'SAM',
  'RPR',
  'VPR',
  'BRD',
  'MCH',
  'DNC',
  'BLM',
  'SMN',
  'RDM',
  'PCT',
] as const;
