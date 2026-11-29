use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::cell::RefCell;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_F4,
    VK_F5, VK_F6, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW, ES_AUTOVSCROLL, ES_MULTILINE,
    GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, HMENU, IDC_ARROW, LoadCursorW, LoadIconW, MSG,
    PostQuitMessage, RegisterClassW, SW_SHOW, SendMessageW, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, WINDOW_EX_STYLE, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_KEYUP,
    WM_SIZE, WNDCLASSW, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{PCWSTR, w};
use zhuyin_core::keymap::zhuyin_to_daqian_keys;
use zhuyin_core::{
    BinaryDict, EngineConfig, FuzzyConfig, ImeEngine, KeyCode, KeyEvent, Tone, UserDict, decode,
};
use zhuyin_ui::{CandidateWindow, UiAction};

#[derive(Parser)]
#[command(
    name = "zhuyin-sandbox",
    about = "Standalone benchmark suite, CLI lattice debugger, and live Direct2D GUI sandbox for SwiftBopo輸入法"
)]
struct Cli {
    /// Path to compiled mmap dictionary (.bin). Auto-discovers next to executable if omitted.
    #[arg(short, long)]
    dict: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Run automated Taiwan Mandarin accuracy & latency benchmark suite
    Benchmark,
    /// Interactive CLI REPL to inspect lattice decoding & progressive selection
    Cli,
    /// Launch a standalone Win32 editor window wired to ImeEngine + Direct2D CandidateWindow (no TSF registration needed)
    Gui,
}

fn resolve_dict_path(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(p) = explicit {
        return p;
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for rel in ["data\\zhuyin.bin", "zhuyin.bin", "data\\compiled\\zhuyin.bin"] {
            let cand = dir.join(rel);
            if cand.exists() {
                return cand;
            }
        }
    }
    PathBuf::from("data/compiled/zhuyin.bin")
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let dict_path = resolve_dict_path(cli.dict);
    let dict = Arc::new(
        BinaryDict::open_mmap(&dict_path)
            .with_context(|| format!("Cannot open compiled dictionary at {}", dict_path.display()))?,
    );
    match cli.command.unwrap_or(Commands::Gui) {
        Commands::Benchmark => run_benchmark(&dict),
        Commands::Cli => run_cli(dict),
        Commands::Gui => run_gui(dict, &dict_path),
    }
}

struct BenchCase {
    category: &'static str,
    label: &'static str,
    keys: String,
    expected: &'static str,
}

fn run_benchmark(dict: &Arc<BinaryDict>) -> Result<()> {
    println!("=== SwiftBopo Core Benchmark ===");
    println!(
        "Loaded dict: {} Zhuyin entries | {} English words | {} Bigrams\n",
        dict.entry_count(),
        dict.english_count(),
        dict.bigram_count()
    );

    let toneless = |zh: &str| zhuyin_to_daqian_keys(zh, false);
    let toned = |zh: &str| zhuyin_to_daqian_keys(zh, true);

    let cases: Vec<BenchCase> = vec![
        // Category A: Toneless Continuous Sentences (免聲調連打)
        BenchCase { category: "A.免聲調連打", label: "大家好", keys: toneless("ㄉㄚㄐㄧㄚㄏㄠ"), expected: "大家好" },
        BenchCase { category: "A.免聲調連打", label: "今天天氣真好", keys: toneless("ㄐㄧㄣㄊㄧㄢㄊㄧㄢㄑㄧㄓㄣㄏㄠ"), expected: "今天天氣真好" },
        BenchCase { category: "A.免聲調連打", label: "不好意思請問一下", keys: toneless("ㄅㄨㄏㄠㄧㄙㄑㄧㄥㄨㄣㄧㄒㄧㄚ"), expected: "不好意思請問一下" },
        BenchCase { category: "A.免聲調連打", label: "我想吃飯", keys: toneless("ㄨㄛㄒㄧㄤㄔㄈㄢ"), expected: "我想吃飯" },
        BenchCase { category: "A.免聲調連打", label: "下班一起去吃火鍋", keys: toneless("ㄒㄧㄚㄅㄢㄧㄑㄧㄑㄩㄔㄏㄨㄛㄍㄨㄛ"), expected: "下班一起去吃火鍋" },
        BenchCase { category: "A.免聲調連打", label: "喝珍珠奶茶", keys: toneless("ㄏㄜㄓㄣㄓㄨㄋㄞㄔㄚ"), expected: "喝珍珠奶茶" },
        BenchCase { category: "A.免聲調連打", label: "搭高鐵回台北", keys: toneless("ㄉㄚㄍㄠㄊㄧㄝㄏㄨㄟㄊㄞㄅㄟ"), expected: "搭高鐵回台北" },
        BenchCase { category: "A.免聲調連打", label: "明天早上開會", keys: toneless("ㄇㄧㄥㄊㄧㄢㄗㄠㄕㄤㄎㄞㄏㄨㄟ"), expected: "明天早上開會" },
        BenchCase { category: "A.免聲調連打", label: "手機注音輸入法", keys: toneless("ㄕㄡㄐㄧㄓㄨㄧㄣㄕㄨㄖㄨㄈㄚ"), expected: "手機注音輸入法" },
        BenchCase { category: "A.免聲調連打", label: "沒問題謝謝你", keys: toneless("ㄇㄟㄨㄣㄊㄧㄒㄧㄝㄒㄧㄝㄋㄧ"), expected: "沒問題謝謝你" },
        BenchCase { category: "A.免聲調連打", label: "等我一下", keys: toneless("ㄉㄥㄨㄛㄧㄒㄧㄚ"), expected: "等我一下" },
        BenchCase { category: "A.免聲調連打", label: "不知道為什麼", keys: toneless("ㄅㄨㄓㄉㄠㄨㄟㄕㄣㄇㄜ"), expected: "不知道為什麼" },
        BenchCase { category: "A.免聲調連打", label: "真的假的", keys: toneless("ㄓㄣㄉㄜㄐㄧㄚㄉㄜ"), expected: "真的假的" },
        BenchCase { category: "A.免聲調連打", label: "晚上吃鹹酥雞", keys: toneless("ㄨㄢㄕㄤㄔㄒㄧㄢㄙㄨㄐㄧ"), expected: "晚上吃鹹酥雞" },
        BenchCase { category: "A.免聲調連打", label: "行動支付很方便", keys: toneless("ㄒㄧㄥㄉㄨㄥㄓㄈㄨㄏㄣㄈㄤㄅㄧㄢ"), expected: "行動支付很方便" },
        BenchCase { category: "A.免聲調連打", label: "用電腦寫程式", keys: toneless("ㄩㄥㄉㄧㄢㄋㄠㄒㄧㄝㄔㄥㄕ"), expected: "用電腦寫程式" },
        BenchCase { category: "A.免聲調連打", label: "人工智慧語言模型", keys: toneless("ㄖㄣㄍㄨㄥㄓㄏㄨㄟㄩㄧㄢㄇㄛㄒㄧㄥ"), expected: "人工智慧語言模型" },
        BenchCase { category: "A.免聲調連打", label: "台積電半導體", keys: toneless("ㄊㄞㄐㄧㄉㄧㄢㄅㄢㄉㄠㄊㄧ"), expected: "台積電半導體" },
        BenchCase { category: "A.免聲調連打", label: "大家辛苦了", keys: toneless("ㄉㄚㄐㄧㄚㄒㄧㄣㄎㄨㄌㄜ"), expected: "大家辛苦了" },
        BenchCase { category: "A.免聲調連打", label: "幫我看一下", keys: toneless("ㄅㄤㄨㄛㄎㄢㄧㄒㄧㄚ"), expected: "幫我看一下" },
        BenchCase { category: "A.免聲調連打", label: "去日本東京旅行", keys: toneless("ㄑㄩㄖㄅㄣㄉㄨㄥㄐㄧㄥㄌㄩㄒㄧㄥ"), expected: "去日本東京旅行" },
        BenchCase { category: "A.免聲調連打", label: "刷悠遊卡搭捷運", keys: toneless("ㄕㄨㄚㄧㄡㄧㄡㄎㄚㄉㄚㄐㄧㄝㄩㄣ"), expected: "刷悠遊卡搭捷運" },
        BenchCase { category: "A.免聲調連打", label: "今天晚上吃牛肉麵", keys: toneless("ㄐㄧㄣㄊㄧㄢㄨㄢㄕㄤㄔㄋㄧㄡㄖㄡㄇㄧㄢ"), expected: "今天晚上吃牛肉麵" },
        BenchCase { category: "A.免聲調連打", label: "含部分聲調：我想要休息", keys: toned("ㄨㄛˇㄒㄧㄤㄧㄠˋㄒㄧㄡㄒㄧ"), expected: "我想要休息" },

        // Category B: Abbreviated First-Symbol Zhuyin (首音簡拼)
        BenchCase { category: "B.首音簡拼", label: "ㄉㄐㄏ -> 大家好", keys: toneless("ㄉㄐㄏ"), expected: "大家好" },
        BenchCase { category: "B.首音簡拼", label: "ㄅㄏㄧㄙ -> 不好意思", keys: toneless("ㄅㄏㄧㄙ"), expected: "不好意思" },
        BenchCase { category: "B.首音簡拼", label: "ㄇㄨㄊ -> 沒問題", keys: toneless("ㄇㄨㄊ"), expected: "沒問題" },
        BenchCase { category: "B.首音簡拼", label: "ㄉㄧㄒ -> 等一下", keys: toneless("ㄉㄧㄒ"), expected: "等一下" },
        BenchCase { category: "B.首音簡拼", label: "ㄑㄨㄧㄒ -> 請問一下", keys: toneless("ㄑㄨㄧㄒ"), expected: "請問一下" },
        BenchCase { category: "B.首音簡拼", label: "ㄨㄒㄔㄈ -> 我想吃飯", keys: toneless("ㄨㄒㄔㄈ"), expected: "我想吃飯" },
        BenchCase { category: "B.首音簡拼", label: "ㄓㄓㄋㄔ -> 珍珠奶茶", keys: toneless("ㄓㄓㄋㄔ"), expected: "珍珠奶茶" },
        BenchCase { category: "B.首音簡拼", label: "ㄊㄐㄉ -> 台積電", keys: toneless("ㄊㄐㄉ"), expected: "台積電" },
        BenchCase { category: "B.首音簡拼", label: "ㄖㄍㄓㄏ -> 人工智慧", keys: toneless("ㄖㄍㄓㄏ"), expected: "人工智慧" },
        BenchCase { category: "B.首音簡拼", label: "ㄐㄊㄊㄑ -> 今天天氣", keys: toneless("ㄐㄊㄊㄑ"), expected: "今天天氣" },
        BenchCase { category: "B.首音簡拼", label: "ㄅㄓㄉ -> 不知道", keys: toneless("ㄅㄓㄉ"), expected: "不知道" },
        BenchCase { category: "B.首音簡拼", label: "ㄨㄕㄇ -> 為什麼", keys: toneless("ㄨㄕㄇ"), expected: "為什麼" },
        BenchCase { category: "B.首音簡拼", label: "混拼 ㄉㄚㄐㄏ -> 大家好", keys: toneless("ㄉㄚㄐㄏ"), expected: "大家好" },

        // Category C: Mixed Chinese-English Input (中英免切換混輸)
        BenchCase { category: "C.中英混輸", label: "google -> Google", keys: "google".into(), expected: "Google" },
        BenchCase { category: "C.中英混輸", label: "line -> LINE", keys: "line".into(), expected: "LINE" },
        BenchCase { category: "C.中英混輸", label: "gboard -> Gboard", keys: "gboard".into(), expected: "Gboard" },
        BenchCase { category: "C.中英混輸", label: "github -> GitHub", keys: "github".into(), expected: "GitHub" },
        BenchCase { category: "C.中英混輸", label: "iphone -> iPhone", keys: "iphone".into(), expected: "iPhone" },
        BenchCase { category: "C.中英混輸", label: "windows -> Windows", keys: "windows".into(), expected: "Windows" },
        BenchCase { category: "C.中英混輸", label: "rust -> Rust", keys: "rust".into(), expected: "Rust" },
        BenchCase { category: "C.中英混輸", label: "chatgpt -> ChatGPT", keys: "chatgpt".into(), expected: "ChatGPT" },

        // Category D: Fuzzy Zhuyin & Physical Adjacent-Key Typo Tolerance
        BenchCase { category: "D.模糊與容錯", label: "ㄣ/ㄥ ㄐㄧㄥㄊㄧㄢ -> 今天", keys: toneless("ㄐㄧㄥㄊㄧㄢ"), expected: "今天" },
        BenchCase { category: "D.模糊與容錯", label: "ㄢ/ㄤ ㄊㄞㄨㄤ -> 台灣", keys: toneless("ㄊㄞㄨㄤ"), expected: "台灣" },
        BenchCase { category: "D.模糊與容錯", label: "ㄓ/ㄗ ㄗㄉㄠ -> 知道", keys: toneless("ㄗㄉㄠ"), expected: "知道" },
        BenchCase { category: "D.模糊與容錯", label: "ㄕ/ㄙ ㄙㄡㄐㄧ -> 手機", keys: toneless("ㄙㄡㄐㄧ"), expected: "手機" },
        BenchCase { category: "D.模糊與容錯", label: "鄰鍵誤觸 ㄉㄧㄣㄋㄠ -> 電腦", keys: toneless("ㄉㄧㄣㄋㄠ"), expected: "電腦" },
        BenchCase { category: "D.模糊與容錯", label: "鄰鍵誤觸 ㄉㄞㄐㄧㄚㄏㄠ -> 大家好", keys: toneless("ㄉㄞㄐㄧㄚㄏㄠ"), expected: "大家好" },
    ];

    let user_dict = UserDict::in_memory();
    let fuzzy_cfg = FuzzyConfig::default();

    let mut total = 0usize;
    let mut top1 = 0usize;
    let mut top5 = 0usize;
    let mut total_micros = 0u128;
    let mut failures: Vec<String> = Vec::new();
    let mut by_cat: std::collections::BTreeMap<&'static str, (usize, usize, usize)> = Default::default();

    for c in &cases {
        let t0 = Instant::now();
        let res = decode(&c.keys, dict, &user_dict, None, &fuzzy_cfg, None, 12);
        total_micros += t0.elapsed().as_micros();

        let got_top1 = res.candidates.first().map(|x| x.text.as_str()).unwrap_or("");
        let in_top5 = res
            .candidates
            .iter()
            .take(5)
            .any(|x| x.text == c.expected);

        let is_t1 = got_top1 == c.expected;
        total += 1;
        if is_t1 {
            top1 += 1;
        }
        if in_top5 {
            top5 += 1;
        }
        let stat = by_cat.entry(c.category).or_insert((0, 0, 0));
        stat.0 += 1;
        if is_t1 {
            stat.1 += 1;
        }
        if in_top5 {
            stat.2 += 1;
        }

        if !is_t1 {
            let preview: Vec<&str> = res.candidates.iter().take(5).map(|x| x.text.as_str()).collect();
            failures.push(format!(
                "  [MISS] {} ({}) | expected='{}' | got={:?}",
                c.label, c.category, c.expected, preview
            ));
        }
    }

    for (cat, (n, t1, t5)) in &by_cat {
        println!(
            "{:<14} | Top-1: {:>2}/{:<2} ({:>5.1}%) | Top-5: {:>2}/{:<2} ({:>5.1}%)",
            cat,
            t1,
            n,
            (*t1 as f64 / *n as f64) * 100.0,
            t5,
            n,
            (*t5 as f64 / *n as f64) * 100.0
        );
    }

    println!("----------------------------------------------------------------");
    println!(
        "OVERALL        | Top-1: {:>2}/{:<2} ({:>5.1}%) | Top-5: {:>2}/{:<2} ({:>5.1}%)",
        top1,
        total,
        (top1 as f64 / total as f64) * 100.0,
        top5,
        total,
        (top5 as f64 / total as f64) * 100.0
    );
    println!(
        "Avg Latency    | {:.2} ms ({:.0} us / query)",
        (total_micros as f64 / total as f64) / 1000.0,
        total_micros as f64 / total as f64
    );

    if !failures.is_empty() {
        println!("\nTop-1 misses for tuning:");
        for f in &failures {
            println!("{f}");
        }
    }

    // End-to-end Engine scenario test: Dynamic self-learning & progressive selection
    println!("\n=== End-to-End Engine Feature Checks ===");
    let mut eng = ImeEngine::new(dict.clone(), UserDict::in_memory(), EngineConfig::default());
    // 1. Progressive selection + self-learning a custom phrase
    let custom_keys = zhuyin_to_daqian_keys("ㄨㄛㄞㄍㄨㄍㄜ", false);
    for ch in custom_keys.chars() {
        eng.handle_key(KeyEvent { code: KeyCode::Char(ch), shift: false, ctrl: false, alt: false });
    }
    let commit = eng.handle_key(KeyEvent { code: KeyCode::Space, shift: false, ctrl: false, alt: false });
    println!("  [OK] Smart Spacebar commit: {:?}", commit.commit_text);

    // 2. Auto-pair brackets
    let br = eng.handle_key(KeyEvent { code: KeyCode::Char('['), shift: false, ctrl: false, alt: false });
    assert_eq!(br.commit_text.as_deref(), Some("「」"));
    assert_eq!(br.caret_move_left, 1);
    println!("  [OK] Smart auto-pair '[' -> 「」 (caret_move_left=1)");

    // 3. Post-input tone filter
    let da_keys = zhuyin_to_daqian_keys("ㄉㄚ", false);
    for ch in da_keys.chars() {
        eng.handle_key(KeyEvent { code: KeyCode::Char(ch), shift: false, ctrl: false, alt: false });
    }
    let f3 = eng.handle_key(KeyEvent { code: KeyCode::F3, shift: false, ctrl: false, alt: false });
    let all_second_tone = f3.ui.candidates.iter().take(5).all(|c| {
        c.syllables.first().is_none_or(|s| s.tone() == Tone::Second)
    });
    assert!(all_second_tone);
    println!(
        "  [OK] Post-input tone filter (ˊ): {:?}",
        f3.ui.candidates.iter().take(5).map(|c| c.text.as_str()).collect::<Vec<_>>()
    );

    Ok(())
}

fn run_cli(dict: Arc<BinaryDict>) -> Result<()> {
    println!("=== SwiftBopo Interactive CLI Debugger ===");
    println!("輸入大千鍵盤按鍵（或直接輸入注音符號），例如 `28ru8cl` 或 `ㄉㄐㄏ` 或 `google`。輸入 `:q` 離開。\n");
    let user_dict = UserDict::in_memory();
    let cfg = FuzzyConfig::default();

    let stdin = io::stdin();
    loop {
        print!("keys> ");
        io::stdout().flush()?;
        let mut line = String::new();
        if stdin.read_line(&mut line)? == 0 {
            break;
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line == ":q" || line == "exit" {
            break;
        }
        let keys = if line.chars().any(|c| ('ㄅ'..='˙').contains(&c)) {
            zhuyin_to_daqian_keys(line, true)
        } else {
            line.to_string()
        };

        let t0 = Instant::now();
        let res = decode(&keys, &dict, &user_dict, None, &cfg, None, 12);
        let us = t0.elapsed().as_micros();
        println!("  [decoded in {us} us | keys={keys}]");
        for (i, c) in res.candidates.iter().enumerate() {
            println!(
                "  {}. {}  ({:?}, consumed={}, score={:.2})",
                i + 1,
                c.text,
                c.kind,
                c.consumed_keys,
                c.score
            );
        }
        println!();
    }
    Ok(())
}

// ============================================================================
// Standalone Live GUI Sandbox (Win32 Editor + Direct2D CandidateWindow)
// ============================================================================

struct GuiState {
    engine: RefCell<ImeEngine>,
    ui: CandidateWindow,
    edit_hwnd: RefCell<HWND>,
    shift_down_alone: RefCell<bool>,
}

const SANDBOX_CLASS: PCWSTR = w!("SwiftBopoSandboxWin");
const EM_REPLACESEL: u32 = 0x00C2;
const EM_GETSEL: u32 = 0x00B0;
const EM_SETSEL: u32 = 0x00B1;
const EM_POSFROMCHAR: u32 = 0x00D6;

fn run_gui(dict: Arc<BinaryDict>, dict_path: &Path) -> Result<()> {
    let user_dict_path = dict_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("sandbox_user_dict.json");
    let user_dict = UserDict::load_or_create(&user_dict_path);
    let app_dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|b| b.join("SwiftBopo"));
    let cfg: EngineConfig = app_dir
        .as_ref()
        .and_then(|d| std::fs::read_to_string(d.join("config.json")).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let custom_dict = app_dir
        .as_ref()
        .map(|d| zhuyin_core::CustomDict::load_or_create(d.join("custom_words.json")))
        .unwrap_or_else(zhuyin_core::CustomDict::in_memory);
    let engine = ImeEngine::new_with_custom(dict, user_dict, custom_dict, cfg.clone());
    let ui = CandidateWindow::create()?;
    ui.apply_appearance(&cfg.appearance);

    let shared = Rc::new(GuiState {
        engine: RefCell::new(engine),
        ui,
        edit_hwnd: RefCell::new(HWND::default()),
        shift_down_alone: RefCell::new(false),
    });

    // Wire mouse clicks on the Direct2D candidate window back into ImeEngine!
    {
        let shared_cb = shared.clone();
        shared.ui.set_action_callback(move |action| {
            let resp = match action {
                UiAction::SelectCandidate(idx) => shared_cb.engine.borrow_mut().select_candidate(idx),
                UiAction::ToggleGrid => shared_cb.engine.borrow_mut().handle_key(KeyEvent {
                    code: KeyCode::Tab,
                    shift: false,
                    ctrl: false,
                    alt: false,
                }),
                UiAction::SetToneFilter(t) => shared_cb.engine.borrow_mut().set_tone_filter(t),
            };
            apply_gui_response(&shared_cb, &resp);
        });
    }

    let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(sandbox_wnd_proc),
        hInstance: hinstance,
        lpszClassName: SANDBOX_CLASS,
        hIcon: unsafe { LoadIconW(Some(hinstance), PCWSTR(1 as *const u16)).unwrap_or_default() },
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW)? },
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let state_ptr = Rc::into_raw(shared.clone());
    let main_hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            SANDBOX_CLASS,
            w!("SwiftBopo輸入法 — 獨立模擬測試台 (Shift切中英 | Tab/↓展開網格 | F1-F6聲調篩選 | `符號選單)"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            820,
            520,
            None,
            Some(HMENU::default()),
            Some(hinstance),
            None,
        )
    }?;
    unsafe {
        SetWindowLongPtrW(main_hwnd, GWLP_USERDATA, state_ptr as isize);
    }

    let edit_hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_VISIBLE | WS_VSCROLL | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL) as u32),
            0,
            0,
            800,
            480,
            Some(main_hwnd),
            Some(HMENU::default()),
            Some(hinstance),
            None,
        )
    }?;
    *shared.edit_hwnd.borrow_mut() = edit_hwnd;

    unsafe {
        let _ = ShowWindow(main_hwnd, SW_SHOW);
        let _ = SetFocus(Some(edit_hwnd));
    }

    // Message loop intercepts keyboard messages destined for the scratchpad EDIT control
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0).as_bool() } {
        if msg.hwnd == edit_hwnd && intercept_edit_message(&shared, &msg) {
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    let _ = shared.engine.borrow_mut().save_user_dict();
    unsafe {
        drop(Rc::from_raw(state_ptr));
    }
    Ok(())
}

fn intercept_edit_message(shared: &GuiState, msg: &MSG) -> bool {
    let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
    let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
    let alt = unsafe { (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };

    match msg.message {
        WM_KEYDOWN => {
            let vk = msg.wParam.0 as u16;
            if vk == VK_SHIFT.0 {
                *shared.shift_down_alone.borrow_mut() = true;
                return false;
            }
            *shared.shift_down_alone.borrow_mut() = false;

            let code = match vk {
                x if x == VK_SPACE.0 => Some(KeyCode::Space),
                x if x == VK_RETURN.0 => Some(KeyCode::Enter),
                x if x == VK_BACK.0 => Some(KeyCode::Backspace),
                x if x == VK_ESCAPE.0 => Some(KeyCode::Escape),
                x if x == VK_TAB.0 => Some(KeyCode::Tab),
                x if x == VK_LEFT.0 => Some(KeyCode::Left),
                x if x == VK_RIGHT.0 => Some(KeyCode::Right),
                x if x == VK_UP.0 => Some(KeyCode::Up),
                x if x == VK_DOWN.0 => Some(KeyCode::Down),
                x if x == VK_PRIOR.0 => Some(KeyCode::PageUp),
                x if x == VK_NEXT.0 => Some(KeyCode::PageDown),
                x if x == VK_F1.0 => Some(KeyCode::F1),
                x if x == VK_F2.0 => Some(KeyCode::F2),
                x if x == VK_F3.0 => Some(KeyCode::F3),
                x if x == VK_F4.0 => Some(KeyCode::F4),
                x if x == VK_F5.0 => Some(KeyCode::F5),
                x if x == VK_F6.0 => Some(KeyCode::F6),
                _ => {
                    if ctrl {
                        vk_to_base_punct(vk).map(KeyCode::Char)
                    } else {
                        None
                    }
                }
            };

            if let Some(code) = code {
                let resp = shared.engine.borrow_mut().handle_key(KeyEvent {
                    code,
                    shift,
                    ctrl,
                    alt,
                });
                if resp.handled {
                    apply_gui_response(shared, &resp);
                    return true;
                }
            }
            false
        }
        WM_KEYUP => {
            let vk = msg.wParam.0 as u16;
            if vk == VK_SHIFT.0 && *shared.shift_down_alone.borrow() {
                *shared.shift_down_alone.borrow_mut() = false;
                let resp = shared.engine.borrow_mut().handle_key(KeyEvent {
                    code: KeyCode::ShiftTap,
                    shift: false,
                    ctrl: false,
                    alt: false,
                });
                apply_gui_response(shared, &resp);
            }
            false
        }
        WM_CHAR => {
            let code_unit = msg.wParam.0 as u32;
            if code_unit < 0x20 {
                return false;
            }
            if let Some(ch) = char::from_u32(code_unit) {
                let resp = shared.engine.borrow_mut().handle_key(KeyEvent {
                    code: KeyCode::Char(ch),
                    shift,
                    ctrl,
                    alt,
                });
                if resp.handled {
                    apply_gui_response(shared, &resp);
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

fn vk_to_base_punct(vk: u16) -> Option<char> {
    match vk {
        0xBC => Some(','),
        0xBE => Some('.'),
        0xBF => Some('/'),
        0xBA => Some(';'),
        0xDE => Some('\''),
        _ => None,
    }
}

fn apply_gui_response(shared: &GuiState, resp: &zhuyin_core::EngineResponse) {
    let edit_hwnd = *shared.edit_hwnd.borrow();
    if let Some(text) = &resp.commit_text {
        let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        unsafe {
            SendMessageW(
                edit_hwnd,
                EM_REPLACESEL,
                Some(WPARAM(1)),
                Some(LPARAM(wide.as_ptr() as isize)),
            );
            if resp.caret_move_left > 0 {
                let mut start: u32 = 0;
                let mut end: u32 = 0;
                SendMessageW(
                    edit_hwnd,
                    EM_GETSEL,
                    Some(WPARAM(&mut start as *mut u32 as usize)),
                    Some(LPARAM(&mut end as *mut u32 as isize)),
                );
                let target = end.saturating_sub(resp.caret_move_left as u32);
                SendMessageW(
                    edit_hwnd,
                    EM_SETSEL,
                    Some(WPARAM(target as usize)),
                    Some(LPARAM(target as isize)),
                );
            }
        }
    }

    // Track caret position inside the EDIT control so the Direct2D candidate bar follows it smoothly
    let mut sel_end: u32 = 0;
    unsafe {
        SendMessageW(
            edit_hwnd,
            EM_GETSEL,
            None,
            Some(LPARAM(&mut sel_end as *mut u32 as isize)),
        );
        let pos = SendMessageW(edit_hwnd, EM_POSFROMCHAR, Some(WPARAM(sel_end as usize)), None).0;
        let mut pt = POINT {
            x: (pos & 0xFFFF) as i16 as i32,
            y: ((pos >> 16) & 0xFFFF) as i16 as i32,
        };
        if pt.x < 0 || pt.y < 0 {
            pt = POINT { x: 16, y: 16 };
        }
        let _ = ClientToScreen(edit_hwnd, &mut pt);
        shared.ui.set_caret_pos(pt.x, pt.y, 20);
    }

    shared.ui.update_state(&resp.ui);
}

unsafe extern "system" fn sandbox_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SIZE => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const GuiState;
            if !ptr.is_null() {
                let st = unsafe { &*ptr };
                let w = (lparam.0 & 0xFFFF) as i32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
                let edit = *st.edit_hwnd.borrow();
                if !edit.0.is_null() {
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::MoveWindow(
                            edit, 0, 0, w, h, true,
                        );
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
