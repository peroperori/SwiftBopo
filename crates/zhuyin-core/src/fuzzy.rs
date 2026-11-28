use crate::bopomofo::{Final, Initial, Syllable};
use serde::{Deserialize, Serialize};

/// Configurable Taiwan fuzzy Zhuyin and physical keyboard typo correction settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FuzzyConfig {
    /// ㄢ <-> ㄤ
    pub an_ang: bool,
    /// ㄣ <-> ㄥ
    pub en_eng: bool,
    /// ㄓ <-> ㄗ
    pub zh_z: bool,
    /// ㄔ <-> ㄘ
    pub ch_c: bool,
    /// ㄕ <-> ㄙ
    pub sh_s: bool,
    /// ㄋ <-> ㄌ
    pub n_l: bool,
    /// ㄈ <-> ㄏ
    pub f_h: bool,
    /// ㄖ <-> ㄌ
    pub r_l: bool,
    /// Enable adjacent-key typo tolerance on physical Daqian QWERTY keyboard.
    pub adjacent_key_typo: bool,
}

impl Default for FuzzyConfig {
    fn default() -> Self {
        Self {
            an_ang: true,
            en_eng: true,
            zh_z: true,
            ch_c: true,
            sh_s: true,
            n_l: false,
            f_h: false,
            r_l: false,
            adjacent_key_typo: true,
        }
    }
}

/// Generate fuzzy phonetic variants of `syl`, returning `(variant, penalty)` where penalty < 0.
pub fn expand_fuzzy_syllable(syl: Syllable, cfg: &FuzzyConfig) -> Vec<(Syllable, f32)> {
    let mut initial_variants = vec![(syl.initial(), 0.0_f32)];
    let mut final_variants = vec![(syl.final_(), 0.0_f32)];

    match syl.initial() {
        Initial::Zh if cfg.zh_z => initial_variants.push((Initial::Z, -2.6)),
        Initial::Z if cfg.zh_z => initial_variants.push((Initial::Zh, -2.6)),
        Initial::Ch if cfg.ch_c => initial_variants.push((Initial::C, -2.6)),
        Initial::C if cfg.ch_c => initial_variants.push((Initial::Ch, -2.6)),
        Initial::Sh if cfg.sh_s => initial_variants.push((Initial::S, -2.6)),
        Initial::S if cfg.sh_s => initial_variants.push((Initial::Sh, -2.6)),
        Initial::N if cfg.n_l => initial_variants.push((Initial::L, -2.8)),
        Initial::L if cfg.n_l => initial_variants.push((Initial::N, -2.8)),
        Initial::F if cfg.f_h => initial_variants.push((Initial::H, -2.8)),
        Initial::H if cfg.f_h => initial_variants.push((Initial::F, -2.8)),
        Initial::R if cfg.r_l => initial_variants.push((Initial::L, -2.8)),
        _ => {}
    }

    if syl.initial() == Initial::L && cfg.r_l {
        initial_variants.push((Initial::R, -2.8));
    }

    match syl.final_() {
        Final::An if cfg.an_ang => final_variants.push((Final::Ang, -2.4)),
        Final::Ang if cfg.an_ang => final_variants.push((Final::An, -2.4)),
        Final::En if cfg.en_eng => final_variants.push((Final::Eng, -2.4)),
        Final::Eng if cfg.en_eng => final_variants.push((Final::En, -2.4)),
        _ => {}
    }

    let mut out = Vec::new();
    for &(ini, ip) in &initial_variants {
        for &(fin, fp) in &final_variants {
            let total_penalty = ip + fp;
            if total_penalty == 0.0 {
                continue;
            }
            let cand = Syllable::new(ini, syl.medial(), fin, syl.tone());
            if cand.is_plausible_mandarin() {
                out.push((cand, total_penalty));
            }
        }
    }
    out
}

/// Physical QWERTY neighbors for Daqian Bopomofo keys (same-row and immediate vertical neighbors),
/// used when exact parsing yields no high-probability word.
pub fn adjacent_daqian_keys(ch: char) -> &'static [(char, f32)] {
    match ch {
        '1' => &[('2', -2.8), ('q', -2.9)],
        '2' => &[('1', -2.8), ('w', -2.8)],
        '5' => &[('t', -2.8)],
        '8' => &[('9', -2.8), ('i', -2.8), ('u', -2.9)],
        '9' => &[('8', -2.8), ('0', -2.8), ('o', -2.8)],
        '0' => &[('9', -2.8), ('-', -2.9), ('p', -2.8)],
        '-' => &[('0', -2.9), ('p', -3.0)],
        'q' => &[('w', -2.7), ('a', -2.8), ('1', -2.9)],
        'w' => &[('q', -2.7), ('e', -2.7), ('s', -2.8), ('2', -2.9)],
        'e' => &[('w', -2.7), ('r', -2.7), ('d', -2.8)],
        'r' => &[('e', -2.7), ('t', -2.7), ('f', -2.8)],
        't' => &[('r', -2.7), ('y', -2.7), ('g', -2.8), ('5', -2.9)],
        'y' => &[('t', -2.7), ('u', -2.7), ('h', -2.8)],
        'u' => &[('y', -2.7), ('i', -2.7), ('j', -2.8)],
        'i' => &[('u', -2.7), ('o', -2.7), ('k', -2.8), ('8', -2.9)],
        'o' => &[('i', -2.7), ('p', -2.7), ('l', -2.8), ('9', -2.9)],
        'p' => &[('o', -2.7), (';', -2.8), ('0', -2.9)],
        'a' => &[('s', -2.7), ('q', -2.8), ('z', -2.8)],
        's' => &[('a', -2.7), ('d', -2.7), ('w', -2.8), ('x', -2.8)],
        'd' => &[('s', -2.7), ('f', -2.7), ('e', -2.8), ('c', -2.8)],
        'f' => &[('d', -2.7), ('g', -2.7), ('r', -2.8), ('v', -2.8)],
        'g' => &[('f', -2.7), ('h', -2.7), ('t', -2.8), ('b', -2.8)],
        'h' => &[('g', -2.7), ('j', -2.7), ('y', -2.8), ('n', -2.8)],
        'j' => &[('h', -2.7), ('k', -2.7), ('u', -2.8), ('m', -2.8)],
        'k' => &[('j', -2.7), ('l', -2.7), ('i', -2.8), (',', -2.8)],
        'l' => &[('k', -2.7), (';', -2.7), ('o', -2.8), ('.', -2.8)],
        ';' => &[('l', -2.7), ('p', -2.8), ('/', -2.8)],
        'z' => &[('x', -2.7), ('a', -2.8)],
        'x' => &[('z', -2.7), ('c', -2.7), ('s', -2.8)],
        'c' => &[('x', -2.7), ('v', -2.7), ('d', -2.8)],
        'v' => &[('c', -2.7), ('b', -2.7), ('f', -2.8)],
        'b' => &[('v', -2.7), ('n', -2.7), ('g', -2.8)],
        'n' => &[('b', -2.7), ('m', -2.7), ('h', -2.8)],
        'm' => &[('n', -2.7), (',', -2.7), ('j', -2.8)],
        ',' => &[('m', -2.7), ('.', -2.7), ('k', -2.8)],
        '.' => &[(',', -2.7), ('/', -2.7), ('l', -2.8)],
        '/' => &[('.', -2.7), (';', -2.8)],
        _ => &[],
    }
}
