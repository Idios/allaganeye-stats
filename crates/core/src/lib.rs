pub mod collector;
pub mod digit_templates;
pub mod digits;
pub mod icons;
pub mod job_templates;
pub mod layout;
pub mod model;
pub mod parser;
pub mod theme;
pub mod verifier;

pub use collector::{
    FilterTab, FrameObservation, MatchCollector, ObservedRow, ScrollState, TextOcrProvider,
};
pub use digits::{DigitRecognizer, OcrWord};
pub use icons::{classify_gc_from_rgb, normalize_home_world, weighted_ncc, IconMatcher};
pub use layout::{
    detect_breakdown_modal, detect_breakdown_modal_on_screen_fallback, detect_result_window,
    detect_row_occlusion, detect_scrollbar_position, detect_table_rows, Rect, RowBand,
    ScrollbarReading,
};
pub use model::{
    generate_ulid, is_valid_ulid, AllianceLetter, AnonymousParticipantPayload,
    AnonymousTeamPayload, AnonymousUploadPayload, CollectionMode, FinalizedMatch, GrandCompany,
    IngestMatchPayload, IngestObjectivePayload, JobId, MatchWarning, ParticipantStats, RuleId,
    TeamBreakdown, TeamScore, UiTheme, ValidationStatus, WarningCode,
};
pub use parser::{
    parse_breakdown_words, parse_breakdown_words_in_box, parse_result_frame, ParsedFrameMeta,
};
pub use theme::{detect_ui_theme, normalize_panel_to_dark_on_light};
pub use verifier::{compute_match_fingerprint, verify_match, VerificationReport};
