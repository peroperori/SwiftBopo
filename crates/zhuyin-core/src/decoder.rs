use crate::binary_dict::BinaryDict;
use crate::bopomofo::{Syllable, Tone};
use crate::custom_dict::{CustomDict, custom_priority_boost};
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
    is_fuzzy: bool,
    is_typo: bool,
    custom_priority: Option<u8>,
}

impl WordEdge {
    #[inline]
    fn is_exact(&self) -> bool {
        !self.is_abbrev && !self.is_fuzzy && !self.is_typo
    }
}

#[derive(Debug, Clone)]
struct BeamState {
    score: f32,
    words: Vec<String>,
    syllables: Vec<Syllable>,
    boundaries: Vec<usize>,
    last_word: Option<String>,
    used_non_exact: bool,
    has_custom: bool,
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
    let empty_custom = CustomDict::in_memory();
    decode_with_custom(
        raw_keys,
        dict,
        user_dict,
        &empty_custom,
        prev_committed_word,
        fuzzy_cfg,
        tone_filter,
        max_candidates,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn decode_with_custom(
    raw_keys: &str,
    dict: &BinaryDict,
    user_dict: &UserDict,
    custom_dict: &CustomDict,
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
    let (word_edges, all_prefix_edges) =
        build_word_lattice(key_len, &syl_lattice, dict, user_dict, custom_dict, tone_filter);

    // Run Viterbi beam search across `word_edges` from 0 -> key_len
    let mut beams: Vec<Vec<BeamState>> = vec![Vec::new(); key_len + 1];
    beams[0].push(BeamState {
        score: 0.0,
        words: Vec::new(),
        syllables: Vec::new(),
        boundaries: Vec::new(),
        last_word: prev_committed_word.map(|s| s.to_string()),
        used_non_exact: false,
        has_custom: false,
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
                    has_custom: state.has_custom || edge.custom_priority.is_some(),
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
    let best_zh_has_custom = best_full_zh.is_some_and(|b| b.has_custom);

    let promote_english_first = tone_filter.is_none()
        && !best_zh_has_custom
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
    // `all_prefix_edges` retains every exact dictionary word/character (without Viterbi's per-span cap)
    // and already applies `tone_filter` before deduplicating heteronyms (破音字).
    let mut prefix_edges: Vec<&WordEdge> = all_prefix_edges.iter().collect();

    // Sort prefix words: custom priority words (1..=9) strictly precede normal words;
    // within custom words, sort strictly by priority 1 -> 9 (non-typo before typo).
    prefix_edges.sort_by(|a, b| {
        let a_tier = (a.is_typo, a.custom_priority.is_none(), a.custom_priority.unwrap_or(10));
        let b_tier = (b.is_typo, b.custom_priority.is_none(), b.custom_priority.unwrap_or(10));
        a_tier
            .cmp(&b_tier)
            .then_with(|| prefix_sort_score(b).total_cmp(&prefix_sort_score(a)))
    });

    // Always place matching custom priority prefix words before English mixed candidates
    for edge in prefix_edges.iter().filter(|e| e.custom_priority.is_some()) {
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

    for edge in prefix_edges.into_iter().filter(|e| e.custom_priority.is_none()) {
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
/// query the binary dictionary + user dictionary + custom priority dictionary to build word-level lattice edges.
///
/// Returns `(word_edges_for_viterbi, prefix_edges_for_track2)`:
/// - `word_edges_for_viterbi` retains a compact top-K per `(start, end)` span so Viterbi beam search stays fast.
/// - `prefix_edges_for_track2` retains **every** exact dictionary word/character starting at key index 0
///   (and applies `tone_filter` before deduplicating heteronyms) so no homophone character/word is ever dropped.
fn build_word_lattice(
    key_len: usize,
    syl_lattice: &[Vec<SyllableEdge>],
    dict: &BinaryDict,
    user_dict: &UserDict,
    custom_dict: &CustomDict,
    tone_filter: Option<Tone>,
) -> (Vec<Vec<WordEdge>>, Vec<WordEdge>) {
    let mut word_edges: Vec<Vec<WordEdge>> = vec![Vec::new(); key_len];
    let mut prefix_edges: Vec<WordEdge> = Vec::new();

    for start in 0..key_len {
        let mut best_by_key: HashMap<(usize, String), WordEdge> = HashMap::new();
        let mut filtered_prefix_by_key: Option<HashMap<(usize, String), WordEdge>> =
            if start == 0 && tone_filter.is_some() {
                Some(HashMap::new())
            } else {
                None
            };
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
            custom_dict,
            tone_filter,
            &mut best_by_key,
            filtered_prefix_by_key.as_mut(),
        );

        let sort_edges = |edges: &mut Vec<WordEdge>| {
            edges.sort_by(|a, b| {
                let a_tier = (a.is_typo, a.custom_priority.is_none(), a.custom_priority.unwrap_or(10));
                let b_tier = (b.is_typo, b.custom_priority.is_none(), b.custom_priority.unwrap_or(10));
                a_tier
                    .cmp(&b_tier)
                    .then_with(|| b.base_score.total_cmp(&a.base_score))
            });
        };

        // Retain top candidates per target span `end` so high-frequency 1-char homophones
        // never evict longer multi-char words or 3-6 char abbreviated phrases (e.g. ㄓㄓㄋㄔ -> 珍珠奶茶).
        let mut by_end: HashMap<usize, Vec<WordEdge>> = HashMap::new();
        for edge in best_by_key.into_values() {
            by_end.entry(edge.end).or_default().push(edge);
        }
        let mut list: Vec<WordEdge> = Vec::new();
        for (end_pos, mut group) in by_end {
            sort_edges(&mut group);
            let cap = if start == 0 && end_pos <= 4 {
                32
            } else if start == 0 || end_pos - start <= 2 {
                20
            } else {
                12
            };
            if start == 0 && tone_filter.is_none() {
                collect_prefix_group(&group, cap, &mut prefix_edges);
            }
            let custom_count = group.iter().filter(|e| e.custom_priority.is_some()).count();
            group.truncate(cap.max(custom_count));
            list.extend(group);
        }
        sort_edges(&mut list);
        word_edges[start] = list;

        if let Some(filtered_map) = filtered_prefix_by_key {
            let mut p_by_end: HashMap<usize, Vec<WordEdge>> = HashMap::new();
            for edge in filtered_map.into_values() {
                p_by_end.entry(edge.end).or_default().push(edge);
            }
            for (end_pos, mut group) in p_by_end {
                sort_edges(&mut group);
                let cap = if end_pos <= 4 { 32 } else { 20 };
                collect_prefix_group(&group, cap, &mut prefix_edges);
            }
        }
    }

    (word_edges, prefix_edges)
}

/// Retain **all** exact dictionary edges and custom-priority edges for Track 2 candidate browsing,
/// while bounding non-exact (fuzzy / abbreviated / typo) edges per span so noise never swamps results.
fn collect_prefix_group(sorted_group: &[WordEdge], non_exact_cap: usize, out: &mut Vec<WordEdge>) {
    let mut non_typo_extra = 0usize;
    let mut typo_extra = 0usize;
    let typo_cap = non_exact_cap.min(12);
    for edge in sorted_group {
        if edge.is_exact() || edge.custom_priority.is_some() {
            out.push(edge.clone());
        } else if edge.is_typo {
            if typo_extra < typo_cap {
                typo_extra += 1;
                out.push(edge.clone());
            }
        } else if non_typo_extra < non_exact_cap {
            non_typo_extra += 1;
            out.push(edge.clone());
        }
    }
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
    custom_dict: &CustomDict,
    tone_filter: Option<Tone>,
    out: &mut HashMap<(usize, String), WordEdge>,
    mut prefix_out: Option<&mut HashMap<(usize, String), WordEdge>>,
) {
    if !chain.is_empty() {
        emit_words_for_chain(
            root_start,
            cur_pos,
            chain,
            dict,
            user_dict,
            custom_dict,
            tone_filter,
            out,
            prefix_out.as_deref_mut(),
        );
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
            custom_dict,
            tone_filter,
            out,
            prefix_out.as_deref_mut(),
        );
        chain.pop();
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_words_for_chain(
    start: usize,
    end: usize,
    chain: &[&SyllableEdge],
    dict: &BinaryDict,
    user_dict: &UserDict,
    custom_dict: &CustomDict,
    tone_filter: Option<Tone>,
    out: &mut HashMap<(usize, String), WordEdge>,
    mut prefix_out: Option<&mut HashMap<(usize, String), WordEdge>>,
) {
    let any_abbrev = chain.iter().any(|e| e.kind == SyllableMatchKind::Abbrev);
    let any_typo = chain.iter().any(|e| e.kind == SyllableMatchKind::Typo);
    let any_fuzzy = chain.iter().any(|e| e.kind == SyllableMatchKind::Fuzzy);
    let all_exact = !any_abbrev && !any_typo && !any_fuzzy;
    let chain_penalty: f32 = chain.iter().map(|e| e.penalty).sum();
    // For exact dictionary lookups starting at key index 0, fetch every matching homophone/word
    // so common characters (e.g. ㄐㄧ -> 雞) and rare characters are never truncated out of the candidate list.
    let limit = if start == 0 && all_exact {
        usize::MAX
    } else if start == 0 && !any_abbrev && !any_typo {
        if chain.len() == 1 { 48 } else { 24 }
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
            let custom_prio = custom_dict.priority_for(entry.word, &entry.syllables);
            let score = if let Some(cp) = custom_prio {
                // Compress raw log_prob into a tiny tie-breaker so priority 1..=9 strictly dominates
                let tie_breaker = entry.log_prob.clamp(-16.0, 0.0) * 0.03 + user_boost * 0.03;
                custom_priority_boost(cp) + tie_breaker + chain_penalty + multi_char_bonus
            } else {
                entry.log_prob + chain_penalty + multi_char_bonus + user_boost
            };
            record_word_edge(
                out,
                prefix_out.as_deref_mut(),
                tone_filter,
                WordEdge {
                    _start: start,
                    end,
                    word: entry.word.to_string(),
                    syllables: entry.syllables,
                    base_score: score,
                    is_abbrev: false,
                    is_fuzzy: any_fuzzy,
                    is_typo: any_typo,
                    custom_priority: custom_prio,
                },
            );
        }

        // User-learned custom phrases / words
        for (word, syls, boost) in user_dict.lookup_syllables(&query_syls) {
            let custom_prio = custom_dict.priority_for(&word, &syls);
            let score = if let Some(cp) = custom_prio {
                custom_priority_boost(cp) + boost * 0.03 + chain_penalty + multi_char_bonus
            } else {
                -6.5 + boost + chain_penalty + multi_char_bonus
            };
            record_word_edge(
                out,
                prefix_out.as_deref_mut(),
                tone_filter,
                WordEdge {
                    _start: start,
                    end,
                    word,
                    syllables: syls,
                    base_score: score,
                    is_abbrev: false,
                    is_fuzzy: any_fuzzy,
                    is_typo: any_typo,
                    custom_priority: custom_prio,
                },
            );
        }

        // Explicit custom priority words (including out-of-vocabulary custom phrases)
        for (word, syls, prio) in custom_dict.lookup_syllables(&query_syls) {
            let score = custom_priority_boost(prio) - 0.15 + chain_penalty + multi_char_bonus;
            record_word_edge(
                out,
                prefix_out.as_deref_mut(),
                tone_filter,
                WordEdge {
                    _start: start,
                    end,
                    word,
                    syllables: syls,
                    base_score: score,
                    is_abbrev: false,
                    is_fuzzy: any_fuzzy,
                    is_typo: any_typo,
                    custom_priority: Some(prio),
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
            let custom_prio = custom_dict.priority_for(entry.word, &entry.syllables);
            let score = if let Some(cp) = custom_prio {
                let tie_breaker = entry.log_prob.clamp(-16.0, 0.0) * 0.03 + user_boost * 0.03;
                custom_priority_boost(cp)
                    + tie_breaker
                    + chain_penalty
                    + extra_abbrev_pen
                    + multi_char_bonus
            } else {
                entry.log_prob + chain_penalty + extra_abbrev_pen + multi_char_bonus + user_boost
            };
            record_word_edge(
                out,
                prefix_out.as_deref_mut(),
                tone_filter,
                WordEdge {
                    _start: start,
                    end,
                    word: entry.word.to_string(),
                    syllables: entry.syllables,
                    base_score: score,
                    is_abbrev: true,
                    is_fuzzy: any_fuzzy,
                    is_typo: any_typo,
                    custom_priority: custom_prio,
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
            let custom_prio = custom_dict.priority_for(&word, &syls);
            let score = if let Some(cp) = custom_prio {
                custom_priority_boost(cp)
                    + boost * 0.03
                    + chain_penalty
                    + extra_abbrev_pen
                    + multi_char_bonus
            } else {
                -6.5 + boost + chain_penalty + extra_abbrev_pen + multi_char_bonus
            };
            record_word_edge(
                out,
                prefix_out.as_deref_mut(),
                tone_filter,
                WordEdge {
                    _start: start,
                    end,
                    word,
                    syllables: syls,
                    base_score: score,
                    is_abbrev: true,
                    is_fuzzy: any_fuzzy,
                    is_typo: any_typo,
                    custom_priority: custom_prio,
                },
            );
        }

        for (word, syls, prio) in custom_dict.lookup_abbrev(&first_ids) {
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
            let score =
                custom_priority_boost(prio) - 0.15 + chain_penalty + extra_abbrev_pen + multi_char_bonus;
            record_word_edge(
                out,
                prefix_out.as_deref_mut(),
                tone_filter,
                WordEdge {
                    _start: start,
                    end,
                    word,
                    syllables: syls,
                    base_score: score,
                    is_abbrev: true,
                    is_fuzzy: any_fuzzy,
                    is_typo: any_typo,
                    custom_priority: Some(prio),
                },
            );
        }
    }
}

fn record_word_edge(
    viterbi_out: &mut HashMap<(usize, String), WordEdge>,
    prefix_out: Option<&mut HashMap<(usize, String), WordEdge>>,
    tone_filter: Option<Tone>,
    edge: WordEdge,
) {
    if let Some(p_out) = prefix_out
        && let Some(tf) = tone_filter
        && edge.syllables.first().is_some_and(|s| s.tone() == tf)
    {
        upsert_word_edge(p_out, edge.clone());
    }
    upsert_word_edge(viterbi_out, edge);
}

fn upsert_word_edge(map: &mut HashMap<(usize, String), WordEdge>, edge: WordEdge) {
    let key = (edge.end, edge.word.clone());
    match map.get_mut(&key) {
        Some(existing) => {
            let merged_prio = match (existing.custom_priority, edge.custom_priority) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            let should_replace = if existing.is_typo != edge.is_typo {
                !edge.is_typo
            } else {
                edge.base_score > existing.base_score
            };
            if should_replace {
                *existing = edge;
            }
            existing.custom_priority = merged_prio;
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

    #[test]
    fn custom_priority_orders_strictly_and_boosts_sentence() {
        let mut b = DictBuilder::new();
        b.add_word("你", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 50000.0);
        b.add_word("妳", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 3000.0);
        b.add_word("擬", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 1000.0);
        b.add_word("旎", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 100.0);
        b.add_word("好", Syllable::parse_sequence("ㄏㄠˇ", true).unwrap(), 20000.0);
        b.add_word("你好", Syllable::parse_sequence("ㄋㄧˇ ㄏㄠˇ", true).unwrap(), 40000.0);
        b.add_word("今天", Syllable::parse_sequence("ㄐㄧㄣ ㄊㄧㄢ", true).unwrap(), 20000.0);
        let dict = BinaryDict::from_bytes(b.build_bytes()).unwrap();

        let mut user = UserDict::in_memory();
        let ni3 = Syllable::parse_sequence("ㄋㄧˇ", true).unwrap();
        // Heavily train "你" in user_dict to confirm custom priority still wins
        for _ in 0..50 {
            user.record_word("你", &ni3);
        }

        let mut custom = CustomDict::in_memory();
        custom.upsert("擬", &ni3, 5);
        custom.upsert("妳", &ni3, 1);
        custom.upsert("旎", &ni3, 9);

        let cfg = FuzzyConfig::default();
        let keys = zhuyin_to_daqian_keys("ㄋㄧˇ", true);
        let res = decode_with_custom(&keys, &dict, &user, &custom, None, &cfg, None, 10);
        let texts: Vec<&str> = res.candidates.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts[0], "妳", "priority 1 should be #1, got {texts:?}");
        assert_eq!(texts[1], "擬", "priority 5 should be #2, got {texts:?}");
        assert_eq!(texts[2], "旎", "priority 9 should be #3, got {texts:?}");
        assert_eq!(texts[3], "你", "normal word should come after custom words, got {texts:?}");

        // Full-sentence continuous decoding should also pick 妳好 over 你好
        let sent_keys = zhuyin_to_daqian_keys("ㄋㄧˇㄏㄠˇ", true);
        let sent = decode_with_custom(&sent_keys, &dict, &user, &custom, None, &cfg, None, 10);
        assert_eq!(sent.candidates[0].text, "妳好");

        // Out-of-vocabulary custom phrase + reverse lookup check
        assert_eq!(
            dict.lookup_word_reading("妳好").unwrap(),
            Syllable::parse_sequence("ㄋㄧˇ ㄏㄠˇ", true).unwrap()
        );
        let oov_syls = Syllable::parse_sequence("ㄐㄧㄣ ㄊㄧㄢ", true).unwrap();
        custom.upsert("金天社", &oov_syls, 2);
        let jt_keys = zhuyin_to_daqian_keys("ㄐㄧㄣㄊㄧㄢ", false);
        let jt = decode_with_custom(&jt_keys, &dict, &user, &custom, None, &cfg, None, 10);
        assert_eq!(jt.candidates[0].text, "金天社");
    }

    #[test]
    fn preserves_all_exact_homophones_and_heteronym_tone_filter() {
        let mut b = DictBuilder::new();
        let tones = ["ㄐㄧ", "ㄐㄧˊ", "ㄐㄧˇ", "ㄐㄧˋ"];
        // Insert 60 distinct single-char homophones across all 4 tones (exceeding old 32 and 48 caps)
        for i in 0..60u32 {
            let ch = char::from_u32(0x4E00 + i).unwrap().to_string();
            let zh = tones[(i as usize) % 4];
            let weight = 50000.0 - (i as f64) * 500.0;
            b.add_word(ch, Syllable::parse_sequence(zh, true).unwrap(), weight);
        }
        // Add a specific low-ranked 1st-tone character (like 雞 ranked below 32)
        b.add_word("雞", Syllable::parse_sequence("ㄐㄧ", true).unwrap(), 100.0);
        // Add a heteronym (破音字): higher frequency in 3rd tone, lower frequency in 1st tone
        b.add_word("幾", Syllable::parse_sequence("ㄐㄧˇ", true).unwrap(), 45000.0);
        b.add_word("幾", Syllable::parse_sequence("ㄐㄧ", true).unwrap(), 200.0);

        let dict = BinaryDict::from_bytes(b.build_bytes()).unwrap();
        let user = UserDict::in_memory();
        let cfg = FuzzyConfig::default();

        // Toneless `ㄐㄧ` ("ru") must retain all 62 unique homophones including `雞`
        let res_all = decode("ru", &dict, &user, None, &cfg, None, 1024);
        assert!(
            res_all.candidates.iter().any(|c| c.text == "雞"),
            "雞 should not be truncated out of toneless candidates"
        );
        let last_char = char::from_u32(0x4E00 + 59).unwrap().to_string();
        assert!(
            res_all.candidates.iter().any(|c| c.text == last_char),
            "60th homophone should still be present"
        );

        // Filtering to 1st tone must include both `雞` AND heteronym `幾` (whose 3rd tone was higher)
        let res_t1 = decode("ru", &dict, &user, None, &cfg, Some(Tone::First), 1024);
        assert!(
            res_t1.candidates.iter().any(|c| c.text == "雞"),
            "雞 must appear under 1st-tone filter"
        );
        assert!(
            res_t1.candidates.iter().any(|c| c.text == "幾"),
            "heteronym 幾 must appear under 1st-tone filter without being shadowed by 3rd tone"
        );
        assert!(
            res_t1
                .candidates
                .iter()
                .all(|c| c.syllables.first().is_some_and(|s| s.tone() == Tone::First)),
            "all filtered candidates must have 1st tone"
        );
    }

    #[test]
    fn real_dict_ji_includes_chicken_and_full_homophones() {
        let dict_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/compiled/zhuyin.bin");
        if !dict_path.exists() {
            return;
        }
        let dict = BinaryDict::open_mmap(&dict_path).expect("open zhuyin.bin");
        let user = UserDict::in_memory();
        let cfg = FuzzyConfig::default();

        let res = decode("ru", &dict, &user, None, &cfg, None, 1024);
        let chicken_pos = res.candidates.iter().position(|c| c.text == "雞");
        assert!(
            chicken_pos.is_some(),
            "typing ㄐㄧ alone must include 雞 in candidates (total={})",
            res.candidates.len()
        );
        for ch in ["雞", "奇", "激", "跡", "飢", "稽", "磯", "擊"] {
            assert!(
                res.candidates.iter().any(|c| c.text == ch),
                "typing ㄐㄧ should include {ch}"
            );
        }

        // First-tone filter on ㄐㄧ should put 雞 on the first page and include heteronym 幾
        let res_t1 = decode("ru", &dict, &user, None, &cfg, Some(Tone::First), 1024);
        let chicken_t1 = res_t1.candidates.iter().position(|c| c.text == "雞");
        assert!(
            chicken_t1.is_some_and(|pos| pos < 10),
            "雞 should appear in top 10 under 1st-tone filter, got {chicken_t1:?}"
        );
        assert!(
            res_t1.candidates.iter().any(|c| c.text == "幾"),
            "heteronym 幾 (ㄐㄧ) should appear under 1st-tone filter"
        );
        assert!(
            res_t1.candidates.len() >= 100,
            "1st-tone ㄐㄧ should keep all ~106 dictionary characters, got {}",
            res_t1.candidates.len()
        );
    }
}
