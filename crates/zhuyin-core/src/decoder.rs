use crate::binary_dict::BinaryDict;
use crate::bopomofo::{Syllable, Tone};
use crate::fuzzy::FuzzyConfig;
use crate::splitter::{SyllableEdge, SyllableMatchKind, build_syllable_lattice};
use crate::user_dict::UserDict;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const MAX_WORD_SYLLABLES: usize = 6;
const BEAM_WIDTH: usize = 14;
const SEGMENT_PENALTY: f32 = -1.35;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CandidateKind {
    /// Best full-sentence prediction covering the entire remaining keystroke buffer.
    FullSentence,
    /// Prefix multi-character or single-character Chinese word for progressive selection.
    PrefixWord,
    /// Mixed Chinese-English word candidate (e.g. `LINE`, `Google`, `AI`).
    EnglishMixed,
    /// Raw fallback ASCII keys.
    RawFallback,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub text: String,
    /// Number of characters in `raw_keys` consumed if this candidate is selected.
    pub consumed_keys: usize,
    /// Resolved syllables (empty for English/Raw candidates).
    pub syllables: Vec<Syllable>,
    /// Segmented preview boundaries (for rendering subtle dividers on full-sentence candidate).
    pub segments: Vec<String>,
    pub kind: CandidateKind,
    pub score: f32,
}

#[derive(Debug, Clone)]
pub struct DecodeResult {
    pub candidates: Vec<Candidate>,
    /// Best segmented preview string (e.g. `"大家｜好"`).
    pub best_segments: Vec<String>,
    /// Syllable segmentation boundaries (key indices) of the top hypothesis.
    pub best_key_boundaries: Vec<usize>,
}

#[derive(Debug, Clone)]
struct WordEdge {
    _start: usize,
    end: usize,
    word: String,
    syllables: Vec<Syllable>,
    base_score: f32,
    is_abbrev: bool,
    is_typo: bool,
}

#[derive(Debug, Clone)]
struct BeamState {
    score: f32,
    words: Vec<String>,
    syllables: Vec<Syllable>,
    boundaries: Vec<usize>,
    last_word: Option<String>,
    used_non_exact: bool,
}

/// Core Gboard-style Viterbi + Beam Search lattice decoder producing Dual-Track candidates:
/// - Track 1 (#1): Best full-sentence prediction
/// - Track 2 (#2..N): Prefix words (longest/highest-frequency first) + mixed English words
pub fn decode(
    raw_keys: &str,
    dict: &BinaryDict,
    user_dict: &UserDict,
    prev_committed_word: Option<&str>,
    fuzzy_cfg: &FuzzyConfig,
    tone_filter: Option<Tone>,
    max_candidates: usize,
) -> DecodeResult {
    let key_len = raw_keys.chars().count();
    if key_len == 0 {
        return DecodeResult {
            candidates: Vec::new(),
            best_segments: Vec::new(),
            best_key_boundaries: Vec::new(),
        };
    }

    let syl_lattice = build_syllable_lattice(raw_keys, fuzzy_cfg);
    let word_edges = build_word_lattice(key_len, &syl_lattice, dict, user_dict);

    // Run Viterbi beam search across `word_edges` from 0 -> key_len
    let mut beams: Vec<Vec<BeamState>> = vec![Vec::new(); key_len + 1];
    beams[0].push(BeamState {
        score: 0.0,
        words: Vec::new(),
        syllables: Vec::new(),
        boundaries: Vec::new(),
        last_word: prev_committed_word.map(|s| s.to_string()),
        used_non_exact: false,
    });

    for pos in 0..key_len {
        if beams[pos].is_empty() {
            continue;
        }
        // Keep top beams at `pos`
        let current_states = std::mem::take(&mut beams[pos]);
        for state in &current_states {
            for edge in &word_edges[pos] {
                let mut transition_bonus = 0.0_f32;
                if let Some(prev) = state.last_word.as_deref() {
                    if let Some(bg_lp) = dict.lookup_bigram(prev, &edge.word) {
                        transition_bonus += (bg_lp + 5.5).max(0.0) * 0.95;
                    }
                    transition_bonus += user_dict.bigram_boost(prev, &edge.word);
                }
                let next_score = state.score + edge.base_score + SEGMENT_PENALTY + transition_bonus;
                let mut next_words = state.words.clone();
                next_words.push(edge.word.clone());
                let mut next_syls = state.syllables.clone();
                next_syls.extend_from_slice(&edge.syllables);
                let mut next_bounds = state.boundaries.clone();
                next_bounds.push(edge.end);

                beams[edge.end].push(BeamState {
                    score: next_score,
                    words: next_words,
                    syllables: next_syls,
                    boundaries: next_bounds,
                    last_word: Some(edge.word.clone()),
                    used_non_exact: state.used_non_exact || edge.is_abbrev || edge.is_typo,
                });
            }
        }
        // Prune target buckets eagerly so beam size never explodes on long sentences
        for end_pos in (pos + 1)..=key_len {
            if beams[end_pos].len() > BEAM_WIDTH * 2 {
                prune_beam(&mut beams[end_pos], BEAM_WIDTH);
            }
        }
        beams[pos] = current_states;
    }

    prune_beam(&mut beams[key_len], BEAM_WIDTH);

    // Evaluate English mixed-input branch
    let eng_candidates = build_english_candidates(raw_keys, key_len, dict);

    let mut final_candidates: Vec<Candidate> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // Check if an exact English word clearly dominates (e.g. user typed "google" / "github" / "windows" / "rust"
    // where Zhuyin can only decode via abbreviated/typo edges or fragmented low-confidence splits)
    let best_full_zh = beams[key_len].first();
    let best_zh_score_per_key = best_full_zh
        .map(|b| b.score / (key_len as f32).max(1.0))
        .unwrap_or(-999.0);
    let best_zh_used_non_exact = best_full_zh.is_some_and(|b| b.used_non_exact);

    let promote_english_first = tone_filter.is_none()
        && eng_candidates.first().is_some_and(|e| {
            let exact = e.text.eq_ignore_ascii_case(raw_keys);
            exact && (best_full_zh.is_none() || best_zh_used_non_exact || best_zh_score_per_key < -5.8)
        });

    if promote_english_first
        && let Some(eng) = eng_candidates.first()
        && seen.insert(eng.text.clone())
    {
        final_candidates.push(eng.clone());
    }

    // Track 1: Full-sentence Viterbi prediction(s)
    if tone_filter.is_none() {
        for (idx, hyp) in beams[key_len].iter().take(2).enumerate() {
            let text = hyp.words.concat();
            if seen.insert(text.clone()) {
                final_candidates.push(Candidate {
                    text,
                    consumed_keys: key_len,
                    syllables: hyp.syllables.clone(),
                    segments: hyp.words.clone(),
                    kind: if idx == 0 && !promote_english_first {
                        CandidateKind::FullSentence
                    } else {
                        CandidateKind::FullSentence
                    },
                    score: hyp.score,
                });
            }
        }
    }

    // Track 2: Prefix candidates starting at key index 0 (for Gboard progressive selection)
    let mut prefix_edges: Vec<&WordEdge> = word_edges[0]
        .iter()
        .filter(|e| match tone_filter {
            Some(tf) => e.syllables.first().is_some_and(|s| s.tone() == tf),
            None => true,
        })
        .collect();

    // Sort prefix words: prioritize non-typo multi-char words & high-score exact single chars
    prefix_edges.sort_by(|a, b| {
        let a_rank = prefix_sort_score(a);
        let b_rank = prefix_sort_score(b);
        b_rank.total_cmp(&a_rank)
    });

    // Interleave top English mixed-input candidate(s) early if relevant (e.g. candidate #2 or #3)
    if !promote_english_first && tone_filter.is_none() {
        for eng in eng_candidates.iter().take(2) {
            if eng.text.eq_ignore_ascii_case(raw_keys) || key_len >= 3 {
                if seen.insert(eng.text.clone()) {
                    final_candidates.push(eng.clone());
                }
            }
        }
    }

    for edge in prefix_edges {
        if final_candidates.len() >= max_candidates {
            break;
        }
        if seen.insert(edge.word.clone()) {
            final_candidates.push(Candidate {
                text: edge.word.clone(),
                consumed_keys: edge.end,
                syllables: edge.syllables.clone(),
                segments: vec![edge.word.clone()],
                kind: CandidateKind::PrefixWord,
                score: edge.base_score,
            });
        }
    }

    // Add remaining English prefix completions
    if tone_filter.is_none() {
        for eng in eng_candidates {
            if final_candidates.len() >= max_candidates {
                break;
            }
            if seen.insert(eng.text.clone()) {
                final_candidates.push(eng);
            }
        }
    }

    // Always provide a raw ASCII fallback if no Chinese/English candidate matched the full buffer
    if final_candidates.is_empty() && tone_filter.is_none() {
        final_candidates.push(Candidate {
            text: raw_keys.to_string(),
            consumed_keys: key_len,
            syllables: Vec::new(),
            segments: vec![raw_keys.to_string()],
            kind: CandidateKind::RawFallback,
            score: -100.0,
        });
    }

    let (best_segments, best_key_boundaries) = if let Some(hyp) = beams[key_len].first() {
        (hyp.words.clone(), hyp.boundaries.clone())
    } else if let Some(first) = final_candidates.first() {
        (first.segments.clone(), vec![first.consumed_keys])
    } else {
        (vec![raw_keys.to_string()], vec![key_len])
    };

    DecodeResult {
        candidates: final_candidates,
        best_segments,
        best_key_boundaries,
    }
}

fn prefix_sort_score(e: &WordEdge) -> f32 {
    let char_count = e.syllables.len() as f32;
    // Gently favor longer exact words while letting very high-frequency single chars surface quickly
    let len_bonus = (char_count - 1.0) * 2.4;
    let abbrev_pen = if e.is_abbrev { -2.2 } else { 0.0 };
    let typo_pen = if e.is_typo { -3.5 } else { 0.0 };
    e.base_score + len_bonus + abbrev_pen + typo_pen
}

fn build_english_candidates(raw_keys: &str, key_len: usize, dict: &BinaryDict) -> Vec<Candidate> {
    if key_len < 2 || !raw_keys.bytes().all(|b| b.is_ascii_alphabetic() || b == b'\'' || b == b'-') {
        return Vec::new();
    }
    dict.lookup_english_prefix(raw_keys, 5)
        .into_iter()
        .map(|e| {
            let exact_bonus = if e.word.eq_ignore_ascii_case(raw_keys) {
                4.5
            } else {
                0.0
            };
            Candidate {
                text: e.word.to_string(),
                consumed_keys: key_len,
                syllables: Vec::new(),
                segments: vec![e.word.to_string()],
                kind: CandidateKind::EnglishMixed,
                score: e.log_prob + exact_bonus,
            }
        })
        .collect()
}

/// Enumerate syllable chains of length 1..=MAX_WORD_SYLLABLES from each starting index and
/// query the binary dictionary + user dictionary to build word-level lattice edges.
fn build_word_lattice(
    key_len: usize,
    syl_lattice: &[Vec<SyllableEdge>],
    dict: &BinaryDict,
    user_dict: &UserDict,
) -> Vec<Vec<WordEdge>> {
    let mut word_edges: Vec<Vec<WordEdge>> = vec![Vec::new(); key_len];

    for start in 0..key_len {
        let mut best_by_key: HashMap<(usize, String), WordEdge> = HashMap::new();
        let mut chain: Vec<&SyllableEdge> = Vec::with_capacity(MAX_WORD_SYLLABLES);
        dfs_chains(
            start,
            start,
            key_len,
            syl_lattice,
            &mut chain,
            0,
            0,
            dict,
            user_dict,
            &mut best_by_key,
        );

        // Retain top candidates per target span `end` so high-frequency 1-char homophones
        // never evict longer multi-char words or 3-6 char abbreviated phrases (e.g. ㄓㄓㄋㄔ -> 珍珠奶茶).
        let mut by_end: HashMap<usize, Vec<WordEdge>> = HashMap::new();
        for edge in best_by_key.into_values() {
            by_end.entry(edge.end).or_default().push(edge);
        }
        let mut list: Vec<WordEdge> = Vec::new();
        for (end_pos, mut group) in by_end {
            group.sort_by(|a, b| b.base_score.total_cmp(&a.base_score));
            let cap = if start == 0 && end_pos <= 4 {
                32
            } else if start == 0 || end_pos - start <= 2 {
                20
            } else {
                12
            };
            group.truncate(cap);
            list.extend(group);
        }
        list.sort_by(|a, b| b.base_score.total_cmp(&a.base_score));
        word_edges[start] = list;
    }

    word_edges
}

#[allow(clippy::too_many_arguments)]
fn dfs_chains<'a>(
    root_start: usize,
    cur_pos: usize,
    key_len: usize,
    syl_lattice: &'a [Vec<SyllableEdge>],
    chain: &mut Vec<&'a SyllableEdge>,
    typo_count: usize,
    fuzzy_count: usize,
    dict: &BinaryDict,
    user_dict: &UserDict,
    out: &mut HashMap<(usize, String), WordEdge>,
) {
    if !chain.is_empty() {
        emit_words_for_chain(root_start, cur_pos, chain, dict, user_dict, out);
    }
    if chain.len() >= MAX_WORD_SYLLABLES || cur_pos >= key_len {
        return;
    }

    for edge in &syl_lattice[cur_pos] {
        // Bound typo & fuzzy proliferation per word so decoding stays sub-millisecond
        let next_typo = typo_count + usize::from(edge.kind == SyllableMatchKind::Typo);
        let next_fuzzy = fuzzy_count + usize::from(edge.kind == SyllableMatchKind::Fuzzy);
        if next_typo > 1 || next_fuzzy > 2 {
            continue;
        }
        // Avoid mixing typos with abbreviations inside the same word
        if next_typo > 0 && edge.kind == SyllableMatchKind::Abbrev {
            continue;
        }
        chain.push(edge);
        dfs_chains(
            root_start,
            edge.end,
            key_len,
            syl_lattice,
            chain,
            next_typo,
            next_fuzzy,
            dict,
            user_dict,
            out,
        );
        chain.pop();
    }
}

fn emit_words_for_chain(
    start: usize,
    end: usize,
    chain: &[&SyllableEdge],
    dict: &BinaryDict,
    user_dict: &UserDict,
    out: &mut HashMap<(usize, String), WordEdge>,
) {
    let any_abbrev = chain.iter().any(|e| e.kind == SyllableMatchKind::Abbrev);
    let any_typo = chain.iter().any(|e| e.kind == SyllableMatchKind::Typo);
    let chain_penalty: f32 = chain.iter().map(|e| e.penalty).sum();
    let limit = if start == 0 && chain.len() == 1 && !any_abbrev && !any_typo {
        48
    } else if chain.len() == 1 {
        16
    } else {
        12
    };

    // Multi-char lexical bonus so valid dictionary phrases beat fragmented single-char paths
    let multi_char_bonus = if chain.len() >= 2 {
        (chain.len() as f32 - 1.0) * 1.15
    } else {
        0.0
    };

    if !any_abbrev {
        let query_syls: Vec<Syllable> = chain.iter().filter_map(|e| e.syllable).collect();
        if query_syls.len() != chain.len() {
            return;
        }

        // System dictionary lookup
        for entry in dict.lookup_syllables(&query_syls, limit) {
            let user_boost = user_dict.word_boost(entry.word, &entry.syllables);
            let score = entry.log_prob + chain_penalty + multi_char_bonus + user_boost;
            upsert_word_edge(
                out,
                WordEdge {
                    _start: start,
                    end,
                    word: entry.word.to_string(),
                    syllables: entry.syllables,
                    base_score: score,
                    is_abbrev: false,
                    is_typo: any_typo,
                },
            );
        }

        // User-learned custom phrases / words
        for (word, syls, boost) in user_dict.lookup_syllables(&query_syls) {
            let score = -6.5 + boost + chain_penalty + multi_char_bonus;
            upsert_word_edge(
                out,
                WordEdge {
                    _start: start,
                    end,
                    word,
                    syllables: syls,
                    base_score: score,
                    is_abbrev: false,
                    is_typo: any_typo,
                },
            );
        }
    } else {
        // Abbreviated (簡拼) or mixed full+abbrev lookup (e.g. `ㄉㄐㄏ` or `ㄉㄚㄐㄏ`)
        // Single-char abbrev only allowed when key_len is small or exact fallback, with stronger penalty
        let first_ids: Vec<u8> = chain.iter().map(|e| e.first_symbol_id).collect();
        let extra_abbrev_pen = if chain.len() == 1 { -2.4 } else { -0.4 };

        for entry in dict.lookup_abbrev(&first_ids, limit) {
            // Verify every non-abbrev syllable in the chain actually matches!
            let matches_full_parts = chain
                .iter()
                .zip(entry.syllables.iter())
                .all(|(edge, &ds)| match edge.syllable {
                    Some(qs) => ds.matches_query(qs),
                    None => true,
                });
            if !matches_full_parts {
                continue;
            }
            let user_boost = user_dict.word_boost(entry.word, &entry.syllables);
            let score =
                entry.log_prob + chain_penalty + extra_abbrev_pen + multi_char_bonus + user_boost;
            upsert_word_edge(
                out,
                WordEdge {
                    _start: start,
                    end,
                    word: entry.word.to_string(),
                    syllables: entry.syllables,
                    base_score: score,
                    is_abbrev: true,
                    is_typo: any_typo,
                },
            );
        }

        for (word, syls, boost) in user_dict.lookup_abbrev(&first_ids) {
            let matches_full_parts = chain
                .iter()
                .zip(syls.iter())
                .all(|(edge, &ds)| match edge.syllable {
                    Some(qs) => ds.matches_query(qs),
                    None => true,
                });
            if !matches_full_parts {
                continue;
            }
            let score = -6.5 + boost + chain_penalty + extra_abbrev_pen + multi_char_bonus;
            upsert_word_edge(
                out,
                WordEdge {
                    _start: start,
                    end,
                    word,
                    syllables: syls,
                    base_score: score,
                    is_abbrev: true,
                    is_typo: any_typo,
                },
            );
        }
    }
}

fn upsert_word_edge(map: &mut HashMap<(usize, String), WordEdge>, edge: WordEdge) {
    let key = (edge.end, edge.word.clone());
    match map.get_mut(&key) {
        Some(existing) => {
            if edge.base_score > existing.base_score {
                *existing = edge;
            }
        }
        None => {
            map.insert(key, edge);
        }
    }
}

fn prune_beam(beam: &mut Vec<BeamState>, width: usize) {
    beam.sort_by(|a, b| b.score.total_cmp(&a.score));
    // Deduplicate identical surface strings while keeping highest-scoring segmentation
    let mut seen_text: HashSet<String> = HashSet::new();
    beam.retain(|st| seen_text.insert(st.words.concat()));
    beam.truncate(width);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary_dict::DictBuilder;
    use crate::keymap::zhuyin_to_daqian_keys;

    fn sample_dict() -> BinaryDict {
        let mut b = DictBuilder::new();
        b.add_word("大家", Syllable::parse_sequence("ㄉㄚˋ ㄐㄧㄚ", true).unwrap(), 15000.0);
        b.add_word("大家好", Syllable::parse_sequence("ㄉㄚˋ ㄐㄧㄚ ㄏㄠˇ", true).unwrap(), 9000.0);
        b.add_word("好", Syllable::parse_sequence("ㄏㄠˇ", true).unwrap(), 12000.0);
        b.add_word("今天", Syllable::parse_sequence("ㄐㄧㄣ ㄊㄧㄢ", true).unwrap(), 14000.0);
        b.add_word("天氣", Syllable::parse_sequence("ㄊㄧㄢ ㄑㄧˋ", true).unwrap(), 10000.0);
        b.add_word("真好", Syllable::parse_sequence("ㄓㄣ ㄏㄠˇ", true).unwrap(), 6000.0);
        b.add_word("台灣", Syllable::parse_sequence("ㄊㄞˊ ㄨㄢ", true).unwrap(), 11000.0);
        b.add_word("電腦", Syllable::parse_sequence("ㄉㄧㄢˋ ㄋㄠˇ", true).unwrap(), 9500.0);
        b.add_bigram("今天", "天氣", 500.0);
        b.add_bigram("天氣", "真好", 400.0);
        b.add_english("Google", 10000.0);
        b.add_english("LINE", 12000.0);
        BinaryDict::from_bytes(b.build_bytes()).unwrap()
    }

    #[test]
    fn decodes_toneless_sentence_and_abbrev() {
        let dict = sample_dict();
        let user = UserDict::in_memory();
        let cfg = FuzzyConfig::default();

        // Toneless continuous: 今天天氣真好
        let keys = zhuyin_to_daqian_keys("ㄐㄧㄣㄊㄧㄢㄊㄧㄢㄑㄧㄓㄣㄏㄠ", false);
        let res = decode(&keys, &dict, &user, None, &cfg, None, 10);
        assert_eq!(res.candidates[0].text, "今天天氣真好");

        // Abbreviated 簡拼: ㄉㄐㄏ -> 大家好
        let res_abbr = decode("2rc", &dict, &user, None, &cfg, None, 10);
        assert_eq!(res_abbr.candidates[0].text, "大家好");

        // Fuzzy ㄣ/ㄥ: ㄐㄧㄥ ㄊㄧㄢ -> 今天
        let keys_fuzzy = zhuyin_to_daqian_keys("ㄐㄧㄥㄊㄧㄢ", false);
        let res_fuzzy = decode(&keys_fuzzy, &dict, &user, None, &cfg, None, 10);
        assert_eq!(res_fuzzy.candidates[0].text, "今天");

        // Mixed English: line -> LINE
        let res_eng = decode("line", &dict, &user, None, &cfg, None, 10);
        assert!(res_eng.candidates.iter().any(|c| c.text == "LINE"));
    }
}
