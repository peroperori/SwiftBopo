pub mod appearance;
pub mod binary_dict;
pub mod bopomofo;
pub mod custom_dict;
pub mod decoder;
pub mod engine;
pub mod fuzzy;
pub mod keymap;
pub mod splitter;
pub mod user_dict;

pub use appearance::{AppearanceConfig, CustomColorScheme, PresetTheme, RgbColor, ThemeMode};
pub use binary_dict::{BinaryDict, DictBuilder, DictError};
pub use bopomofo::{BopomofoToken, Final, Initial, Medial, Syllable, Tone};
pub use custom_dict::{
    CustomDict, CustomWordEntry, CustomWordProfile, DEFAULT_PROFILE_NAME, MAX_CUSTOM_PRIORITY,
    MAX_PROFILE_NAME_CHARS, MIN_CUSTOM_PRIORITY, custom_priority_boost, parse_reading_input,
};
pub use decoder::{Candidate, CandidateKind, DecodeResult, decode, decode_with_custom};
pub use engine::{EngineConfig, EngineResponse, ImeEngine, InputMode, KeyCode, KeyEvent, UiState};
pub use fuzzy::FuzzyConfig;
pub use user_dict::UserDict;
