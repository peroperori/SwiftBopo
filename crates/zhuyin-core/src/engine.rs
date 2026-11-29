use crate::appearance::AppearanceConfig;
use crate::binary_dict::BinaryDict;
use crate::bopomofo::{Syllable, Tone};
use crate::custom_dict::CustomDict;
use crate::decoder::{Candidate, CandidateKind, decode_with_custom};
use crate::fuzzy::FuzzyConfig;
use crate::keymap::{
    LEADER_PUNCTUATION_ITEMS, daqian_keys_to_preview, is_daqian_phonetic_key, is_daqian_tone_key,
    resolve_punctuation,
};
use crate::user_dict::UserDict;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum InputMode {
    #[default]
    Zhuyin,
    English,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    /// When false (Gboard mobile default): Space confirms Candidate #1 and 1st tone needs no Space.
    /// When true (traditional Daqian): Space marks explicit 1st tone while composing.
    pub space_as_first_tone: bool,
    /// Automatically pair brackets (`「」`, `『』`, `（）`) and place caret inside.
    pub auto_pair_brackets: bool,
    /// Enable dynamic user frequency & new-phrase learning.
    pub enable_user_learning: bool,
    /// Fuzzy Zhuyin and adjacent-key typo settings.
    pub fuzzy: FuzzyConfig,
    /// Number of candidates displayed per horizontal bar page.
    pub page_size: usize,
    /// Grid view columns / rows when expanded with Tab / Down.
    pub grid_cols: usize,
    pub grid_rows: usize,
    /// Initial input mode on startup (Zhuyin or English).
    pub default_mode: InputMode,
    /// Appearance & custom color theme settings for the candidate and settings windows.
    pub appearance: AppearanceConfig,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            space_as_first_tone: false,
            auto_pair_brackets: true,
            enable_user_learning: true,
            fuzzy: FuzzyConfig::default(),
            page_size: 9,
            grid_cols: 5,
            grid_rows: 4,
            default_mode: InputMode::Zhuyin,
            appearance: AppearanceConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyCode {
    Char(char),
    Space,
    Enter,
    Backspace,
    Escape,
    Tab,
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    ShiftTap,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyEvent {
    pub code: KeyCode,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockedSegment {
    pub text: String,
    pub syllables: Vec<Syllable>,
    pub raw_keys: String,
}

/// Snapshot passed to the UI layer (`zhuyin-ui`) and TSF composition view.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiState {
    pub visible: bool,
    pub mode: InputMode,
    /// Committed-so-far locked Chinese prefix.
    pub locked_text: String,
    /// Current best preview of remaining keys (shown in TSF inline composition).
    pub inline_preview: String,
    /// Readable Zhuyin preview of pending keys (shown in floating bar header).
    pub pending_zhuyin: String,
    pub raw_pending_keys: String,
    pub candidates: Vec<Candidate>,
    pub selected_index: usize,
    pub page_offset: usize,
    pub page_size: usize,
    pub grid_expanded: bool,
    pub grid_cols: usize,
    pub grid_rows: usize,
    pub tone_filter: Option<Tone>,
    pub punctuation_menu: bool,
    #[serde(default)]
    pub selecting: bool,
    /// Transient toast label shown briefly when toggling Zhuyin / English mode via Shift.
    pub mode_toast: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineResponse {
    /// True if the IME consumed the keystroke; false to pass through to the host application.
    pub handled: bool,
    /// Text to commit permanently into the host document (if any).
    pub commit_text: Option<String>,
    /// Optional number of characters to move caret left after committing (e.g. `1` for auto-paired `「」`).
    pub caret_move_left: usize,
    /// Inline composition string displayed underlined in the host application.
    pub composition_text: String,
    /// Full state snapshot for the floating Candidate Window UI.
    pub ui: UiState,
}

pub struct ImeEngine {
    dict: Arc<BinaryDict>,
    user_dict: UserDict,
    custom_dict: CustomDict,
    config: EngineConfig,
    mode: InputMode,
    locked_segments: Vec<LockedSegment>,
    pending_keys: String,
    /// Caret index (in chars) inside `pending_keys` for left/right fine adjustment.
    pending_cursor: usize,
    candidates: Vec<Candidate>,
    selected_index: usize,
    page_offset: usize,
    selecting: bool,
    grid_expanded: bool,
    tone_filter: Option<Tone>,
    punctuation_menu: bool,
    last_committed_word: Option<String>,
    last_committed_char: Option<char>,
}

impl ImeEngine {
    pub fn new(dict: Arc<BinaryDict>, user_dict: UserDict, config: EngineConfig) -> Self {
        Self::new_with_custom(dict, user_dict, CustomDict::in_memory(), config)
    }

    pub fn new_with_custom(
        dict: Arc<BinaryDict>,
        user_dict: UserDict,
        custom_dict: CustomDict,
        config: EngineConfig,
    ) -> Self {
        let mode = config.default_mode;
        Self {
            dict,
            user_dict,
            custom_dict,
            config,
            mode,
            locked_segments: Vec::new(),
            pending_keys: String::new(),
            pending_cursor: 0,
            candidates: Vec::new(),
            selected_index: 0,
            page_offset: 0,
            selecting: false,
            grid_expanded: false,
            tone_filter: None,
            punctuation_menu: false,
            last_committed_word: None,
            last_committed_char: None,
        }
    }

    pub fn dict(&self) -> &Arc<BinaryDict> {
        &self.dict
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut EngineConfig {
        &mut self.config
    }

    pub fn mode(&self) -> InputMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: InputMode) {
        self.mode = mode;
    }

    pub fn user_dict(&self) -> &UserDict {
        &self.user_dict
    }

    pub fn save_user_dict(&mut self) -> std::io::Result<()> {
        self.user_dict.save()
    }

    pub fn clear_user_dict(&mut self) -> std::io::Result<()> {
        self.user_dict.clear()
    }

    pub fn custom_dict(&self) -> &CustomDict {
        &self.custom_dict
    }

    pub fn custom_dict_mut(&mut self) -> &mut CustomDict {
        &mut self.custom_dict
    }

    pub fn save_custom_dict(&mut self) -> std::io::Result<()> {
        self.custom_dict.save()
    }

    pub fn is_composing(&self) -> bool {
        !self.pending_keys.is_empty() || !self.locked_segments.is_empty() || self.punctuation_menu
    }

    /// Pure read-only check used by TSF `OnTestKeyDown` so the IME never claims keys
    /// in English mode or non-IME shortcuts (like Ctrl+C, Ctrl+V, Enter/Space when idle).
    pub fn will_handle_key(&self, ev: &KeyEvent) -> bool {
        if ev.code == KeyCode::ShiftTap {
            return true;
        }
        if self.mode == InputMode::English {
            return false;
        }
        if self.punctuation_menu {
            return true;
        }
        if ev.alt {
            return !ev.ctrl
                && self.is_composing()
                && matches!(ev.code, KeyCode::Char('1'..='9'));
        }
        if self.is_composing() {
            return true;
        }
        // Idle in Zhuyin mode: only claim `/` `,` `.` etc. punctuation, `` ` `` leader, or Daqian phonetic keys
        if let KeyCode::Char(ch) = ev.code {
            if ch == '`' && !ev.shift && !ev.ctrl {
                return true;
            }
            if resolve_punctuation(
                ch,
                ev.shift,
                ev.ctrl,
                self.last_committed_char,
                self.config.auto_pair_brackets,
            )
            .is_some()
            {
                return true;
            }
            if !ev.ctrl && !ev.shift && is_daqian_phonetic_key(ch.to_ascii_lowercase()) {
                return true;
            }
        }
        false
    }

    pub fn reset(&mut self) -> EngineResponse {
        self.locked_segments.clear();
        self.pending_keys.clear();
        self.pending_cursor = 0;
        self.candidates.clear();
        self.selected_index = 0;
        self.page_offset = 0;
        self.selecting = false;
        self.grid_expanded = false;
        self.tone_filter = None;
        self.punctuation_menu = false;
        self.build_response(true, None, 0)
    }

    /// Select candidate by absolute index (also callable from UI mouse clicks!).
    pub fn select_candidate(&mut self, index: usize) -> EngineResponse {
        if self.punctuation_menu {
            if let Some((sym, _)) = LEADER_PUNCTUATION_ITEMS.get(index) {
                let text = (*sym).to_string();
                let move_left = if text.chars().count() == 2
                    && matches!(text.as_str(), "「」" | "『』" | "（）" | "《》" | "【】")
                    && self.config.auto_pair_brackets
                {
                    1
                } else {
                    0
                };
                self.punctuation_menu = false;
                self.candidates.clear();
                self.record_committed_char(&text);
                return self.build_response(true, Some(text), move_left);
            }
            return self.build_response(true, None, 0);
        }

        let Some(cand) = self.candidates.get(index).cloned() else {
            return self.build_response(true, None, 0);
        };

        let pending_chars: Vec<char> = self.pending_keys.chars().collect();
        let consumed = cand.consumed_keys.min(pending_chars.len());
        let consumed_raw: String = pending_chars[..consumed].iter().collect();
        let remaining_raw: String = pending_chars[consumed..].iter().collect();

        // Progressive selection: lock this segment and re-decode the remaining suffix!
        self.locked_segments.push(LockedSegment {
            text: cand.text.clone(),
            syllables: cand.syllables.clone(),
            raw_keys: consumed_raw,
        });

        self.pending_keys = remaining_raw;
        self.pending_cursor = self.pending_keys.chars().count();
        self.selecting = false;
        self.grid_expanded = false;
        self.tone_filter = None;
        self.selected_index = 0;
        self.page_offset = 0;

        if self.pending_keys.is_empty() {
            let committed = self.finalize_and_learn();
            self.build_response(true, Some(committed), 0)
        } else {
            self.redecode();
            self.build_response(true, None, 0)
        }
    }

    /// Toggle or set post-input tone filter (also callable from UI tone filter pills!).
    pub fn set_tone_filter(&mut self, tone: Option<Tone>) -> EngineResponse {
        self.tone_filter = if self.tone_filter == tone {
            None
        } else {
            tone
        };
        self.selected_index = 0;
        self.page_offset = 0;
        self.redecode();
        self.build_response(true, None, 0)
    }

    pub fn handle_key(&mut self, ev: KeyEvent) -> EngineResponse {
        // 1. Shift tap: mid-composition raw English commit + mode toggle
        if ev.code == KeyCode::ShiftTap {
            if self.mode == InputMode::Zhuyin && self.is_composing() {
                let raw_out = self.collect_raw_ascii_output();
                self.mode = InputMode::English;
                self.clear_state();
                self.record_committed_char(&raw_out);
                let mut resp = self.build_response(true, Some(raw_out), 0);
                resp.ui.mode_toast = Some("EN 英文模式".to_string());
                return resp;
            }
            self.mode = match self.mode {
                InputMode::Zhuyin => InputMode::English,
                InputMode::English => InputMode::Zhuyin,
            };
            self.clear_state();
            let toast = match self.mode {
                InputMode::Zhuyin => "注 注音模式",
                InputMode::English => "EN 英文模式",
            };
            let mut resp = self.build_response(true, None, 0);
            resp.ui.mode_toast = Some(toast.to_string());
            return resp;
        }

        // In English mode, pass through all regular keys (record last char for smart decimal awareness)
        if self.mode == InputMode::English {
            if let KeyCode::Char(c) = ev.code
                && !ev.ctrl
                && !ev.alt
            {
                self.last_committed_char = Some(c);
            }
            return self.build_response(false, None, 0);
        }

        // 2. Leader punctuation menu mode (triggered by `` ` ``)
        if self.punctuation_menu {
            return self.handle_punctuation_menu_key(ev);
        }

        // 3. Alt + 1..=9 instant candidate selection even while actively typing
        if ev.alt
            && !ev.ctrl
            && let KeyCode::Char(c @ '1'..='9') = ev.code
            && self.is_composing()
        {
            let idx = self.page_offset + (c as usize - '1' as usize);
            return self.select_candidate(idx);
        }

        // 4. Function keys F1..F6 for instant post-input tone filtering anytime while composing
        if self.is_composing() {
            match ev.code {
                KeyCode::F1 => return self.set_tone_filter(None),
                KeyCode::F2 => return self.set_tone_filter(Some(Tone::First)),
                KeyCode::F3 => return self.set_tone_filter(Some(Tone::Second)),
                KeyCode::F4 => return self.set_tone_filter(Some(Tone::Third)),
                KeyCode::F5 => return self.set_tone_filter(Some(Tone::Fourth)),
                KeyCode::F6 => return self.set_tone_filter(Some(Tone::Neutral)),
                _ => {}
            }
        }

        // 5. Grid View / Candidate selection mode interactions
        if self.grid_expanded {
            return self.handle_grid_mode_key(ev);
        }

        // 6. Standard composition & idle Zhuyin key handling
        match ev.code {
            KeyCode::Escape => {
                if self.selecting {
                    self.selecting = false;
                    self.selected_index = 0;
                    self.page_offset = 0;
                    self.tone_filter = None;
                    self.redecode();
                    self.build_response(true, None, 0)
                } else if self.is_composing() {
                    self.reset()
                } else {
                    self.build_response(false, None, 0)
                }
            }
            KeyCode::Backspace => {
                self.selecting = false;
                if !self.pending_keys.is_empty() && self.pending_cursor > 0 {
                    let mut chars: Vec<char> = self.pending_keys.chars().collect();
                    chars.remove(self.pending_cursor - 1);
                    self.pending_keys = chars.into_iter().collect();
                    self.pending_cursor -= 1;
                    self.tone_filter = None;
                    self.redecode();
                    self.build_response(true, None, 0)
                } else if let Some(last) = self.locked_segments.pop() {
                    self.pending_keys = last.raw_keys;
                    self.pending_cursor = self.pending_keys.chars().count();
                    self.tone_filter = None;
                    self.redecode();
                    self.build_response(true, None, 0)
                } else {
                    self.build_response(false, None, 0)
                }
            }
            KeyCode::Left | KeyCode::Up => {
                if !self.is_composing() {
                    return self.build_response(false, None, 0);
                }
                self.selecting = true;
                if !self.candidates.is_empty() {
                    if self.selected_index > 0 {
                        self.selected_index -= 1;
                    } else {
                        let page_end = self
                            .candidates
                            .len()
                            .min(self.page_offset + self.config.page_size.max(1));
                        self.selected_index = page_end.saturating_sub(1);
                    }
                    self.sync_bar_page();
                }
                self.build_response(true, None, 0)
            }
            KeyCode::Right => {
                if !self.is_composing() {
                    return self.build_response(false, None, 0);
                }
                self.selecting = true;
                if !self.candidates.is_empty() {
                    self.selected_index = (self.selected_index + 1) % self.candidates.len();
                    self.sync_bar_page();
                }
                self.build_response(true, None, 0)
            }
            KeyCode::Down | KeyCode::Tab => {
                if !self.is_composing() {
                    return self.build_response(false, None, 0);
                }
                self.selecting = true;
                self.grid_expanded = true;
                self.page_offset = 0;
                self.selected_index = self.selected_index.min(self.candidates.len().saturating_sub(1));
                self.sync_grid_page(
                    self.config.grid_cols.max(1) * self.config.grid_rows.max(1),
                );
                self.build_response(true, None, 0)
            }
            KeyCode::PageDown => {
                if !self.is_composing() {
                    return self.build_response(false, None, 0);
                }
                self.selecting = true;
                self.next_page();
                self.build_response(true, None, 0)
            }
            KeyCode::PageUp => {
                if !self.is_composing() {
                    return self.build_response(false, None, 0);
                }
                self.selecting = true;
                self.prev_page();
                self.build_response(true, None, 0)
            }
            KeyCode::Enter => {
                if !self.is_composing() {
                    return self.build_response(false, None, 0);
                }
                if ev.ctrl && !ev.alt {
                    // Ctrl+Enter commits raw Zhuyin symbols without switching mode
                    return self.commit_zhuyin_output();
                }
                if ev.shift {
                    // Shift+Enter commits raw ASCII keys without switching mode
                    let raw_out = self.collect_raw_ascii_output();
                    self.clear_state();
                    self.record_committed_char(&raw_out);
                    return self.build_response(true, Some(raw_out), 0);
                }
                self.select_candidate(self.selected_index)
            }
            KeyCode::Space => {
                if !self.is_composing() {
                    self.last_committed_char = Some(' ');
                    return self.build_response(false, None, 0);
                }
                if self.config.space_as_first_tone && !ev.shift && !self.selecting {
                    self.insert_pending_char(' ');
                    self.redecode();
                    return self.build_response(true, None, 0);
                }
                // Gboard Smart Spacebar default (or confirming highlighted candidate in selection mode)
                self.select_candidate(self.selected_index)
            }
            KeyCode::Char(ch) => self.handle_char_key(ch, ev.shift, ev.ctrl, ev.alt),
            _ => self.build_response(false, None, 0),
        }
    }

    fn handle_char_key(&mut self, ch: char, shift: bool, ctrl: bool, alt: bool) -> EngineResponse {
        if alt {
            return self.build_response(false, None, 0);
        }

        // Leader key `` ` `` opens full punctuation menu
        if ch == '`' && !shift && !ctrl {
            let mut commit_prefix = None;
            if self.is_composing() {
                let resp = self.select_candidate(0);
                commit_prefix = resp.commit_text;
            }
            self.punctuation_menu = true;
            self.selected_index = 0;
            self.page_offset = 0;
            self.candidates = LEADER_PUNCTUATION_ITEMS
                .iter()
                .map(|(sym, _)| Candidate {
                    text: (*sym).to_string(),
                    consumed_keys: 0,
                    syllables: Vec::new(),
                    segments: vec![(*sym).to_string()],
                    kind: CandidateKind::PrefixWord,
                    score: 0.0,
                })
                .collect();
            return self.build_response(true, commit_prefix, 0);
        }

        // Smart punctuation check (Ctrl+punct, Shift+punct, or non-conflicting `[ ] '`)
        if let Some(punc) = resolve_punctuation(
            ch,
            shift,
            ctrl,
            self.last_committed_char,
            self.config.auto_pair_brackets,
        ) {
            let mut committed = String::new();
            if self.is_composing() {
                if let Some(first) = self.candidates.first().cloned() {
                    self.locked_segments.push(LockedSegment {
                        text: first.text,
                        syllables: first.syllables,
                        raw_keys: self.pending_keys.clone(),
                    });
                    self.pending_keys.clear();
                    self.pending_cursor = 0;
                    committed.push_str(&self.finalize_and_learn());
                } else {
                    self.clear_state();
                }
            }
            committed.push_str(&punc.text);
            let move_left = if let Some(close) = punc.auto_pair_close {
                committed.push_str(&close);
                close.chars().count()
            } else {
                0
            };
            self.record_committed_char(&punc.text);
            return self.build_response(true, Some(committed), move_left);
        }

        if ctrl {
            return self.build_response(false, None, 0);
        }

        // In arrow-key selection mode, number keys 1..=9 and '=' / '-' directly pick or page candidates
        if self.selecting && !shift {
            match ch {
                '1'..='9' => {
                    let idx = self.page_offset + (ch as usize - '1' as usize);
                    return self.select_candidate(idx);
                }
                '=' => {
                    self.next_page();
                    return self.build_response(true, None, 0);
                }
                '-' => {
                    self.prev_page();
                    return self.build_response(true, None, 0);
                }
                _ => {
                    self.selecting = false;
                }
            }
        }

        // Daqian phonetic or tone key (unshifted, or lowercase)
        let lower = ch.to_ascii_lowercase();
        if !shift && (is_daqian_phonetic_key(lower) || is_daqian_tone_key(lower)) {
            // Standalone tone key when NOT composing should pass through (e.g. typing numbers 3, 4, 6, 7)
            if is_daqian_tone_key(lower) && self.pending_keys.is_empty() && self.locked_segments.is_empty() {
                self.last_committed_char = Some(ch);
                return self.build_response(false, None, 0);
            }
            self.insert_pending_char(lower);
            self.tone_filter = None;
            self.selected_index = 0;
            self.page_offset = 0;
            self.redecode();
            return self.build_response(true, None, 0);
        }

        // Uppercase letter while composing: append raw letter (helps English mixed input like `AI`, `LINE`)
        if shift && ch.is_ascii_alphabetic() {
            if self.is_composing() {
                self.insert_pending_char(ch);
                self.redecode();
                return self.build_response(true, None, 0);
            } else {
                // Directly output uppercase English letter when idle
                self.last_committed_char = Some(ch);
                return self.build_response(false, None, 0);
            }
        }

        // Non-Daqian keys (e.g., digits outside tone/phonetic or unhandled symbols): commit composition first
        if self.is_composing() {
            let mut committed = self.select_candidate(0).commit_text.unwrap_or_default();
            committed.push(ch);
            self.last_committed_char = Some(ch);
            return self.build_response(true, Some(committed), 0);
        }

        self.last_committed_char = Some(ch);
        self.build_response(false, None, 0)
    }

    fn handle_grid_mode_key(&mut self, ev: KeyEvent) -> EngineResponse {
        let cols = self.config.grid_cols.max(1);
        let grid_page_size = cols * self.config.grid_rows.max(1);

        // Shift + tone keys filter candidates by tone directly inside Grid View
        if ev.shift
            && let KeyCode::Char(c) = ev.code
        {
            let filter = match c {
                '6' | '^' => Some(Tone::Second),
                '3' | '#' => Some(Tone::Third),
                '4' | '$' => Some(Tone::Fourth),
                '7' | '&' => Some(Tone::Neutral),
                '1' | '!' => Some(Tone::First),
                '0' | ')' => None,
                _ => return self.build_response(true, None, 0),
            };
            return self.set_tone_filter(filter);
        }

        match ev.code {
            KeyCode::Escape => {
                self.grid_expanded = false;
                self.selecting = false;
                self.tone_filter = None;
                self.page_offset = 0;
                self.selected_index = 0;
                self.redecode();
                self.build_response(true, None, 0)
            }
            KeyCode::Tab => {
                // Cycle pages in Grid View
                if self.page_offset + grid_page_size < self.candidates.len() {
                    self.page_offset += grid_page_size;
                    self.selected_index = self.page_offset;
                } else {
                    self.page_offset = 0;
                    self.selected_index = 0;
                }
                self.build_response(true, None, 0)
            }
            KeyCode::Left => {
                if self.selected_index > 0 {
                    self.selected_index -= 1;
                    self.sync_grid_page(grid_page_size);
                }
                self.build_response(true, None, 0)
            }
            KeyCode::Right => {
                if self.selected_index + 1 < self.candidates.len() {
                    self.selected_index += 1;
                    self.sync_grid_page(grid_page_size);
                }
                self.build_response(true, None, 0)
            }
            KeyCode::Up => {
                if self.selected_index >= cols {
                    self.selected_index -= cols;
                    self.sync_grid_page(grid_page_size);
                } else {
                    self.grid_expanded = false;
                    self.sync_bar_page();
                }
                self.build_response(true, None, 0)
            }
            KeyCode::Down => {
                if self.selected_index + cols < self.candidates.len() {
                    self.selected_index += cols;
                    self.sync_grid_page(grid_page_size);
                }
                self.build_response(true, None, 0)
            }
            KeyCode::PageDown => {
                if self.page_offset + grid_page_size < self.candidates.len() {
                    self.page_offset += grid_page_size;
                    self.selected_index = self.page_offset;
                }
                self.build_response(true, None, 0)
            }
            KeyCode::PageUp => {
                self.page_offset = self.page_offset.saturating_sub(grid_page_size);
                self.selected_index = self.page_offset;
                self.build_response(true, None, 0)
            }
            KeyCode::Space => self.select_candidate(self.selected_index),
            KeyCode::Enter => {
                if ev.ctrl && !ev.alt {
                    return self.commit_zhuyin_output();
                }
                self.select_candidate(self.selected_index)
            }
            KeyCode::Char(c @ '1'..='9') => {
                let idx = self.page_offset + (c as usize - '1' as usize);
                self.select_candidate(idx)
            }
            KeyCode::Char('=') => {
                if self.page_offset + grid_page_size < self.candidates.len() {
                    self.page_offset += grid_page_size;
                    self.selected_index = self.page_offset;
                }
                self.build_response(true, None, 0)
            }
            KeyCode::Char('-') => {
                self.page_offset = self.page_offset.saturating_sub(grid_page_size);
                self.selected_index = self.page_offset;
                self.build_response(true, None, 0)
            }
            KeyCode::Backspace => {
                self.grid_expanded = false;
                self.selecting = false;
                self.handle_key(ev)
            }
            _ => self.build_response(true, None, 0),
        }
    }

    fn handle_punctuation_menu_key(&mut self, ev: KeyEvent) -> EngineResponse {
        match ev.code {
            KeyCode::Escape | KeyCode::Backspace => {
                self.punctuation_menu = false;
                self.candidates.clear();
                self.build_response(true, None, 0)
            }
            KeyCode::Left | KeyCode::Up => {
                if self.selected_index > 0 {
                    self.selected_index -= 1;
                } else if !self.candidates.is_empty() {
                    self.selected_index = self.candidates.len() - 1;
                }
                self.sync_bar_page();
                self.build_response(true, None, 0)
            }
            KeyCode::Right | KeyCode::Down => {
                if !self.candidates.is_empty() {
                    self.selected_index = (self.selected_index + 1) % self.candidates.len();
                    self.sync_bar_page();
                }
                self.build_response(true, None, 0)
            }
            KeyCode::Space | KeyCode::Enter => self.select_candidate(self.selected_index),
            KeyCode::Char(c @ '1'..='9') => {
                let idx = self.page_offset + (c as usize - '1' as usize);
                self.select_candidate(idx)
            }
            KeyCode::PageDown | KeyCode::Tab => {
                self.next_page();
                self.build_response(true, None, 0)
            }
            KeyCode::PageUp => {
                self.prev_page();
                self.build_response(true, None, 0)
            }
            _ => self.build_response(true, None, 0),
        }
    }

    fn insert_pending_char(&mut self, c: char) {
        let mut chars: Vec<char> = self.pending_keys.chars().collect();
        let pos = self.pending_cursor.min(chars.len());
        chars.insert(pos, c);
        self.pending_keys = chars.into_iter().collect();
        self.pending_cursor = pos + 1;
    }

    fn sync_bar_page(&mut self) {
        let step = self.config.page_size.max(1);
        self.page_offset = (self.selected_index / step) * step;
    }

    fn sync_grid_page(&mut self, grid_page_size: usize) {
        if grid_page_size == 0 {
            return;
        }
        self.page_offset = (self.selected_index / grid_page_size) * grid_page_size;
    }

    fn next_page(&mut self) {
        let step = self.config.page_size.max(1);
        if self.page_offset + step < self.candidates.len() {
            self.page_offset += step;
            self.selected_index = self.page_offset;
        }
    }

    fn prev_page(&mut self) {
        let step = self.config.page_size.max(1);
        self.page_offset = self.page_offset.saturating_sub(step);
        self.selected_index = self.page_offset;
    }

    fn redecode(&mut self) {
        if self.pending_keys.is_empty() {
            self.candidates.clear();
            self.selected_index = 0;
            self.page_offset = 0;
            return;
        }
        let prev_ctx = self
            .locked_segments
            .last()
            .map(|s| s.text.as_str())
            .or(self.last_committed_word.as_deref());

        let result = decode_with_custom(
            &self.pending_keys,
            &self.dict,
            &self.user_dict,
            &self.custom_dict,
            prev_ctx,
            &self.config.fuzzy,
            self.tone_filter,
            1024,
        );
        self.candidates = result.candidates;
        self.selected_index = 0;
        self.page_offset = 0;
    }

    fn finalize_and_learn(&mut self) -> String {
        let segments = std::mem::take(&mut self.locked_segments);
        let mut full_text = String::new();
        let mut full_syls: Vec<Syllable> = Vec::new();
        let mut prev = self.last_committed_word.clone();

        for seg in &segments {
            full_text.push_str(&seg.text);
            full_syls.extend_from_slice(&seg.syllables);

            if self.config.enable_user_learning && !seg.syllables.is_empty() {
                self.user_dict.record_word(&seg.text, &seg.syllables);
                if let Some(p) = prev.as_deref() {
                    self.user_dict.record_bigram(p, &seg.text);
                }
            }
            prev = Some(seg.text.clone());
        }

        // If the user progressively assembled a new 2..=6 char Chinese phrase from multiple segments,
        // automatically learn it as a custom user phrase (自造詞)!
        if self.config.enable_user_learning
            && segments.len() >= 2
            && (2..=6).contains(&full_syls.len())
            && segments.iter().all(|s| !s.syllables.is_empty())
        {
            self.user_dict.record_word(&full_text, &full_syls);
        }

        if let Some(last_seg) = segments.last() {
            self.last_committed_word = Some(last_seg.text.clone());
        }
        self.record_committed_char(&full_text);
        self.clear_state();
        full_text
    }

    fn collect_raw_ascii_output(&self) -> String {
        let mut out = String::new();
        for seg in &self.locked_segments {
            out.push_str(&seg.raw_keys);
        }
        out.push_str(&self.pending_keys);
        out
    }

    fn collect_zhuyin_output(&self) -> String {
        let mut out = String::new();
        for seg in &self.locked_segments {
            out.push_str(&seg.text);
        }
        out.push_str(&daqian_keys_to_preview(&self.pending_keys));
        out
    }

    fn commit_zhuyin_output(&mut self) -> EngineResponse {
        let zhuyin_out = self.collect_zhuyin_output();
        self.clear_state();
        self.record_committed_char(&zhuyin_out);
        self.build_response(true, Some(zhuyin_out), 0)
    }

    fn clear_state(&mut self) {
        self.locked_segments.clear();
        self.pending_keys.clear();
        self.pending_cursor = 0;
        self.candidates.clear();
        self.selected_index = 0;
        self.page_offset = 0;
        self.selecting = false;
        self.grid_expanded = false;
        self.tone_filter = None;
        self.punctuation_menu = false;
    }

    fn record_committed_char(&mut self, text: &str) {
        if let Some(c) = text.chars().last() {
            self.last_committed_char = Some(c);
        }
    }

    fn build_response(
        &self,
        handled: bool,
        commit_text: Option<String>,
        caret_move_left: usize,
    ) -> EngineResponse {
        let locked_text: String = self.locked_segments.iter().map(|s| s.text.as_str()).collect();
        let best_pending = self
            .candidates
            .get(self.selected_index)
            .or_else(|| self.candidates.first())
            .map(|c| c.text.as_str())
            .unwrap_or("");
        let inline_preview = if self.punctuation_menu {
            String::new()
        } else {
            format!("{locked_text}{best_pending}")
        };

        let ui = UiState {
            visible: self.is_composing(),
            mode: self.mode,
            locked_text,
            inline_preview: inline_preview.clone(),
            pending_zhuyin: daqian_keys_to_preview(&self.pending_keys),
            raw_pending_keys: self.pending_keys.clone(),
            candidates: self.candidates.clone(),
            selected_index: self.selected_index,
            page_offset: self.page_offset,
            page_size: self.config.page_size,
            grid_expanded: self.grid_expanded,
            grid_cols: self.config.grid_cols,
            grid_rows: self.config.grid_rows,
            tone_filter: self.tone_filter,
            punctuation_menu: self.punctuation_menu,
            selecting: self.selecting,
            mode_toast: None,
        };

        EngineResponse {
            handled,
            commit_text,
            caret_move_left,
            composition_text: inline_preview,
            ui,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary_dict::DictBuilder;
    use crate::keymap::zhuyin_to_daqian_keys;

    fn test_engine() -> ImeEngine {
        let mut b = DictBuilder::new();
        b.add_word("大家", Syllable::parse_sequence("ㄉㄚˋ ㄐㄧㄚ", true).unwrap(), 15000.0);
        b.add_word("大", Syllable::parse_sequence("ㄉㄚˋ", true).unwrap(), 12000.0);
        b.add_word("達", Syllable::parse_sequence("ㄉㄚˊ", true).unwrap(), 4000.0);
        b.add_word("家", Syllable::parse_sequence("ㄐㄧㄚ", true).unwrap(), 10000.0);
        b.add_word("好", Syllable::parse_sequence("ㄏㄠˇ", true).unwrap(), 14000.0);
        b.add_word("大家好", Syllable::parse_sequence("ㄉㄚˋ ㄐㄧㄚ ㄏㄠˇ", true).unwrap(), 12000.0);
        b.add_english("Google", 10000.0);
        let dict = Arc::new(BinaryDict::from_bytes(b.build_bytes()).unwrap());
        ImeEngine::new(dict, UserDict::in_memory(), EngineConfig::default())
    }

    fn type_str(eng: &mut ImeEngine, s: &str) -> EngineResponse {
        let mut last = eng.reset();
        for c in s.chars() {
            last = eng.handle_key(KeyEvent {
                code: KeyCode::Char(c),
                shift: false,
                ctrl: false,
                alt: false,
            });
        }
        last
    }

    #[test]
    fn progressive_selection_and_self_learning() {
        let mut eng = test_engine();
        let keys = zhuyin_to_daqian_keys("ㄉㄚㄐㄧㄚㄏㄠ", false);
        let resp = type_str(&mut eng, &keys);
        assert_eq!(resp.ui.candidates[0].text, "大家好");

        // Progressive select prefix "大家" via Alt+2 (or direct select)
        let prefix_idx = resp
            .ui
            .candidates
            .iter()
            .position(|c| c.text == "大家")
            .unwrap();
        let r2 = eng.select_candidate(prefix_idx);
        assert!(r2.commit_text.is_none());
        assert_eq!(r2.ui.locked_text, "大家");
        assert_eq!(r2.ui.candidates[0].text, "好");

        // Space commits final sentence "大家好"
        let r3 = eng.handle_key(KeyEvent {
            code: KeyCode::Space,
            shift: false,
            ctrl: false,
            alt: false,
        });
        assert_eq!(r3.commit_text.as_deref(), Some("大家好"));
        assert!(eng.user_dict().word_count() >= 2);
    }

    #[test]
    fn shift_tap_commits_raw_english_and_toggles_mode() {
        let mut eng = test_engine();
        type_str(&mut eng, "google");
        let resp = eng.handle_key(KeyEvent {
            code: KeyCode::ShiftTap,
            shift: false,
            ctrl: false,
            alt: false,
        });
        assert_eq!(resp.commit_text.as_deref(), Some("google"));
        assert_eq!(eng.mode(), InputMode::English);
    }

    #[test]
    fn smart_punctuation_auto_pair_and_decimal() {
        let mut eng = test_engine();
        let r = eng.handle_key(KeyEvent {
            code: KeyCode::Char('['),
            shift: false,
            ctrl: false,
            alt: false,
        });
        assert_eq!(r.commit_text.as_deref(), Some("「」"));
        assert_eq!(r.caret_move_left, 1);

        // After digit '3', Shift + '.' yields half-width '.'
        eng.handle_key(KeyEvent {
            code: KeyCode::Char('3'),
            shift: false,
            ctrl: false,
            alt: false,
        });
        let dec = eng.handle_key(KeyEvent {
            code: KeyCode::Char('.'),
            shift: true,
            ctrl: false,
            alt: false,
        });
        assert_eq!(dec.commit_text.as_deref(), Some("."));
    }

    #[test]
    fn post_input_tone_filter_in_grid_view() {
        let mut eng = test_engine();
        let keys = zhuyin_to_daqian_keys("ㄉㄚ", false);
        type_str(&mut eng, &keys);
        // Open Grid View
        eng.handle_key(KeyEvent {
            code: KeyCode::Tab,
            shift: false,
            ctrl: false,
            alt: false,
        });
        // Filter by 2nd tone (ˊ -> 達)
        let r = eng.handle_key(KeyEvent {
            code: KeyCode::F3,
            shift: false,
            ctrl: false,
            alt: false,
        });
        assert!(r.ui.candidates.iter().any(|c| c.text == "達"));
        assert!(!r.ui.candidates.iter().any(|c| c.text == "大"));
    }

    #[test]
    fn any_arrow_key_enters_candidate_selection() {
        let mut eng = test_engine();
        let keys = zhuyin_to_daqian_keys("ㄉㄚ", false);

        // 1. Right arrow selects next candidate and updates inline preview
        type_str(&mut eng, &keys);
        let r_right = eng.handle_key(KeyEvent {
            code: KeyCode::Right,
            shift: false,
            ctrl: false,
            alt: false,
        });
        assert!(r_right.ui.selecting);
        assert_eq!(r_right.ui.selected_index, 1);
        assert_eq!(r_right.composition_text, "達");
        // Digit '1' now directly picks candidate #1 ("大") without Alt
        let r_pick = eng.handle_key(KeyEvent {
            code: KeyCode::Char('1'),
            shift: false,
            ctrl: false,
            alt: false,
        });
        assert_eq!(r_pick.commit_text.as_deref(), Some("大"));

        // 2. Left arrow from index 0 wraps to last candidate on page and enters selection
        type_str(&mut eng, &keys);
        let r_left = eng.handle_key(KeyEvent {
            code: KeyCode::Left,
            shift: false,
            ctrl: false,
            alt: false,
        });
        assert!(r_left.ui.selecting);
        let expected_last_idx = r_left.ui.candidates.len().min(r_left.ui.page_size) - 1;
        let expected_last_text = r_left.ui.candidates[expected_last_idx].text.clone();
        assert_eq!(r_left.ui.selected_index, expected_last_idx);
        let r_confirm = eng.handle_key(KeyEvent {
            code: KeyCode::Space,
            shift: false,
            ctrl: false,
            alt: false,
        });
        assert_eq!(r_confirm.commit_text.as_deref(), Some(expected_last_text.as_str()));

        // 3. Up arrow enters selection and moves backward
        type_str(&mut eng, &keys);
        let r_up = eng.handle_key(KeyEvent {
            code: KeyCode::Up,
            shift: false,
            ctrl: false,
            alt: false,
        });
        assert!(r_up.ui.selecting);
        assert_eq!(r_up.ui.selected_index, expected_last_idx);

        // 4. Down arrow expands 2D Grid View & enters selection
        let r_down = eng.handle_key(KeyEvent {
            code: KeyCode::Down,
            shift: false,
            ctrl: false,
            alt: false,
        });
        assert!(r_down.ui.selecting);
        assert!(r_down.ui.grid_expanded);
    }

    #[test]
    fn ctrl_enter_commits_standalone_zhuyin() {
        let mut eng = test_engine();
        let ctrl_enter = KeyEvent {
            code: KeyCode::Enter,
            shift: false,
            ctrl: true,
            alt: false,
        };

        // 1. Idle Ctrl+Enter passes through to host app
        assert!(!eng.will_handle_key(&ctrl_enter));
        let idle = eng.handle_key(ctrl_enter.clone());
        assert!(!idle.handled);
        assert!(idle.commit_text.is_none());

        // 2. Single Zhuyin symbol: '1' -> 'ㄅ', 'c' -> 'ㄏ'
        type_str(&mut eng, "1");
        assert!(eng.will_handle_key(&ctrl_enter));
        let r1 = eng.handle_key(ctrl_enter.clone());
        assert!(r1.handled);
        assert_eq!(r1.commit_text.as_deref(), Some("ㄅ"));
        assert!(!eng.is_composing());
        assert_eq!(eng.mode(), InputMode::Zhuyin);
        assert_eq!(eng.user_dict().word_count(), 0);

        type_str(&mut eng, "c");
        let r2 = eng.handle_key(ctrl_enter.clone());
        assert_eq!(r2.commit_text.as_deref(), Some("ㄏ"));

        // 3. Multi-symbol Zhuyin & with tone marks: "1qaz" -> "ㄅㄆㄇㄈ", "284ru8c93" -> "ㄉㄚˋㄐㄧㄚㄏㄠˇ"
        type_str(&mut eng, "1qaz");
        let r3 = eng.handle_key(ctrl_enter.clone());
        assert_eq!(r3.commit_text.as_deref(), Some("ㄅㄆㄇㄈ"));

        let keys_with_tones = zhuyin_to_daqian_keys("ㄉㄚˋㄐㄧㄚㄏㄠˇ", true);
        type_str(&mut eng, &keys_with_tones);
        let r4 = eng.handle_key(ctrl_enter.clone());
        assert_eq!(r4.commit_text.as_deref(), Some("ㄉㄚˋㄐㄧㄚㄏㄠˇ"));

        // 4. Progressive locked Chinese prefix + pending Zhuyin
        let keys_all = zhuyin_to_daqian_keys("ㄉㄚㄐㄧㄚㄏㄠ", false);
        let resp = type_str(&mut eng, &keys_all);
        let prefix_idx = resp
            .ui
            .candidates
            .iter()
            .position(|c| c.text == "大家")
            .unwrap();
        eng.select_candidate(prefix_idx);
        let r5 = eng.handle_key(ctrl_enter.clone());
        assert_eq!(r5.commit_text.as_deref(), Some("大家ㄏㄠ"));

        // 5. Also works while Grid View is expanded
        type_str(&mut eng, "cc");
        eng.handle_key(KeyEvent {
            code: KeyCode::Tab,
            shift: false,
            ctrl: false,
            alt: false,
        });
        let r6 = eng.handle_key(ctrl_enter);
        assert_eq!(r6.commit_text.as_deref(), Some("ㄏㄏ"));
        assert!(!eng.is_composing());
    }
}
