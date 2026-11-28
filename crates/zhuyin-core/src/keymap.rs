use crate::bopomofo::{BopomofoToken, Final, Initial, Medial, Tone};

/// Map a lowercase ASCII key on a Standard Daqian (大千) keyboard to a Bopomofo token.
pub const fn daqian_key_to_token(ch: char) -> Option<BopomofoToken> {
    match ch {
        // Initials
        '1' => Some(BopomofoToken::Initial(Initial::B)),
        'q' => Some(BopomofoToken::Initial(Initial::P)),
        'a' => Some(BopomofoToken::Initial(Initial::M)),
        'z' => Some(BopomofoToken::Initial(Initial::F)),
        '2' => Some(BopomofoToken::Initial(Initial::D)),
        'w' => Some(BopomofoToken::Initial(Initial::T)),
        's' => Some(BopomofoToken::Initial(Initial::N)),
        'x' => Some(BopomofoToken::Initial(Initial::L)),
        'e' => Some(BopomofoToken::Initial(Initial::G)),
        'd' => Some(BopomofoToken::Initial(Initial::K)),
        'c' => Some(BopomofoToken::Initial(Initial::H)),
        'r' => Some(BopomofoToken::Initial(Initial::J)),
        'f' => Some(BopomofoToken::Initial(Initial::Q)),
        'v' => Some(BopomofoToken::Initial(Initial::X)),
        '5' => Some(BopomofoToken::Initial(Initial::Zh)),
        't' => Some(BopomofoToken::Initial(Initial::Ch)),
        'g' => Some(BopomofoToken::Initial(Initial::Sh)),
        'b' => Some(BopomofoToken::Initial(Initial::R)),
        'y' => Some(BopomofoToken::Initial(Initial::Z)),
        'h' => Some(BopomofoToken::Initial(Initial::C)),
        'n' => Some(BopomofoToken::Initial(Initial::S)),
        // Medials
        'u' => Some(BopomofoToken::Medial(Medial::I)),
        'j' => Some(BopomofoToken::Medial(Medial::U)),
        'm' => Some(BopomofoToken::Medial(Medial::Yu)),
        // Finals
        '8' => Some(BopomofoToken::Final(Final::A)),
        'i' => Some(BopomofoToken::Final(Final::O)),
        'k' => Some(BopomofoToken::Final(Final::E)),
        ',' => Some(BopomofoToken::Final(Final::Eh)),
        '9' => Some(BopomofoToken::Final(Final::Ai)),
        'o' => Some(BopomofoToken::Final(Final::Ei)),
        'l' => Some(BopomofoToken::Final(Final::Ao)),
        '.' => Some(BopomofoToken::Final(Final::Ou)),
        '0' => Some(BopomofoToken::Final(Final::An)),
        'p' => Some(BopomofoToken::Final(Final::En)),
        ';' => Some(BopomofoToken::Final(Final::Ang)),
        '/' => Some(BopomofoToken::Final(Final::Eng)),
        '-' => Some(BopomofoToken::Final(Final::Er)),
        // Tones
        '6' => Some(BopomofoToken::Tone(Tone::Second)),
        '3' => Some(BopomofoToken::Tone(Tone::Third)),
        '4' => Some(BopomofoToken::Tone(Tone::Fourth)),
        '7' => Some(BopomofoToken::Tone(Tone::Neutral)),
        _ => None,
    }
}

/// True if `ch` is one of the 37 phonetic (non-tone) Daqian keys.
pub const fn is_daqian_phonetic_key(ch: char) -> bool {
    matches!(
        daqian_key_to_token(ch),
        Some(BopomofoToken::Initial(_) | BopomofoToken::Medial(_) | BopomofoToken::Final(_))
    )
}

/// True if `ch` is one of the 4 tone keys (`6`, `3`, `4`, `7`).
pub const fn is_daqian_tone_key(ch: char) -> bool {
    matches!(daqian_key_to_token(ch), Some(BopomofoToken::Tone(_)))
}

/// Convert a Bopomofo display string (e.g. `"ㄉㄚˋ ㄐㄧㄚ ㄏㄠˇ"`) into Daqian keystrokes.
/// Helpful for tests, benchmarks, and reverse lookup.
pub fn zhuyin_to_daqian_keys(zhuyin: &str, include_tones: bool) -> String {
    let mut out = String::new();
    for ch in zhuyin.chars() {
        let key = match ch {
            'ㄅ' => Some('1'),
            'ㄆ' => Some('q'),
            'ㄇ' => Some('a'),
            'ㄈ' => Some('z'),
            'ㄉ' => Some('2'),
            'ㄊ' => Some('w'),
            'ㄋ' => Some('s'),
            'ㄌ' => Some('x'),
            'ㄍ' => Some('e'),
            'ㄎ' => Some('d'),
            'ㄏ' => Some('c'),
            'ㄐ' => Some('r'),
            'ㄑ' => Some('f'),
            'ㄒ' => Some('v'),
            'ㄓ' => Some('5'),
            'ㄔ' => Some('t'),
            'ㄕ' => Some('g'),
            'ㄖ' => Some('b'),
            'ㄗ' => Some('y'),
            'ㄘ' => Some('h'),
            'ㄙ' => Some('n'),
            'ㄧ' => Some('u'),
            'ㄨ' => Some('j'),
            'ㄩ' => Some('m'),
            'ㄚ' => Some('8'),
            'ㄛ' => Some('i'),
            'ㄜ' => Some('k'),
            'ㄝ' => Some(','),
            'ㄞ' => Some('9'),
            'ㄟ' => Some('o'),
            'ㄠ' => Some('l'),
            'ㄡ' => Some('.'),
            'ㄢ' => Some('0'),
            'ㄣ' => Some('p'),
            'ㄤ' => Some(';'),
            'ㄥ' => Some('/'),
            'ㄦ' => Some('-'),
            'ˊ' if include_tones => Some('6'),
            'ˇ' if include_tones => Some('3'),
            'ˋ' if include_tones => Some('4'),
            '˙' if include_tones => Some('7'),
            _ => None,
        };
        if let Some(k) = key {
            out.push(k);
        }
    }
    out
}

/// Convert a raw Daqian keystroke string to readable Bopomofo preview symbols.
pub fn daqian_keys_to_preview(raw_keys: &str) -> String {
    let mut out = String::with_capacity(raw_keys.len() * 3);
    for ch in raw_keys.chars() {
        if let Some(tok) = daqian_key_to_token(ch.to_ascii_lowercase()) {
            if let Some(sym) = tok.to_char() {
                out.push(sym);
            }
        } else if ch == ' ' {
            out.push('ˉ');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Result of resolving a punctuation keystroke in Chinese mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PunctuationOutput {
    pub text: String,
    /// Optional auto-paired closing symbol (e.g. `」` when typing `「`), cursor moves left by `move_left_chars`.
    pub auto_pair_close: Option<String>,
}

/// Punctuation menu entries triggered by the `` ` `` leader key.
pub const LEADER_PUNCTUATION_ITEMS: &[(&str, &str)] = &[
    ("，", "逗號"),
    ("。", "句號"),
    ("、", "頓號"),
    ("？", "問號"),
    ("！", "驚嘆號"),
    ("：", "冒號"),
    ("；", "分號"),
    ("「」", "單引號"),
    ("『』", "雙引號"),
    ("（）", "全形括號"),
    ("《》", "書名號"),
    ("——", "破折號"),
    ("……", "刪節號"),
    ("～", "波浪號"),
    ("・", "間隔號"),
    ("【】", "方頭括號"),
];

/// Resolve smart punctuation according to the user-approved Daqian ergonomics:
/// - Non-conflicting keys `[` `]` `'` directly emit `「` `」` `、`
/// - Conflicting Daqian keys `,` `.` `/` `;` emit `，` `。` `？` `；`/`：` when combined with Shift or Ctrl
/// - Context-aware smart half-width: after an ASCII digit, `.` and `,` prefer half-width (e.g. `3.14`, `1,000`)
pub fn resolve_punctuation(
    base_key: char,
    shift: bool,
    ctrl: bool,
    prev_committed_char: Option<char>,
    auto_pair: bool,
) -> Option<PunctuationOutput> {
    let after_digit = prev_committed_char.is_some_and(|c| c.is_ascii_digit());

    // Ctrl + key overrides (classic Microsoft Bopomofo & Daqian compatibility)
    if ctrl && !shift {
        return match base_key {
            ',' => Some(PunctuationOutput {
                text: if after_digit { "," } else { "，" }.to_string(),
                auto_pair_close: None,
            }),
            '.' => Some(PunctuationOutput {
                text: if after_digit { "." } else { "。" }.to_string(),
                auto_pair_close: None,
            }),
            '/' => Some(PunctuationOutput {
                text: "？".to_string(),
                auto_pair_close: None,
            }),
            ';' => Some(PunctuationOutput {
                text: "；".to_string(),
                auto_pair_close: None,
            }),
            '\'' => Some(PunctuationOutput {
                text: "、".to_string(),
                auto_pair_close: None,
            }),
            _ => None,
        };
    }

    // Shift + key punctuation (works cleanly alongside Daqian `, . / ;`)
    if shift && !ctrl {
        return match base_key {
            ',' | '<' => Some(PunctuationOutput {
                text: if after_digit { "," } else { "，" }.to_string(),
                auto_pair_close: None,
            }),
            '.' | '>' => Some(PunctuationOutput {
                text: if after_digit { "." } else { "。" }.to_string(),
                auto_pair_close: None,
            }),
            '/' | '?' => Some(PunctuationOutput {
                text: "？".to_string(),
                auto_pair_close: None,
            }),
            ';' | ':' => Some(PunctuationOutput {
                text: "：".to_string(),
                auto_pair_close: None,
            }),
            '1' | '!' => Some(PunctuationOutput {
                text: "！".to_string(),
                auto_pair_close: None,
            }),
            '9' | '(' => Some(PunctuationOutput {
                text: "（".to_string(),
                auto_pair_close: auto_pair.then(|| "）".to_string()),
            }),
            '0' | ')' => Some(PunctuationOutput {
                text: "）".to_string(),
                auto_pair_close: None,
            }),
            '[' | '{' => Some(PunctuationOutput {
                text: "『".to_string(),
                auto_pair_close: auto_pair.then(|| "』".to_string()),
            }),
            ']' | '}' => Some(PunctuationOutput {
                text: "』".to_string(),
                auto_pair_close: None,
            }),
            '\'' | '"' => Some(PunctuationOutput {
                text: "「".to_string(),
                auto_pair_close: auto_pair.then(|| "」".to_string()),
            }),
            '-' | '_' => Some(PunctuationOutput {
                text: "——".to_string(),
                auto_pair_close: None,
            }),
            '`' | '~' => Some(PunctuationOutput {
                text: "～".to_string(),
                auto_pair_close: None,
            }),
            _ => None,
        };
    }

    // Direct non-conflicting keys in Chinese mode (not mapped to any Zhuyin symbol)
    if !shift && !ctrl {
        return match base_key {
            '[' => Some(PunctuationOutput {
                text: "「".to_string(),
                auto_pair_close: auto_pair.then(|| "」".to_string()),
            }),
            ']' => Some(PunctuationOutput {
                text: "」".to_string(),
                auto_pair_close: None,
            }),
            '\'' => Some(PunctuationOutput {
                text: "、".to_string(),
                auto_pair_close: None,
            }),
            _ => None,
        };
    }

    None
}
