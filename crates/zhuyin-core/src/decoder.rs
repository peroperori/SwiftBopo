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
                    has_custom: state.has_custom || edge.custom_priority == Some(1),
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

    // Track 2: Prefix candidates starting at key index 0 (for Gboard progressive selection)
    // `all_prefix_edges` retains every exact dictionary word/character (without Viterbi's per-span cap)
    // and already applies `tone_filter` before deduplicating heteronyms (破音字).
    //
    // Custom priority words (1..=9) are pinned to their corresponding 1-based slot (index `priority - 1`)
    // in the candidate bar rather than unconditionally outranking system predictions:
    // - Priority 1 takes slot #1 (and boosts Viterbi).
    // - Priorities 2..=9 leave system predictions #1..(priority-1) intact and take slots #2..#9.
    let mut pinned_edges: Vec<&WordEdge> = all_prefix_edges
        .iter()
        .filter(|e| e.custom_priority.is_some())
        .collect();
    pinned_edges.sort_by(|a, b| {
        let a_prio = a.custom_priority.unwrap_or(10);
        let b_prio = b.custom_priority.unwrap_or(10);
        let a_partial = a.end < key_len;
        let b_partial = b.end < key_len;
        a_prio
            .cmp(&b_prio)
            .then_with(|| a_partial.cmp(&b_partial))
            .then_with(|| prefix_sort_score(b).total_cmp(&prefix_sort_score(a)))
    });

    let mut pinned_texts: HashSet<String> = HashSet::new();
    let mut dedup_pinned: Vec<&WordEdge> = Vec::new();
    for edge in pinned_edges {
        if pinned_texts.insert(edge.word.clone()) {
            dedup_pinned.push(edge);
        }
    }

    let has_full_sentence_candidate = tone_filter.is_none()
        && (promote_english_first
            || beams[key_len]
                .iter()
                .take(2)
                .any(|h| !pinned_texts.contains(&h.words.concat())));

    let mut pinned_slots: Vec<(usize, Candidate)> = dedup_pinned
        .into_iter()
        .map(|edge| {
            let prio = edge.custom_priority.unwrap_or(9);
            let raw_idx = (prio as usize).saturating_sub(1);
            // A shorter prefix custom word (e.g. `妳` while typing `ㄋㄧˇㄏㄠˇ`) should never
            // displace a full-sentence prediction (`妳好` / `你好`) from slot #1.
            let target_idx = if edge.end < key_len && has_full_sentence_candidate {
                raw_idx.max(1)
            } else {
                raw_idx
            };
            (
                target_idx,
                Candidate {
                    text: edge.word.clone(),
                    consumed_keys: edge.end,
                    syllables: edge.syllables.clone(),
                    segments: vec![edge.word.clone()],
                    kind: CandidateKind::PrefixWord,
                    score: edge.base_score,
                },
            )
        })
        .collect();
    pinned_slots.sort_by_key(|(target_idx, _)| *target_idx);

    let mut normal_candidates: Vec<Candidate> = Vec::new();
    let mut seen: HashSet<String> = pinned_texts;

    if promote_english_first
        && let Some(eng) = eng_candidates.first()
        && seen.insert(eng.text.clone())
    {
        normal_candidates.push(eng.clone());
    }

    // Track 1: Full-sentence Viterbi prediction(s)
    if tone_filter.is_none() {
        for hyp in beams[key_len].iter().take(2) {
            let text = hyp.words.concat();
            if seen.insert(text.clone()) {
                normal_candidates.push(Candidate {
                    text,
                    consumed_keys: key_len,
                    syllables: hyp.syllables.clone(),
                    segments: hyp.words.clone(),
                    kind: CandidateKind::FullSentence,
                    score: hyp.score,
                });
            }
        }
    }

    // Interleave top English mixed-input candidate(s) early if relevant (e.g. candidate #2 or #3)
    if !promote_english_first && tone_filter.is_none() {
        for eng in eng_candidates.iter().take(2) {
            if eng.text.eq_ignore_ascii_case(raw_keys) || key_len >= 3 {
                if seen.insert(eng.text.clone()) {
                    normal_candidates.push(eng.clone());
                }
            }
        }
    }

    let mut normal_prefix_edges: Vec<&WordEdge> = all_prefix_edges
        .iter()
        .filter(|e| e.custom_priority.is_none())
        .collect();
    // Prioritize complete exact matches of the full pending key buffer before fuzzy,
    // abbreviated, partial-prefix, or typo matches — so typing an exact reading like `ㄙㄨㄟˋ`
    // always surfaces `歲/碎/穗/遂` before partial or fuzzy prefixes (`四/絲/速/是/書/恕`).
    let prefix_tier = |e: &WordEdge| -> u8 {
        if e.is_typo {
            if e.end == key_len { 4 } else { 5 }
        } else if e.end == key_len {
            if e.is_exact() { 0 } else { 1 }
        } else if e.is_exact() {
            2
        } else {
            3
        }
    };
    normal_prefix_edges.sort_by(|a, b| {
        prefix_tier(a)
            .cmp(&prefix_tier(b))
            .then_with(|| prefix_sort_score(b).total_cmp(&prefix_sort_score(a)))
    });

    for edge in normal_prefix_edges {
        if normal_candidates.len() >= max_candidates {
            break;
        }
        if seen.insert(edge.word.clone()) {
            normal_candidates.push(Candidate {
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
            if normal_candidates.len() >= max_candidates {
                break;
            }
            if seen.insert(eng.text.clone()) {
                normal_candidates.push(eng);
            }
        }
    }

    // Merge normal system predictions with custom-pinned slots so each custom word lands at
    // its configured 1..=9 candidate bar position (falling back gracefully if fewer normal
    // candidates exist or when multiple custom words share a priority).
    let mut final_candidates: Vec<Candidate> =
        Vec::with_capacity(max_candidates.min(normal_candidates.len() + pinned_slots.len()));
    let mut norm_iter = normal_candidates.into_iter().peekable();
    let mut pin_iter = pinned_slots.into_iter().peekable();

    while final_candidates.len() < max_candidates {
        let cur_idx = final_candidates.len();
        if let Some(&(target_idx, _)) = pin_iter.peek()
            && (target_idx <= cur_idx || norm_iter.peek().is_none())
        {
            if let Some((_, cand)) = pin_iter.next() {
                final_candidates.push(cand);
            }
        } else if let Some(cand) = norm_iter.next() {
            final_candidates.push(cand);
        } else {
            break;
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

    let (best_segments, best_key_boundaries) = if let Some(first) = final_candidates.first() {
        if let Some(hyp) = beams[key_len].first()
            && hyp.words.concat() == first.text
        {
            (hyp.words.clone(), hyp.boundaries.clone())
        } else {
            (first.segments.clone(), vec![first.consumed_keys])
        }
    } else if let Some(hyp) = beams[key_len].first() {
        (hyp.words.clone(), hyp.boundaries.clone())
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
    // Gently favor longer exact words & fuller key spans while letting high-frequency chars surface quickly
    let len_bonus = (char_count - 1.0) * 2.4;
    let span_bonus = (e.end as f32) * 0.45;
    let abbrev_pen = if e.is_abbrev { -2.2 } else { 0.0 };
    let typo_pen = if e.is_typo { -3.5 } else { 0.0 };
    e.base_score + len_bonus + span_bonus + abbrev_pen + typo_pen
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
    // Only exact matches (and multi-char abbreviations like ㄊㄨㄐㄊ) are eligible for custom
    // priority slot pinning so typo/fuzzy/1-char-abbrev guesses never hijack slots 1..=9 of other readings.
    let allow_custom_pin = !any_typo && !any_fuzzy && (!any_abbrev || chain.len() >= 2);
    // User habit memory should only boost exact/abbrev matches, never fuzzy or typo fallbacks,
    // so frequently used fuzzy neighbors (e.g. 是/書/恕/睡) cannot outrank exact readings (e.g. ㄙㄨㄟˋ).
    let allow_user_boost = !any_fuzzy && !any_typo;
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
        let dict_entries = dict.lookup_syllables(&query_syls, limit);
        let mut seen_dict_words: HashSet<&str> = HashSet::new();
        for entry in &dict_entries {
            if allow_user_boost && user_dict.word_count() > 0 {
                seen_dict_words.insert(entry.word);
            }
            let user_boost = if allow_user_boost {
                user_dict.word_boost(entry.word, &entry.syllables)
            } else {
                0.0
            };
            let custom_prio = if allow_custom_pin {
                custom_dict.priority_for(entry.word, &entry.syllables)
            } else {
                None
            };
            // Only Priority 1 overrides system Viterbi predictions; Priorities 2..=9 retain normal
            // Viterbi scoring and are placed into their corresponding candidate bar slot (2..=9).
            let score = if custom_prio == Some(1) {
                let tie_breaker = entry.log_prob.clamp(-16.0, 0.0) * 0.03 + user_boost * 0.03;
                custom_priority_boost(1) + tie_breaker + chain_penalty + multi_char_bonus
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
                    syllables: entry.syllables.clone(),
                    base_score: score,
                    is_abbrev: false,
                    is_fuzzy: any_fuzzy,
                    is_typo: any_typo,
                    custom_priority: custom_prio,
                },
            );
        }

        // User-learned out-of-vocabulary phrases / words (自造詞).
        // Skip words already emitted from `dict` above so their real `log_prob + user_boost`
        // is never overwritten by an inflated flat baseline.
        if allow_user_boost {
            for (word, syls, boost) in user_dict.lookup_syllables(&query_syls) {
                if seen_dict_words.contains(word.as_str()) {
                    continue;
                }
                let custom_prio = if allow_custom_pin {
                    custom_dict.priority_for(&word, &syls)
                } else {
                    None
                };
                let score = if custom_prio == Some(1) {
                    custom_priority_boost(1) + boost * 0.03 + chain_penalty + multi_char_bonus
                } else {
                    -10.2 + boost + chain_penalty + multi_char_bonus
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
        }

        // Explicit custom priority words (including out-of-vocabulary custom phrases)
        for (word, syls, prio) in custom_dict.lookup_syllables(&query_syls) {
            let effective_prio = allow_custom_pin.then_some(prio);
            let score = if effective_prio == Some(1) {
                custom_priority_boost(1) - 0.15 + chain_penalty + multi_char_bonus
            } else {
                -11.0 + chain_penalty + multi_char_bonus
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
                    custom_priority: effective_prio,
                },
            );
        }
    } else {
        // Abbreviated (簡拼) or mixed full+abbrev lookup (e.g. `ㄉㄐㄏ` or `ㄉㄚㄐㄏ`)
        // Single-char abbrev only allowed when key_len is small or exact fallback, with stronger penalty
        let first_ids: Vec<u8> = chain.iter().map(|e| e.first_symbol_id).collect();
        let extra_abbrev_pen = if chain.len() == 1 { -2.4 } else { -0.4 };

        let dict_entries = dict.lookup_abbrev(&first_ids, limit);
        let mut seen_dict_words: HashSet<&str> = HashSet::new();
        for entry in &dict_entries {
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
            if allow_user_boost && user_dict.word_count() > 0 {
                seen_dict_words.insert(entry.word);
            }
            let user_boost = if allow_user_boost {
                user_dict.word_boost(entry.word, &entry.syllables)
            } else {
                0.0
            };
            let custom_prio = if allow_custom_pin {
                custom_dict.priority_for(entry.word, &entry.syllables)
            } else {
                None
            };
            let score = if custom_prio == Some(1) {
                let tie_breaker = entry.log_prob.clamp(-16.0, 0.0) * 0.03 + user_boost * 0.03;
                custom_priority_boost(1)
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
                    syllables: entry.syllables.clone(),
                    base_score: score,
                    is_abbrev: true,
                    is_fuzzy: any_fuzzy,
                    is_typo: any_typo,
                    custom_priority: custom_prio,
                },
            );
        }

        if allow_user_boost {
            for (word, syls, boost) in user_dict.lookup_abbrev(&first_ids) {
                if seen_dict_words.contains(word.as_str()) {
                    continue;
                }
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
                let custom_prio = if allow_custom_pin {
                    custom_dict.priority_for(&word, &syls)
                } else {
                    None
                };
                let score = if custom_prio == Some(1) {
                    custom_priority_boost(1)
                        + boost * 0.03
                        + chain_penalty
                        + extra_abbrev_pen
                        + multi_char_bonus
                } else {
                    -10.2 + boost + chain_penalty + extra_abbrev_pen + multi_char_bonus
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
            let effective_prio = allow_custom_pin.then_some(prio);
            let score = if effective_prio == Some(1) {
                custom_priority_boost(1) - 0.15 + chain_penalty + extra_abbrev_pen + multi_char_bonus
            } else {
                -11.0 + chain_penalty + extra_abbrev_pen + multi_char_bonus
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
                    custom_priority: effective_prio,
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
    fn custom_priority_pins_to_corresponding_slots_without_overriding_system() {
        let mut b = DictBuilder::new();
        b.add_word("你", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 50000.0);
        b.add_word("泥", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 20000.0);
        b.add_word("妮", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 15000.0);
        b.add_word("匿", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 12000.0);
        b.add_word("膩", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 9000.0);
        b.add_word("溺", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 7000.0);
        b.add_word("睨", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 5000.0);
        b.add_word("妳", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 3000.0);
        b.add_word("擬", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 1000.0);
        b.add_word("旎", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 100.0);
        b.add_word("好", Syllable::parse_sequence("ㄏㄠˇ", true).unwrap(), 20000.0);
        b.add_word("你好", Syllable::parse_sequence("ㄋㄧˇ ㄏㄠˇ", true).unwrap(), 40000.0);
        b.add_word("今天", Syllable::parse_sequence("ㄐㄧㄣ ㄊㄧㄢ", true).unwrap(), 20000.0);
        let dict = BinaryDict::from_bytes(b.build_bytes()).unwrap();

        let mut user = UserDict::in_memory();
        let ni3 = Syllable::parse_sequence("ㄋㄧˇ", true).unwrap();
        // Heavily train "你" in user_dict to confirm priority 1 still wins slot #1
        for _ in 0..50 {
            user.record_word("你", &ni3);
        }

        let cfg = FuzzyConfig::default();
        let keys = zhuyin_to_daqian_keys("ㄋㄧˇ", true);
        let sent_keys = zhuyin_to_daqian_keys("ㄋㄧˇㄏㄠˇ", true);

        // Case 1: Priority 3 only -> system predictions keep #1 and #2, custom word lands at #3
        let mut custom_p3 = CustomDict::in_memory();
        custom_p3.upsert("擬", &ni3, 3);
        let res_p3 = decode_with_custom(&keys, &dict, &user, &custom_p3, None, &cfg, None, 10);
        let texts_p3: Vec<&str> = res_p3.candidates.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts_p3[0], "你", "system #1 should stay at #1, got {texts_p3:?}");
        assert_eq!(texts_p3[1], "泥", "system #2 should stay at #2, got {texts_p3:?}");
        assert_eq!(texts_p3[2], "擬", "priority 3 should land at slot #3, got {texts_p3:?}");

        // Priority 2..=9 must NOT hijack full-sentence Viterbi prediction (`你好` stays #1)
        let mut custom_p2 = CustomDict::in_memory();
        custom_p2.upsert("妳", &ni3, 2);
        let sent_p2 = decode_with_custom(&sent_keys, &dict, &user, &custom_p2, None, &cfg, None, 10);
        assert_eq!(
            sent_p2.candidates[0].text, "你好",
            "priority 2 must not override full-sentence system prediction"
        );
        assert_eq!(
            sent_p2.candidates[1].text, "妳",
            "priority 2 prefix word should appear at slot #2"
        );

        // Case 2: Multiple priorities (1, 5, 9) -> each lands at exact 1-based slot #1, #5, #9
        let mut custom = CustomDict::in_memory();
        custom.upsert("擬", &ni3, 5);
        custom.upsert("妳", &ni3, 1);
        custom.upsert("旎", &ni3, 9);

        let res = decode_with_custom(&keys, &dict, &user, &custom, None, &cfg, None, 10);
        let texts: Vec<&str> = res.candidates.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts[0], "妳", "priority 1 should be #1, got {texts:?}");
        assert_eq!(texts[1], "你", "system #1 should fill slot #2, got {texts:?}");
        assert_eq!(texts[2], "泥", "system #2 should fill slot #3, got {texts:?}");
        assert_eq!(texts[3], "妮", "system #3 should fill slot #4, got {texts:?}");
        assert_eq!(texts[4], "擬", "priority 5 should land at slot #5, got {texts:?}");
        assert_eq!(texts[8], "旎", "priority 9 should land at slot #9, got {texts:?}");

        // Priority 1 should still boost full-sentence continuous decoding (`妳好` over `你好`)
        let sent = decode_with_custom(&sent_keys, &dict, &user, &custom, None, &cfg, None, 10);
        assert_eq!(sent.candidates[0].text, "妳好");

        // Out-of-vocabulary custom phrase at Priority 2 -> system prediction `今天` stays #1, `金天社` lands at #2
        assert_eq!(
            dict.lookup_word_reading("妳好").unwrap(),
            Syllable::parse_sequence("ㄋㄧˇ ㄏㄠˇ", true).unwrap()
        );
        let oov_syls = Syllable::parse_sequence("ㄐㄧㄣ ㄊㄧㄢ", true).unwrap();
        custom.upsert("金天社", &oov_syls, 2);
        let jt_keys = zhuyin_to_daqian_keys("ㄐㄧㄣㄊㄧㄢ", false);
        let jt = decode_with_custom(&jt_keys, &dict, &user, &custom, None, &cfg, None, 10);
        assert_eq!(jt.candidates[0].text, "今天", "system prediction should stay #1 for priority 2 OOV");
        assert_eq!(jt.candidates[1].text, "金天社", "priority 2 OOV should land at slot #2");

        // Promoting OOV custom phrase to Priority 1 -> `金天社` takes #1, `今天` moves to #2
        custom.upsert("金天社", &oov_syls, 1);
        let jt1 = decode_with_custom(&jt_keys, &dict, &user, &custom, None, &cfg, None, 10);
        assert_eq!(jt1.candidates[0].text, "金天社");
        assert_eq!(jt1.candidates[1].text, "今天");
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

        // Pinning `雞` (ㄐㄧ) to Priority 3 must place it at slot #3 without hijacking #1/#2 or `手機`
        let mut custom = CustomDict::in_memory();
        let ji1 = Syllable::parse_sequence("ㄐㄧ", true).unwrap();
        custom.upsert("雞", &ji1, 3);
        let res_p3 = decode_with_custom("ru", &dict, &user, &custom, None, &cfg, None, 1024);
        assert_eq!(res_p3.candidates[0].text, "機");
        assert_eq!(res_p3.candidates[1].text, "及");
        assert_eq!(res_p3.candidates[2].text, "雞");

        let shouji_keys = zhuyin_to_daqian_keys("ㄕㄡㄐㄧ", false);
        let res_shouji =
            decode_with_custom(&shouji_keys, &dict, &user, &custom, None, &cfg, None, 1024);
        assert_eq!(
            res_shouji.candidates[0].text, "手機",
            "priority 3 雞 must not hijack 手機 into 手雞"
        );
    }

    #[test]
    fn exact_full_syllable_outranks_learned_partial_and_fuzzy_words() {
        let dict_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/compiled/zhuyin.bin");
        if !dict_path.exists() {
            return;
        }
        let dict = BinaryDict::open_mmap(&dict_path).expect("open zhuyin.bin");
        let mut user = UserDict::in_memory();

        // Heavily train partial prefixes and fuzzy neighbors (`是`, `速`, `絲`, `恕`, `書`, `睡`, `四`, `位`)
        for (word, zh) in [
            ("是", "ㄕˋ"),
            ("速", "ㄙㄨˋ"),
            ("絲", "ㄙ"),
            ("恕", "ㄕㄨˋ"),
            ("書", "ㄕㄨ"),
            ("睡", "ㄕㄨㄟˋ"),
            ("四", "ㄙˋ"),
            ("位", "ㄨㄟˋ"),
        ] {
            let syls = Syllable::parse_sequence(zh, true).unwrap();
            for _ in 0..30 {
                user.record_word(word, &syls);
            }
        }

        let cfg = FuzzyConfig::default();
        let keys = zhuyin_to_daqian_keys("ㄙㄨㄟˋ", true); // njo4
        let res = decode(&keys, &dict, &user, None, &cfg, None, 1024);
        let top10: Vec<&str> = res.candidates.iter().take(10).map(|c| c.text.as_str()).collect();

        assert_eq!(
            top10[0], "歲",
            "exact full syllable ㄙㄨㄟˋ should put 歲 first, got {top10:?}"
        );
        for expected in ["歲", "碎", "穗", "遂"] {
            assert!(
                top10.contains(&expected),
                "exact ㄙㄨㄟˋ match {expected} must appear in top 10, got {top10:?}"
            );
        }
        for intruder in ["是", "速", "絲", "恕", "書", "睡"] {
            assert!(
                !top10.contains(&intruder),
                "partial/fuzzy learned word {intruder} must not outrank exact ㄙㄨㄟˋ matches, got {top10:?}"
            );
        }
    }
}
