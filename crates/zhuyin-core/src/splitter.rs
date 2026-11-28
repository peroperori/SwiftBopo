use crate::bopomofo::{BopomofoToken, Final, Initial, Medial, Syllable, Tone};
use crate::fuzzy::{FuzzyConfig, adjacent_daqian_keys, expand_fuzzy_syllable};
use crate::keymap::daqian_key_to_token;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyllableMatchKind {
    /// Exact phonetic sequence (with explicit tone or toneless).
    Exact,
    /// Single-symbol abbreviated match (簡拼, e.g. `ㄉ` standing for `ㄉㄚˋ`).
    Abbrev,
    /// Fuzzy phonetic substitution (e.g. `ㄢ <-> ㄤ`, `ㄓ <-> ㄗ`).
    Fuzzy,
    /// Adjacent physical key typo correction.
    Typo,
}

#[derive(Debug, Clone)]
pub struct SyllableEdge {
    pub start: usize,
    pub end: usize,
    /// Concrete syllable (for Exact/Fuzzy/Typo); for Abbrev, stores the lone symbol with tone Unspecified.
    pub syllable: Option<Syllable>,
    /// First symbol ID (1..=37) always populated for both full syllables and abbreviations.
    pub first_symbol_id: u8,
    pub kind: SyllableMatchKind,
    /// Log-score adjustment (0.0 for Exact, >0 for explicit tone match, <0 for Abbrev/Fuzzy/Typo).
    pub penalty: f32,
}

/// Build a multi-modal Syllable Lattice DAG over a raw Daqian keystroke string.
/// `edges_from[i]` contains all valid syllable edges starting at byte/char index `i`.
pub fn build_syllable_lattice(raw_keys: &str, fuzzy_cfg: &FuzzyConfig) -> Vec<Vec<SyllableEdge>> {
    let chars: Vec<char> = raw_keys.chars().map(|c| c.to_ascii_lowercase()).collect();
    let n = chars.len();
    let mut edges_from: Vec<Vec<SyllableEdge>> = vec![Vec::new(); n];

    for i in 0..n {
        let mut seen_syls: HashSet<(usize, u16, u8)> = HashSet::new();

        // 1. Parse exact syllables starting at index `i` (length 1..=4 keys: optional leading ˙, I, M, F, optional trailing tone)
        let exact_spans = parse_exact_spans(&chars, i);
        let has_exact_full = !exact_spans.is_empty();

        for (end, syl, had_explicit_tone) in exact_spans {
            let bonus = if had_explicit_tone { 0.45 } else { 0.0 };
            if seen_syls.insert((end, syl.raw(), 0)) {
                edges_from[i].push(SyllableEdge {
                    start: i,
                    end,
                    syllable: Some(syl),
                    first_symbol_id: syl.first_symbol_id(),
                    kind: SyllableMatchKind::Exact,
                    penalty: bonus,
                });
            }

            // 2. Fuzzy variants (ㄢ↔ㄤ, ㄣ↔ㄥ, ㄓ↔ㄗ, etc.)
            for (fuzzy_syl, pen) in expand_fuzzy_syllable(syl, fuzzy_cfg) {
                if seen_syls.insert((end, fuzzy_syl.raw(), 1)) {
                    edges_from[i].push(SyllableEdge {
                        start: i,
                        end,
                        syllable: Some(fuzzy_syl),
                        first_symbol_id: fuzzy_syl.first_symbol_id(),
                        kind: SyllableMatchKind::Fuzzy,
                        penalty: pen + bonus,
                    });
                }
            }
        }

        // 3. Single-symbol abbreviated edge (簡拼: e.g. `ㄉ` `ㄐ` `ㄏ` -> `大家好`)
        // Only emit if chars[i] is a phonetic symbol AND the next char is NOT an orphaned trailing tone
        if let Some(tok) = daqian_key_to_token(chars[i]) {
            let sym_id = tok.symbol_id();
            if sym_id > 0 {
                let next_is_tone = i + 1 < n && is_trailing_tone_key(chars[i + 1]);
                if !next_is_tone && seen_syls.insert((i + 1, sym_id as u16, 2)) {
                    edges_from[i].push(SyllableEdge {
                        start: i,
                        end: i + 1,
                        syllable: None,
                        first_symbol_id: sym_id,
                        kind: SyllableMatchKind::Abbrev,
                        penalty: -2.9,
                    });
                }
            }
        }

        // 4. Physical keyboard adjacent-key typo recovery (single-key substitution within window 2..=3)
        // Keeps search branching tightly controlled while rescuing common typos like `ㄉㄞㄐㄧㄚㄏㄠ` or `ㄉㄧㄣㄋㄠ`
        if fuzzy_cfg.adjacent_key_typo {
            let max_span = (n - i).min(4);
            // Try substituting one key in spans of length 2..=max_span (or length 1 if no exact full syllable)
            let min_span = if has_exact_full { 2 } else { 1 };
            for span_len in min_span..=max_span {
                let slice = &chars[i..i + span_len];
                for sub_pos in 0..span_len {
                    let orig = slice[sub_pos];
                    for &(neighbor, key_pen) in adjacent_daqian_keys(orig) {
                        let mut patched = slice.to_vec();
                        patched[sub_pos] = neighbor;
                        if let Some((syl, had_tone)) = parse_exact_slice(&patched) {
                            let end = i + span_len;
                            // Skip if exact match already covers this exact syllable
                            if seen_syls.contains(&(end, syl.raw(), 0)) {
                                continue;
                            }
                            if seen_syls.insert((end, syl.raw(), 3)) {
                                let pen = key_pen - 1.0 + if had_tone { 0.2 } else { 0.0 };
                                edges_from[i].push(SyllableEdge {
                                    start: i,
                                    end,
                                    syllable: Some(syl),
                                    first_symbol_id: syl.first_symbol_id(),
                                    kind: SyllableMatchKind::Typo,
                                    penalty: pen,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    edges_from
}

fn is_trailing_tone_key(ch: char) -> bool {
    matches!(ch, '6' | '3' | '4' | '7' | ' ')
}

/// Parse all valid exact Mandarin syllable spans starting at `start` (up to 4 keys long).
/// Returns `(end_idx, syllable, had_explicit_tone)`.
fn parse_exact_spans(chars: &[char], start: usize) -> Vec<(usize, Syllable, bool)> {
    let mut out = Vec::new();
    let max_end = (start + 4).min(chars.len());
    for end in (start + 1)..=max_end {
        let slice = &chars[start..end];
        if let Some((syl, had_tone)) = parse_exact_slice(slice) {
            // If there is a trailing tone right after `end` that wasn't consumed, still allow `end`
            // ONLY if the next char isn't a mandatory tone key (`6`,`3`,`4`,`7`,` `) — because a tone key
            // cannot start the next syllable (except leading `7` neutral tone).
            if end < chars.len() && matches!(chars[end], '6' | '3' | '4' | ' ') {
                continue;
            }
            out.push((end, syl, had_tone));
        }
    }
    out
}

/// Strictly parse an exact slice of Daqian keys into ONE valid Mandarin syllable in canonical order:
/// `[Optional leading 7 (˙)] [Initial?] [Medial?] [Final?] [Optional trailing tone 6/3/4/7/space]`
/// Enforces that symbols appear in strict Bopomofo order (`Initial -> Medial -> Final`) so keys from
/// two adjacent syllables never accidentally scramble into one.
fn parse_exact_slice(slice: &[char]) -> Option<(Syllable, bool)> {
    if slice.is_empty() {
        return None;
    }
    let mut idx = 0;
    let mut tone = Tone::Unspecified;
    let mut had_tone = false;

    // Optional leading neutral tone `7` (`˙`)
    if slice[0] == '7' && slice.len() > 1 {
        tone = Tone::Neutral;
        had_tone = true;
        idx = 1;
    }

    let mut initial = Initial::None;
    let mut medial = Medial::None;
    let mut final_ = Final::None;
    let mut stage = 0u8; // 0=before initial, 1=after initial, 2=after medial, 3=after final, 4=after tone

    while idx < slice.len() {
        let ch = slice[idx];
        if ch == ' ' {
            if stage == 0 || had_tone {
                return None;
            }
            tone = Tone::First;
            had_tone = true;
            stage = 4;
            idx += 1;
            continue;
        }
        let tok = daqian_key_to_token(ch)?;
        match tok {
            BopomofoToken::Initial(i) => {
                if stage >= 1 {
                    return None;
                }
                initial = i;
                stage = 1;
            }
            BopomofoToken::Medial(m) => {
                if stage >= 2 {
                    return None;
                }
                medial = m;
                stage = 2;
            }
            BopomofoToken::Final(f) => {
                if stage >= 3 {
                    return None;
                }
                final_ = f;
                stage = 3;
            }
            BopomofoToken::Tone(t) => {
                if stage == 0 || had_tone {
                    return None;
                }
                tone = t;
                had_tone = true;
                stage = 4;
            }
        }
        idx += 1;
    }

    let syl = Syllable::new(initial, medial, final_, tone);
    if !syl.is_plausible_mandarin() {
        return None;
    }
    Some((syl, had_tone))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::zhuyin_to_daqian_keys;

    #[test]
    fn splits_toneless_continuous_sentence() {
        // ㄉㄚㄐㄧㄚㄏㄠ -> 28ru8cl
        let keys = zhuyin_to_daqian_keys("ㄉㄚㄐㄧㄚㄏㄠ", false);
        assert_eq!(keys, "28ru8cl");
        let lattice = build_syllable_lattice(&keys, &FuzzyConfig::default());
        // Edge 0..2 should contain ㄉㄚ
        assert!(lattice[0].iter().any(|e| e.end == 2
            && e.syllable == Syllable::parse("ㄉㄚ", false)
            && e.kind == SyllableMatchKind::Exact));
        // Edge 2..5 should contain ㄐㄧㄚ
        assert!(lattice[2].iter().any(|e| e.end == 5
            && e.syllable == Syllable::parse("ㄐㄧㄚ", false)
            && e.kind == SyllableMatchKind::Exact));
        // Edge 5..7 should contain ㄏㄠ
        assert!(lattice[5].iter().any(|e| e.end == 7
            && e.syllable == Syllable::parse("ㄏㄠ", false)
            && e.kind == SyllableMatchKind::Exact));
    }

    #[test]
    fn splits_abbreviated_zhuyin() {
        // ㄉㄐㄏ -> 2rc
        let lattice = build_syllable_lattice("2rc", &FuzzyConfig::default());
        assert!(lattice[0]
            .iter()
            .any(|e| e.end == 1 && e.kind == SyllableMatchKind::Abbrev));
        assert!(lattice[1]
            .iter()
            .any(|e| e.end == 2 && e.kind == SyllableMatchKind::Abbrev));
        assert!(lattice[2]
            .iter()
            .any(|e| e.end == 3 && e.kind == SyllableMatchKind::Abbrev));
    }
}
