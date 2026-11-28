use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum Initial {
    None = 0,
    B = 1,   // ㄅ
    P = 2,   // ㄆ
    M = 3,   // ㄇ
    F = 4,   // ㄈ
    D = 5,   // ㄉ
    T = 6,   // ㄊ
    N = 7,   // ㄋ
    L = 8,   // ㄌ
    G = 9,   // ㄍ
    K = 10,  // ㄎ
    H = 11,  // ㄏ
    J = 12,  // ㄐ
    Q = 13,  // ㄑ
    X = 14,  // ㄒ
    Zh = 15, // ㄓ
    Ch = 16, // ㄔ
    Sh = 17, // ㄕ
    R = 18,  // ㄖ
    Z = 19,  // ㄗ
    C = 20,  // ㄘ
    S = 21,  // ㄙ
}

impl Initial {
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::None),
            1 => Some(Self::B),
            2 => Some(Self::P),
            3 => Some(Self::M),
            4 => Some(Self::F),
            5 => Some(Self::D),
            6 => Some(Self::T),
            7 => Some(Self::N),
            8 => Some(Self::L),
            9 => Some(Self::G),
            10 => Some(Self::K),
            11 => Some(Self::H),
            12 => Some(Self::J),
            13 => Some(Self::Q),
            14 => Some(Self::X),
            15 => Some(Self::Zh),
            16 => Some(Self::Ch),
            17 => Some(Self::Sh),
            18 => Some(Self::R),
            19 => Some(Self::Z),
            20 => Some(Self::C),
            21 => Some(Self::S),
            _ => None,
        }
    }

    pub const fn from_char(c: char) -> Option<Self> {
        match c {
            'ㄅ' => Some(Self::B),
            'ㄆ' => Some(Self::P),
            'ㄇ' => Some(Self::M),
            'ㄈ' => Some(Self::F),
            'ㄉ' => Some(Self::D),
            'ㄊ' => Some(Self::T),
            'ㄋ' => Some(Self::N),
            'ㄌ' => Some(Self::L),
            'ㄍ' => Some(Self::G),
            'ㄎ' => Some(Self::K),
            'ㄏ' => Some(Self::H),
            'ㄐ' => Some(Self::J),
            'ㄑ' => Some(Self::Q),
            'ㄒ' => Some(Self::X),
            'ㄓ' => Some(Self::Zh),
            'ㄔ' => Some(Self::Ch),
            'ㄕ' => Some(Self::Sh),
            'ㄖ' => Some(Self::R),
            'ㄗ' => Some(Self::Z),
            'ㄘ' => Some(Self::C),
            'ㄙ' => Some(Self::S),
            _ => None,
        }
    }

    pub const fn to_char(self) -> Option<char> {
        match self {
            Self::None => None,
            Self::B => Some('ㄅ'),
            Self::P => Some('ㄆ'),
            Self::M => Some('ㄇ'),
            Self::F => Some('ㄈ'),
            Self::D => Some('ㄉ'),
            Self::T => Some('ㄊ'),
            Self::N => Some('ㄋ'),
            Self::L => Some('ㄌ'),
            Self::G => Some('ㄍ'),
            Self::K => Some('ㄎ'),
            Self::H => Some('ㄏ'),
            Self::J => Some('ㄐ'),
            Self::Q => Some('ㄑ'),
            Self::X => Some('ㄒ'),
            Self::Zh => Some('ㄓ'),
            Self::Ch => Some('ㄔ'),
            Self::Sh => Some('ㄕ'),
            Self::R => Some('ㄖ'),
            Self::Z => Some('ㄗ'),
            Self::C => Some('ㄘ'),
            Self::S => Some('ㄙ'),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum Medial {
    None = 0,
    I = 1,  // ㄧ
    U = 2,  // ㄨ
    Yu = 3, // ㄩ
}

impl Medial {
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::None),
            1 => Some(Self::I),
            2 => Some(Self::U),
            3 => Some(Self::Yu),
            _ => None,
        }
    }

    pub const fn from_char(c: char) -> Option<Self> {
        match c {
            'ㄧ' => Some(Self::I),
            'ㄨ' => Some(Self::U),
            'ㄩ' => Some(Self::Yu),
            _ => None,
        }
    }

    pub const fn to_char(self) -> Option<char> {
        match self {
            Self::None => None,
            Self::I => Some('ㄧ'),
            Self::U => Some('ㄨ'),
            Self::Yu => Some('ㄩ'),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum Final {
    None = 0,
    A = 1,    // ㄚ
    O = 2,    // ㄛ
    E = 3,    // ㄜ
    Eh = 4,   // ㄝ
    Ai = 5,   // ㄞ
    Ei = 6,   // ㄟ
    Ao = 7,   // ㄠ
    Ou = 8,   // ㄡ
    An = 9,   // ㄢ
    En = 10,  // ㄣ
    Ang = 11, // ㄤ
    Eng = 12, // ㄥ
    Er = 13,  // ㄦ
}

impl Final {
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::None),
            1 => Some(Self::A),
            2 => Some(Self::O),
            3 => Some(Self::E),
            4 => Some(Self::Eh),
            5 => Some(Self::Ai),
            6 => Some(Self::Ei),
            7 => Some(Self::Ao),
            8 => Some(Self::Ou),
            9 => Some(Self::An),
            10 => Some(Self::En),
            11 => Some(Self::Ang),
            12 => Some(Self::Eng),
            13 => Some(Self::Er),
            _ => None,
        }
    }

    pub const fn from_char(c: char) -> Option<Self> {
        match c {
            'ㄚ' => Some(Self::A),
            'ㄛ' => Some(Self::O),
            'ㄜ' => Some(Self::E),
            'ㄝ' => Some(Self::Eh),
            'ㄞ' => Some(Self::Ai),
            'ㄟ' => Some(Self::Ei),
            'ㄠ' => Some(Self::Ao),
            'ㄡ' => Some(Self::Ou),
            'ㄢ' => Some(Self::An),
            'ㄣ' => Some(Self::En),
            'ㄤ' => Some(Self::Ang),
            'ㄥ' => Some(Self::Eng),
            'ㄦ' => Some(Self::Er),
            _ => None,
        }
    }

    pub const fn to_char(self) -> Option<char> {
        match self {
            Self::None => None,
            Self::A => Some('ㄚ'),
            Self::O => Some('ㄛ'),
            Self::E => Some('ㄜ'),
            Self::Eh => Some('ㄝ'),
            Self::Ai => Some('ㄞ'),
            Self::Ei => Some('ㄟ'),
            Self::Ao => Some('ㄠ'),
            Self::Ou => Some('ㄡ'),
            Self::An => Some('ㄢ'),
            Self::En => Some('ㄣ'),
            Self::Ang => Some('ㄤ'),
            Self::Eng => Some('ㄥ'),
            Self::Er => Some('ㄦ'),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum Tone {
    /// No tone specified in user input (matches all tones).
    Unspecified = 0,
    /// First tone (陰平 / high level).
    First = 1,
    /// Second tone (陽平 / ˊ).
    Second = 2,
    /// Third tone (上聲 / ˇ).
    Third = 3,
    /// Fourth tone (去聲 / ˋ).
    Fourth = 4,
    /// Neutral tone (輕聲 / ˙).
    Neutral = 5,
}

impl Tone {
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Unspecified),
            1 => Some(Self::First),
            2 => Some(Self::Second),
            3 => Some(Self::Third),
            4 => Some(Self::Fourth),
            5 => Some(Self::Neutral),
            _ => None,
        }
    }

    pub const fn from_char(c: char) -> Option<Self> {
        match c {
            'ˊ' => Some(Self::Second),
            'ˇ' => Some(Self::Third),
            'ˋ' => Some(Self::Fourth),
            '˙' => Some(Self::Neutral),
            _ => None,
        }
    }

    pub const fn to_char(self) -> Option<char> {
        match self {
            Self::Unspecified | Self::First => None,
            Self::Second => Some('ˊ'),
            Self::Third => Some('ˇ'),
            Self::Fourth => Some('ˋ'),
            Self::Neutral => Some('˙'),
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Unspecified => "全部",
            Self::First => "一聲",
            Self::Second => "ˊ",
            Self::Third => "ˇ",
            Self::Fourth => "ˋ",
            Self::Neutral => "˙",
        }
    }
}

/// A single Bopomofo symbol or tone mark typed by a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BopomofoToken {
    Initial(Initial),
    Medial(Medial),
    Final(Final),
    Tone(Tone),
}

impl BopomofoToken {
    pub const fn from_char(c: char) -> Option<Self> {
        if let Some(i) = Initial::from_char(c) {
            return Some(Self::Initial(i));
        }
        if let Some(m) = Medial::from_char(c) {
            return Some(Self::Medial(m));
        }
        if let Some(f) = Final::from_char(c) {
            return Some(Self::Final(f));
        }
        if let Some(t) = Tone::from_char(c) {
            return Some(Self::Tone(t));
        }
        None
    }

    pub const fn to_char(self) -> Option<char> {
        match self {
            Self::Initial(i) => i.to_char(),
            Self::Medial(m) => m.to_char(),
            Self::Final(f) => f.to_char(),
            Self::Tone(t) => t.to_char(),
        }
    }

    /// Returns 1..=37 symbol ID for initials, medials, and finals; 0 for tones.
    pub const fn symbol_id(self) -> u8 {
        match self {
            Self::Initial(i) => i as u8,
            Self::Medial(m) => 21 + (m as u8),
            Self::Final(f) => 24 + (f as u8),
            Self::Tone(_) => 0,
        }
    }
}

/// Bit-packed Bopomofo syllable fitting in a single `u16`:
/// - bits 0..5: Initial (0..=21)
/// - bits 5..7: Medial (0..=3)
/// - bits 7..11: Final (0..=13)
/// - bits 11..14: Tone (0..=5)
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub struct Syllable(pub u16);

impl Syllable {
    const INITIAL_MASK: u16 = 0x001F;
    const MEDIAL_SHIFT: u16 = 5;
    const MEDIAL_MASK: u16 = 0x0003;
    const FINAL_SHIFT: u16 = 7;
    const FINAL_MASK: u16 = 0x000F;
    const TONE_SHIFT: u16 = 11;
    const TONE_MASK: u16 = 0x0007;
    const TONELESS_MASK: u16 = 0x07FF;

    pub const fn new(initial: Initial, medial: Medial, final_: Final, tone: Tone) -> Self {
        let bits = (initial as u16)
            | ((medial as u16) << Self::MEDIAL_SHIFT)
            | ((final_ as u16) << Self::FINAL_SHIFT)
            | ((tone as u16) << Self::TONE_SHIFT);
        Self(bits)
    }

    pub const fn from_raw(raw: u16) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u16 {
        self.0
    }

    pub const fn initial(self) -> Initial {
        match Initial::from_u8((self.0 & Self::INITIAL_MASK) as u8) {
            Some(v) => v,
            None => Initial::None,
        }
    }

    pub const fn medial(self) -> Medial {
        match Medial::from_u8(((self.0 >> Self::MEDIAL_SHIFT) & Self::MEDIAL_MASK) as u8) {
            Some(v) => v,
            None => Medial::None,
        }
    }

    pub const fn final_(self) -> Final {
        match Final::from_u8(((self.0 >> Self::FINAL_SHIFT) & Self::FINAL_MASK) as u8) {
            Some(v) => v,
            None => Final::None,
        }
    }

    pub const fn tone(self) -> Tone {
        match Tone::from_u8(((self.0 >> Self::TONE_SHIFT) & Self::TONE_MASK) as u8) {
            Some(v) => v,
            None => Tone::Unspecified,
        }
    }

    pub const fn is_empty(self) -> bool {
        (self.0 & Self::TONELESS_MASK) == 0
    }

    pub const fn with_tone(self, tone: Tone) -> Self {
        Self((self.0 & Self::TONELESS_MASK) | ((tone as u16) << Self::TONE_SHIFT))
    }

    /// Returns the 11-bit tone-agnostic syllable key.
    pub const fn toneless_key(self) -> u16 {
        self.0 & Self::TONELESS_MASK
    }

    /// Returns the first Bopomofo symbol ID (1..=37) used for abbreviated (簡拼) indexing.
    pub const fn first_symbol_id(self) -> u8 {
        let i = self.initial() as u8;
        if i != 0 {
            return i;
        }
        let m = self.medial() as u8;
        if m != 0 {
            return 21 + m;
        }
        let f = self.final_() as u8;
        if f != 0 {
            return 24 + f;
        }
        0
    }

    /// True if `self` (a dictionary syllable with explicit tone) satisfies `query`.
    pub const fn matches_query(self, query: Syllable) -> bool {
        if self.toneless_key() != query.toneless_key() {
            return false;
        }
        let qt = query.tone();
        matches!(qt, Tone::Unspecified) || (self.tone() as u8) == (qt as u8)
    }

    /// Parse a single Bopomofo syllable string such as `"ㄉㄚˋ"`, `"ㄐㄧㄚ"`, `"˙ㄉㄜ"`, or `"ㄉㄜ˙"`.
    /// When `default_first_tone` is true (e.g. parsing dictionary entries), omitted tone marks become `Tone::First`.
    pub fn parse(s: &str, default_first_tone: bool) -> Option<Self> {
        let mut initial = Initial::None;
        let mut medial = Medial::None;
        let mut final_ = Final::None;
        let mut tone = Tone::Unspecified;

        for ch in s.trim().chars() {
            if ch == ' ' || ch == 'ˉ' || ch == '1' {
                tone = Tone::First;
                continue;
            }
            match BopomofoToken::from_char(ch)? {
                BopomofoToken::Initial(i) => {
                    if initial != Initial::None {
                        return None;
                    }
                    initial = i;
                }
                BopomofoToken::Medial(m) => {
                    if medial != Medial::None {
                        return None;
                    }
                    medial = m;
                }
                BopomofoToken::Final(f) => {
                    if final_ != Final::None {
                        return None;
                    }
                    final_ = f;
                }
                BopomofoToken::Tone(t) => {
                    tone = t;
                }
            }
        }

        if initial == Initial::None && medial == Medial::None && final_ == Final::None {
            return None;
        }

        if default_first_tone && tone == Tone::Unspecified {
            tone = Tone::First;
        }

        Some(Self::new(initial, medial, final_, tone))
    }

    /// Parse a space-separated sequence of Bopomofo syllables (e.g. `"ㄉㄚˋ ㄐㄧㄚ ㄏㄠˇ"`).
    pub fn parse_sequence(s: &str, default_first_tone: bool) -> Option<Vec<Self>> {
        let mut out = Vec::new();
        for part in s.split_whitespace() {
            out.push(Self::parse(part, default_first_tone)?);
        }
        if out.is_empty() {
            None
        } else {
            Some(out)
        }
    }

    /// Lightweight phonotactic check for Mandarin syllables (prevents nonsensical splits during
    /// toneless continuous typing while allowing all standard + colloquial Taiwan syllables).
    pub const fn is_plausible_mandarin(self) -> bool {
        let i = self.initial();
        let m = self.medial();
        let f = self.final_();

        if matches!((i, m, f), (Initial::None, Medial::None, Final::None)) {
            return false;
        }

        // Bare initials are only standalone syllables for ㄓㄔㄕㄖㄗㄘㄙ
        if matches!(m, Medial::None) && matches!(f, Final::None) {
            return matches!(
                i,
                Initial::Zh
                    | Initial::Ch
                    | Initial::Sh
                    | Initial::R
                    | Initial::Z
                    | Initial::C
                    | Initial::S
            );
        }

        // ㄦ never takes initial or medial
        if matches!(f, Final::Er) {
            return matches!(i, Initial::None) && matches!(m, Medial::None);
        }

        // ㄐ ㄑ ㄒ only take ㄧ or ㄩ
        if matches!(i, Initial::J | Initial::Q | Initial::X) {
            return matches!(m, Medial::I | Medial::Yu);
        }

        // ㄅ ㄆ ㄇ ㄈ never take ㄩ
        if matches!(i, Initial::B | Initial::P | Initial::M | Initial::F)
            && matches!(m, Medial::Yu)
        {
            return false;
        }

        // ㄈ never takes ㄧ
        if matches!(i, Initial::F) && matches!(m, Medial::I) {
            return false;
        }

        // ㄍ ㄎ ㄏ ㄓ ㄔ ㄕ ㄖ ㄗ ㄘ ㄙ never take ㄧ or ㄩ
        if matches!(
            i,
            Initial::G
                | Initial::K
                | Initial::H
                | Initial::Zh
                | Initial::Ch
                | Initial::Sh
                | Initial::R
                | Initial::Z
                | Initial::C
                | Initial::S
        ) && matches!(m, Medial::I | Medial::Yu)
        {
            return false;
        }

        // ㄉ ㄊ never take ㄩ
        if matches!(i, Initial::D | Initial::T) && matches!(m, Medial::Yu) {
            return false;
        }

        // Medial + Final compatibility
        match m {
            Medial::None => true,
            Medial::I => matches!(
                f,
                Final::None
                    | Final::A
                    | Final::O
                    | Final::Eh
                    | Final::Ai
                    | Final::Ao
                    | Final::Ou
                    | Final::An
                    | Final::En
                    | Final::Ang
                    | Final::Eng
            ),
            Medial::U => matches!(
                f,
                Final::None
                    | Final::A
                    | Final::O
                    | Final::Ai
                    | Final::Ei
                    | Final::An
                    | Final::En
                    | Final::Ang
                    | Final::Eng
            ),
            Medial::Yu => matches!(
                f,
                Final::None | Final::Eh | Final::An | Final::En | Final::Eng
            ),
        }
    }

    pub fn to_zhuyin_string(self) -> String {
        let mut s = String::with_capacity(12);
        if self.tone() == Tone::Neutral {
            s.push('˙');
        }
        if let Some(c) = self.initial().to_char() {
            s.push(c);
        }
        if let Some(c) = self.medial().to_char() {
            s.push(c);
        }
        if let Some(c) = self.final_().to_char() {
            s.push(c);
        }
        if let Some(c) = self.tone().to_char()
            && self.tone() != Tone::Neutral
        {
            s.push(c);
        }
        s
    }
}

impl fmt::Display for Syllable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_zhuyin_string())
    }
}

impl fmt::Debug for Syllable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Syllable({})", self.to_zhuyin_string())
    }
}

/// Convert a symbol ID (1..=37) back to its display char.
pub const fn symbol_id_to_char(id: u8) -> Option<char> {
    if id >= 1 && id <= 21 {
        if let Some(i) = Initial::from_u8(id) {
            return i.to_char();
        }
    } else if id >= 22 && id <= 24 {
        if let Some(m) = Medial::from_u8(id - 21) {
            return m.to_char();
        }
    } else if id >= 25 && id <= 37 {
        if let Some(f) = Final::from_u8(id - 24) {
            return f.to_char();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_format_syllables() {
        let da = Syllable::parse("ㄉㄚˋ", true).unwrap();
        assert_eq!(da.initial(), Initial::D);
        assert_eq!(da.final_(), Final::A);
        assert_eq!(da.tone(), Tone::Fourth);
        assert_eq!(da.to_zhuyin_string(), "ㄉㄚˋ");
        assert_eq!(da.first_symbol_id(), Initial::D as u8);

        let de1 = Syllable::parse("˙ㄉㄜ", true).unwrap();
        let de2 = Syllable::parse("ㄉㄜ˙", true).unwrap();
        assert_eq!(de1, de2);
        assert_eq!(de1.tone(), Tone::Neutral);
        assert_eq!(de1.to_zhuyin_string(), "˙ㄉㄜ");

        let jia = Syllable::parse("ㄐㄧㄚ", true).unwrap();
        assert_eq!(jia.tone(), Tone::First);
        let jia_query = Syllable::parse("ㄐㄧㄚ", false).unwrap();
        assert_eq!(jia_query.tone(), Tone::Unspecified);
        assert!(jia.matches_query(jia_query));
    }
}
