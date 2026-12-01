#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{Context, Result};
use clap::Parser;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use tracing::{info, warn};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_BINARY,
    REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, HICON, HMENU, HWND_MESSAGE, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR,
    LR_SHARED, LoadIconW, LoadImageW, MB_ICONERROR, MB_OK, MF_CHECKED, MF_POPUP, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, MSG, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SetForegroundWindow, SetMenuDefaultItem,
    SetWindowLongPtrW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TrackPopupMenu, TranslateMessage,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK, WM_RBUTTONUP,
    WNDCLASSW,
};
use windows::core::{BOOL, PCWSTR, s, w};
use zhuyin_core::{
    BinaryDict, CustomDict, EngineConfig, ImeEngine, InputMode, KeyCode, KeyEvent, UserDict,
};
use zhuyin_ipc::{
    IpcClient, IpcRequest, IpcResponse, LEGACY_PIPE_NAME, PIPE_NAME, run_pipe_server,
};
use zhuyin_ui::{CandidateWindow, SettingsAction, SettingsSnapshot, SettingsWindow, UiAction};

const TRAY_CLASS: PCWSTR = w!("SwiftBopoTrayHost");
const SETTINGS_CTL_CLASS: PCWSTR = w!("SwiftBopoSettingsCtl");
const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_IPC_DISPATCH: u32 = WM_APP + 2;
const WM_SETTINGS_ACTION: u32 = WM_APP + 3;
const WM_SETTINGS_CMD: u32 = WM_APP + 4;

const CMD_OPEN_SETTINGS: usize = 999;
const CMD_TOGGLE_INPUT_MODE: usize = 1000;
const CMD_TOGGLE_SPACE_MODE: usize = 1001;
const CMD_TOGGLE_FUZZY: usize = 1002;
const CMD_TOGGLE_AUTOPAIR: usize = 1003;
const CMD_SAVE_USER_DICT: usize = 1004;
const CMD_EXIT: usize = 1099;
const CMD_CUSTOM_PROFILE_BASE: usize = 2000;
const CMD_CUSTOM_PROFILE_MAX: usize = 2999;

#[derive(Parser)]
#[command(
    name = "zhuyin-server",
    about = "SwiftBopo輸入法 background decoding engine, Direct2D UI, and Named Pipe IPC server"
)]
struct Cli {
    /// Path to compiled mmap dictionary (.bin). Auto-discovers next to executable if omitted.
    #[arg(short, long)]
    dict: Option<PathBuf>,
    /// Path to user learning dictionary JSON (defaults to %LOCALAPPDATA%\SwiftBopo\user_dict.json)
    #[arg(long)]
    user_dict: Option<PathBuf>,
    /// Open the SwiftBopo settings window (wakes an already-running server instance if present)
    #[arg(long)]
    settings: bool,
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

fn show_error_dialog(msg: &str) {
    let wide_msg: Vec<u16> = msg.encode_utf16().chain(Some(0)).collect();
    let wide_title: Vec<u16> = "SwiftBopo輸入法 啟動失敗"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(wide_msg.as_ptr()),
            PCWSTR(wide_title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

struct PendingIpcJob {
    req: IpcRequest,
    reply_tx: mpsc::Sender<(IpcResponse, bool)>,
}

enum SettingsCommand {
    Show,
    SyncSnapshot(SettingsSnapshot),
    SetCustomStatus(String),
    Shutdown,
}

struct SettingsCtlState {
    settings: SettingsWindow,
    cmd_queue: Arc<Mutex<Vec<SettingsCommand>>>,
}

/// Runs `SettingsWindow` on its own dedicated STA Win32 UI thread so switching to SwiftBopo TSF
/// inside the settings EDIT boxes (e.g. custom priority words) never re-enters and deadlocks
/// the main `ImeEngine` + `WM_IPC_DISPATCH` thread.
struct SettingsThreadHandle {
    ctl_hwnd_raw: usize,
    cmd_queue: Arc<Mutex<Vec<SettingsCommand>>>,
    join_handle: RefCell<Option<thread::JoinHandle<()>>>,
}

impl SettingsThreadHandle {
    fn spawn(
        initial: SettingsSnapshot,
        dict: Arc<BinaryDict>,
        tray_hwnd_raw: usize,
        action_queue: Arc<Mutex<Vec<SettingsAction>>>,
    ) -> Result<Self> {
        let cmd_queue: Arc<Mutex<Vec<SettingsCommand>>> = Arc::new(Mutex::new(Vec::new()));
        let worker_cmds = cmd_queue.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<usize, String>>();

        let join_handle = thread::Builder::new()
            .name("swiftbopo-settings-ui".into())
            .spawn(move || {
                let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };

                let init_res = (|| -> Result<(HWND, *mut SettingsCtlState)> {
                    let settings = SettingsWindow::create(initial)?;
                    let lookup_dict = Arc::clone(&dict);
                    settings.set_lookup_reading_callback(move |word: &str| {
                        lookup_dict.lookup_word_reading(word).map(|syls| {
                            syls.into_iter()
                                .map(|s| s.to_zhuyin_string())
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                    });

                    let post_actions = action_queue.clone();
                    settings.set_action_callback(move |action| {
                        if let Ok(mut q) = post_actions.lock() {
                            q.push(action);
                        }
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(tray_hwnd_raw as *mut _)),
                                WM_SETTINGS_ACTION,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    });

                    let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
                    let wc = WNDCLASSW {
                        lpfnWndProc: Some(settings_ctl_wnd_proc),
                        hInstance: hinstance,
                        lpszClassName: SETTINGS_CTL_CLASS,
                        ..Default::default()
                    };
                    unsafe {
                        let _ = RegisterClassW(&wc);
                    }
                    let ctl_hwnd = unsafe {
                        CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            SETTINGS_CTL_CLASS,
                            w!("SwiftBopo Settings Controller"),
                            WINDOW_STYLE(0),
                            0,
                            0,
                            0,
                            0,
                            Some(HWND_MESSAGE),
                            Some(HMENU::default()),
                            Some(hinstance),
                            None,
                        )
                    }?;

                    let state_ptr = Box::into_raw(Box::new(SettingsCtlState {
                        settings,
                        cmd_queue: worker_cmds,
                    }));
                    unsafe {
                        SetWindowLongPtrW(ctl_hwnd, GWLP_USERDATA, state_ptr as isize);
                    }
                    Ok((ctl_hwnd, state_ptr))
                })();

                match init_res {
                    Ok((ctl_hwnd, state_ptr)) => {
                        let _ = ready_tx.send(Ok(ctl_hwnd.0 as usize));

                        let mut msg = MSG::default();
                        while unsafe { GetMessageW(&mut msg, None, 0, 0).as_bool() } {
                            unsafe {
                                let state_ref = &*state_ptr;
                                if !state_ref.settings.intercept_message(&msg) {
                                    let _ = TranslateMessage(&msg);
                                    DispatchMessageW(&msg);
                                }
                            }
                        }

                        unsafe {
                            SetWindowLongPtrW(ctl_hwnd, GWLP_USERDATA, 0);
                            let _ = DestroyWindow(ctl_hwnd);
                            drop(Box::from_raw(state_ptr));
                        }
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("{e:#}")));
                    }
                }

                if com_ok {
                    unsafe {
                        CoUninitialize();
                    }
                }
            })
            .context("Failed to spawn settings UI thread")?;

        let ctl_hwnd_raw = ready_rx
            .recv()
            .context("Settings UI thread exited before initialization")?
            .map_err(|e| anyhow::anyhow!("SettingsWindow init failed: {e}"))?;

        Ok(Self {
            ctl_hwnd_raw,
            cmd_queue,
            join_handle: RefCell::new(Some(join_handle)),
        })
    }

    fn send_cmd(&self, cmd: SettingsCommand) {
        if let Ok(mut q) = self.cmd_queue.lock() {
            q.push(cmd);
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.ctl_hwnd_raw as *mut _)),
                WM_SETTINGS_CMD,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    fn show(&self) {
        self.send_cmd(SettingsCommand::Show);
    }

    fn sync_snapshot(&self, snapshot: SettingsSnapshot) {
        self.send_cmd(SettingsCommand::SyncSnapshot(snapshot));
    }

    fn set_custom_status(&self, msg: impl Into<String>) {
        self.send_cmd(SettingsCommand::SetCustomStatus(msg.into()));
    }

    fn shutdown(&self) {
        self.send_cmd(SettingsCommand::Shutdown);
        if let Some(handle) = self.join_handle.borrow_mut().take() {
            let _ = handle.join();
        }
    }
}

unsafe extern "system" fn settings_ctl_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_SETTINGS_CMD {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const SettingsCtlState;
        if !ptr.is_null() {
            let state = unsafe { &*ptr };
            let cmds = {
                let mut guard = match state.cmd_queue.lock() {
                    Ok(g) => g,
                    Err(_) => return LRESULT(0),
                };
                std::mem::take(&mut *guard)
            };
            for cmd in cmds {
                match cmd {
                    SettingsCommand::Show => state.settings.show(),
                    SettingsCommand::SyncSnapshot(snap) => state.settings.sync_snapshot(snap),
                    SettingsCommand::SetCustomStatus(msg) => state.settings.set_custom_status(msg),
                    SettingsCommand::Shutdown => unsafe {
                        PostQuitMessage(0);
                    },
                }
            }
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

struct ServerApp {
    engine: RefCell<ImeEngine>,
    ui: CandidateWindow,
    settings: SettingsThreadHandle,
    config_path: PathBuf,
    job_queue: Arc<Mutex<Vec<PendingIpcJob>>>,
    settings_action_queue: Arc<Mutex<Vec<SettingsAction>>>,
    wm_taskbar_created: u32,
    active_client_id: Cell<u64>,
}

fn build_settings_snapshot(engine: &ImeEngine) -> SettingsSnapshot {
    let cd = engine.custom_dict();
    SettingsSnapshot {
        config: engine.config().clone(),
        custom_profiles: cd.profiles().iter().map(|p| p.name.clone()).collect(),
        active_custom_profile: cd.active_profile_index(),
        custom_words: cd.entries().to_vec(),
        learned_word_count: engine.user_dict().word_count(),
        autostart_enabled: is_autostart_enabled(),
    }
}

fn sync_settings_window(app: &ServerApp) {
    let snap = build_settings_snapshot(&app.engine.borrow());
    app.settings.sync_snapshot(snap);
}

fn has_reg_sz_value(root: HKEY, subkey: PCWSTR, name: PCWSTR) -> bool {
    let mut hkey = HKEY::default();
    let opened = unsafe { RegOpenKeyExW(root, subkey, Some(0), KEY_READ, &mut hkey) };
    if opened.is_err() {
        return false;
    }
    let mut size: u32 = 0;
    let exists = unsafe {
        RegGetValueW(
            hkey,
            None,
            name,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    }
    .is_ok();
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    exists
}

fn is_startup_approved_disabled(root: HKEY) -> bool {
    let mut hkey = HKEY::default();
    let opened = unsafe {
        RegOpenKeyExW(
            root,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
    };
    if opened.is_err() {
        return false;
    }
    let mut buf = [0u8; 16];
    let mut size = buf.len() as u32;
    let ok = unsafe {
        RegGetValueW(
            hkey,
            None,
            w!("SwiftBopo"),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .is_ok();
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    ok && size >= 1 && (buf[0] & 0x01) != 0
}

fn is_autostart_enabled() -> bool {
    let run_key = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let has_hkcu = has_reg_sz_value(HKEY_CURRENT_USER, run_key, w!("SwiftBopo"));
    let has_hklm = has_reg_sz_value(HKEY_LOCAL_MACHINE, run_key, w!("SwiftBopo"));
    if has_hkcu && !is_startup_approved_disabled(HKEY_CURRENT_USER) {
        return true;
    }
    if has_hklm
        && !is_startup_approved_disabled(HKEY_LOCAL_MACHINE)
        && !is_startup_approved_disabled(HKEY_CURRENT_USER)
    {
        return true;
    }
    false
}

fn set_startup_approved(root: HKEY, enabled: bool) {
    let mut hkey = HKEY::default();
    let res = unsafe {
        RegCreateKeyExW(
            root,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"),
            Some(0),
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
    };
    if res.is_ok() {
        let mut data = [0u8; 12];
        data[0] = if enabled { 0x02 } else { 0x03 };
        unsafe {
            let _ = RegSetValueExW(hkey, w!("SwiftBopo"), Some(0), REG_BINARY, Some(&data));
            let _ = RegCloseKey(hkey);
        }
    }
}

fn set_autostart_enabled(enable: bool) {
    let run_key = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
    if enable {
        if let Ok(exe) = std::env::current_exe() {
            let mut hkey = HKEY::default();
            if unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    run_key,
                    Some(0),
                    None,
                    REG_OPTION_NON_VOLATILE,
                    KEY_WRITE,
                    None,
                    &mut hkey,
                    None,
                )
            }
            .is_ok()
            {
                let val = format!("\"{}\"", exe.display());
                let wide: Vec<u16> = val.encode_utf16().chain(Some(0)).collect();
                let bytes = unsafe {
                    std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2)
                };
                unsafe {
                    let _ = RegSetValueExW(hkey, w!("SwiftBopo"), Some(0), REG_SZ, Some(bytes));
                    let _ = RegCloseKey(hkey);
                }
            }
        }
        set_startup_approved(HKEY_CURRENT_USER, true);
    } else {
        let mut hkey = HKEY::default();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, run_key, Some(0), KEY_WRITE, &mut hkey) }
            .is_ok()
        {
            unsafe {
                let _ = RegDeleteValueW(hkey, w!("SwiftBopo"));
                let _ = RegCloseKey(hkey);
            }
        }
        if has_reg_sz_value(HKEY_LOCAL_MACHINE, run_key, w!("SwiftBopo")) {
            let mut lm_key = HKEY::default();
            if unsafe {
                RegOpenKeyExW(HKEY_LOCAL_MACHINE, run_key, Some(0), KEY_WRITE, &mut lm_key)
            }
            .is_ok()
            {
                unsafe {
                    let _ = RegDeleteValueW(lm_key, w!("SwiftBopo"));
                    let _ = RegCloseKey(lm_key);
                }
            } else {
                // Non-elevated user: disable via Windows Task Manager StartupApproved marker
                set_startup_approved(HKEY_CURRENT_USER, false);
            }
        }
    }
}

fn default_app_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("SwiftBopo")
}

/// One-time migration of config.json and user_dict.json from legacy `%LOCALAPPDATA%\GboardZhuyinPC`
/// so users keep their learned personal dictionary and preferences after the SwiftBopo rename.
fn migrate_legacy_app_data(target_dir: &Path) {
    let Some(base) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return;
    };
    let legacy_dir = base.join("GboardZhuyinPC");
    if !legacy_dir.exists() {
        return;
    }
    let _ = std::fs::create_dir_all(target_dir);
    for file in ["config.json", "user_dict.json"] {
        let src = legacy_dir.join(file);
        let dst = target_dir.join(file);
        if src.exists() && !dst.exists() {
            if std::fs::copy(&src, &dst).is_ok() {
                info!("Migrated legacy {} to {}", src.display(), dst.display());
            }
        }
    }
}

fn load_config(path: &Path) -> EngineConfig {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_config(path: &Path, cfg: &EngineConfig) {
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(path, json);
    }
}

fn main() -> Result<()> {
    // Enable Per-Monitor DPI Awareness V2 before creating any windows or Direct2D factories
    zhuyin_ui::enable_per_monitor_dpi_awareness();

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "zhuyin_server=info".into()),
        )
        .init();

    let cli = Cli::parse();

    // If launched with `--settings`, first try waking an already-running server's Settings window
    if cli.settings {
        for pipe in [PIPE_NAME, LEGACY_PIPE_NAME] {
            if IpcClient::new(pipe).send(&IpcRequest::OpenSettings).is_ok() {
                info!("Signaled running zhuyin-server to open settings window.");
                return Ok(());
            }
        }
    }

    // Hot-reload handoff: politely ask any existing instance (new or legacy pipe) to save & exit
    let mut signaled_prev = false;
    for pipe in [PIPE_NAME, LEGACY_PIPE_NAME] {
        if IpcClient::new(pipe).send(&IpcRequest::Shutdown).is_ok() {
            signaled_prev = true;
        }
    }
    if signaled_prev {
        info!("Signaled previous zhuyin-server instance to shut down; waiting for handoff...");
        thread::sleep(Duration::from_millis(180));
    }

    // If our TSF TIP is registered in HKLM, ensure it is enabled in the current user's Win+Space list
    ensure_user_tip_enabled();

    let app_dir = default_app_data_dir();
    migrate_legacy_app_data(&app_dir);
    let config_path = app_dir.join("config.json");
    let custom_dict_path = app_dir.join("custom_words.json");
    let user_dict_path = cli
        .user_dict
        .unwrap_or_else(|| app_dir.join("user_dict.json"));

    let dict_path = resolve_dict_path(cli.dict);
    let dict = match BinaryDict::open_mmap(&dict_path)
        .with_context(|| format!("找不到詞庫檔：{}", dict_path.display()))
    {
        Ok(d) => Arc::new(d),
        Err(e) => {
            show_error_dialog(&format!("{e:#}"));
            return Err(e);
        }
    };
    info!(
        "Loaded mmap dictionary ({} Zhuyin entries, {} English words, {} bigrams)",
        dict.entry_count(),
        dict.english_count(),
        dict.bigram_count()
    );

    let config = load_config(&config_path);
    let user_dict = UserDict::load_or_create(&user_dict_path);
    let custom_dict = CustomDict::load_or_create(&custom_dict_path);
    let engine = ImeEngine::new_with_custom(Arc::clone(&dict), user_dict, custom_dict, config.clone());
    let ui = CandidateWindow::create()?;
    ui.apply_appearance(&config.appearance);
    let job_queue: Arc<Mutex<Vec<PendingIpcJob>>> = Arc::new(Mutex::new(Vec::new()));
    let settings_action_queue: Arc<Mutex<Vec<SettingsAction>>> = Arc::new(Mutex::new(Vec::new()));

    let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(tray_wnd_proc),
        hInstance: hinstance,
        lpszClassName: TRAY_CLASS,
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let tray_hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            TRAY_CLASS,
            w!("SwiftBopo Server"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            Some(HMENU::default()),
            Some(hinstance),
            None,
        )
    }?;

    let hwnd_raw = tray_hwnd.0 as usize;
    let settings = SettingsThreadHandle::spawn(
        build_settings_snapshot(&engine),
        Arc::clone(&dict),
        hwnd_raw,
        settings_action_queue.clone(),
    )?;

    let wm_taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let app = Box::new(ServerApp {
        engine: RefCell::new(engine),
        ui,
        settings,
        config_path,
        job_queue: job_queue.clone(),
        settings_action_queue,
        wm_taskbar_created,
        active_client_id: Cell::new(0),
    });
    let app_ptr = Box::into_raw(app);

    // Wire mouse clicks on the floating UI directly on the main server thread
    unsafe {
        let app_ref = &*app_ptr;
        let ptr_addr = app_ptr as usize;
        app_ref.ui.set_action_callback(move |action| {
            let app = &*(ptr_addr as *const ServerApp);
            let resp = match action {
                UiAction::SelectCandidate(idx) => app.engine.borrow_mut().select_candidate(idx),
                UiAction::ToggleGrid => app.engine.borrow_mut().handle_key(KeyEvent {
                    code: KeyCode::Tab,
                    shift: false,
                    ctrl: false,
                    alt: false,
                }),
                UiAction::SetToneFilter(t) => app.engine.borrow_mut().set_tone_filter(t),
            };
            app.ui.update_state(&resp.ui);
        });
    }

    unsafe {
        SetWindowLongPtrW(tray_hwnd, GWLP_USERDATA, app_ptr as isize);
    }

    let initial_profile = unsafe { &*app_ptr }
        .engine
        .borrow()
        .custom_dict()
        .active_profile_name()
        .to_string();
    register_tray_icon(tray_hwnd, &initial_profile);

    // Spawn Named Pipe IPC listener threads for both the primary SwiftBopo pipe and the legacy
    // GboardZhuyinPcIpc alias so already-running apps with the pre-rename DLL mapped in memory
    // continue working seamlessly without restarting every app or rebooting Windows.
    for pipe_name in [PIPE_NAME, LEGACY_PIPE_NAME] {
        let ipc_queue = job_queue.clone();
        thread::spawn(move || {
            info!("Listening on Named Pipe: {pipe_name}");
            let res = run_pipe_server(pipe_name, move |req| {
                let (tx, rx) = mpsc::channel();
                if let Ok(mut q) = ipc_queue.lock() {
                    q.push(PendingIpcJob { req, reply_tx: tx });
                }
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        WM_IPC_DISPATCH,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
                rx.recv_timeout(Duration::from_millis(600))
                    .unwrap_or((IpcResponse::Ack, false))
            });
            if let Err(e) = res {
                warn!("IPC server loop ({pipe_name}) exited with error: {e}");
            }
        });
    }

    if cli.settings {
        unsafe {
            (&*app_ptr).settings.show();
        }
    }

    // Main Win32 UI & Tray message loop
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0).as_bool() } {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unregister_tray_icon(tray_hwnd);
    unsafe {
        let app_ref = &*app_ptr;
        app_ref.settings.shutdown();
        let _ = app_ref.engine.borrow_mut().save_user_dict();
        let _ = app_ref.engine.borrow_mut().save_custom_dict();
        save_config(&app_ref.config_path, app_ref.engine.borrow().config());
        let _ = DestroyWindow(tray_hwnd);
        drop(Box::from_raw(app_ptr));
    }
    info!("zhuyin-server shut down cleanly.");
    Ok(())
}

fn dispatch_settings_actions(hwnd: HWND, app: &ServerApp) {
    let actions = {
        let mut guard = match app.settings_action_queue.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        std::mem::take(&mut *guard)
    };

    for action in actions {
        match action {
            SettingsAction::UpdateConfig(cfg) => {
                save_config(&app.config_path, &cfg);
                app.ui.apply_appearance(&cfg.appearance);
                *app.engine.borrow_mut().config_mut() = cfg;
            }
            SettingsAction::SaveUserDict => {
                let _ = app.engine.borrow_mut().save_user_dict();
            }
            SettingsAction::ClearUserDict => {
                let _ = app.engine.borrow_mut().clear_user_dict();
                sync_settings_window(app);
            }
            SettingsAction::SetAutostart(enable) => {
                set_autostart_enabled(enable);
                sync_settings_window(app);
            }
            SettingsAction::SwitchCustomProfile { index } => {
                let active_name = {
                    let mut eng = app.engine.borrow_mut();
                    if !eng.custom_dict_mut().switch_profile(index) {
                        continue;
                    }
                    let _ = eng.save_custom_dict();
                    eng.custom_dict().active_profile_name().to_string()
                };
                update_tray_tooltip(hwnd, &active_name);
                app.settings
                    .set_custom_status(format!("✓ 已切換至設定檔「{}」", active_name));
                sync_settings_window(app);
            }
            SettingsAction::CreateCustomProfile { name } => {
                let res = {
                    let mut eng = app.engine.borrow_mut();
                    let r = eng.custom_dict_mut().create_profile(name);
                    if r.is_ok() {
                        let _ = eng.save_custom_dict();
                    }
                    r.map(|_| eng.custom_dict().active_profile_name().to_string())
                };
                match res {
                    Ok(active_name) => {
                        update_tray_tooltip(hwnd, &active_name);
                        app.settings.set_custom_status(format!(
                            "✓ 已新增並切換至設定檔「{}」",
                            active_name
                        ));
                    }
                    Err(e) => app.settings.set_custom_status(format!("⚠ {}", e)),
                }
                sync_settings_window(app);
            }
            SettingsAction::RenameCustomProfile { index, name } => {
                let res = {
                    let mut eng = app.engine.borrow_mut();
                    let r = eng.custom_dict_mut().rename_profile(index, name);
                    if r.is_ok() {
                        let _ = eng.save_custom_dict();
                    }
                    r.map(|()| eng.custom_dict().active_profile_name().to_string())
                };
                match res {
                    Ok(active_name) => {
                        update_tray_tooltip(hwnd, &active_name);
                        app.settings.set_custom_status(format!(
                            "✓ 已將設定檔重新命名為「{}」",
                            active_name
                        ));
                    }
                    Err(e) => app.settings.set_custom_status(format!("⚠ {}", e)),
                }
                sync_settings_window(app);
            }
            SettingsAction::DuplicateCustomProfile { index } => {
                let res = {
                    let mut eng = app.engine.borrow_mut();
                    let r = eng.custom_dict_mut().duplicate_profile(index);
                    if r.is_ok() {
                        let _ = eng.save_custom_dict();
                    }
                    r.map(|_| eng.custom_dict().active_profile_name().to_string())
                };
                match res {
                    Ok(active_name) => {
                        update_tray_tooltip(hwnd, &active_name);
                        app.settings.set_custom_status(format!(
                            "✓ 已複製並切換至設定檔「{}」",
                            active_name
                        ));
                    }
                    Err(e) => app.settings.set_custom_status(format!("⚠ {}", e)),
                }
                sync_settings_window(app);
            }
            SettingsAction::DeleteCustomProfile { index } => {
                let res = {
                    let mut eng = app.engine.borrow_mut();
                    let r = eng.custom_dict_mut().delete_profile(index);
                    if r.is_ok() {
                        let _ = eng.save_custom_dict();
                    }
                    r.map(|removed| (removed, eng.custom_dict().active_profile_name().to_string()))
                };
                match res {
                    Ok((removed, active_name)) => {
                        update_tray_tooltip(hwnd, &active_name);
                        app.settings.set_custom_status(format!(
                            "✓ 已刪除設定檔「{}」，目前使用「{}」",
                            removed, active_name
                        ));
                    }
                    Err(e) => app.settings.set_custom_status(format!("⚠ {}", e)),
                }
                sync_settings_window(app);
            }
            SettingsAction::UpsertCustomWord {
                word,
                syllables,
                priority,
            } => {
                let mut eng = app.engine.borrow_mut();
                eng.custom_dict_mut().upsert(word, &syllables, priority);
                let _ = eng.save_custom_dict();
                drop(eng);
                sync_settings_window(app);
            }
            SettingsAction::UpdateCustomWord {
                index,
                word,
                syllables,
                priority,
            } => {
                let mut eng = app.engine.borrow_mut();
                eng.custom_dict_mut()
                    .update_at(index, word, &syllables, priority);
                let _ = eng.save_custom_dict();
                drop(eng);
                sync_settings_window(app);
            }
            SettingsAction::SetCustomWordPriority { index, priority } => {
                let mut eng = app.engine.borrow_mut();
                eng.custom_dict_mut().set_priority(index, priority);
                let _ = eng.save_custom_dict();
                drop(eng);
                sync_settings_window(app);
            }
            SettingsAction::RemoveCustomWord { index } => {
                let mut eng = app.engine.borrow_mut();
                eng.custom_dict_mut().remove(index);
                let _ = eng.save_custom_dict();
                drop(eng);
                sync_settings_window(app);
            }
            SettingsAction::ImportCustomWords { path } => {
                let res = {
                    let mut eng = app.engine.borrow_mut();
                    let dict = Arc::clone(eng.dict());
                    let r = eng.custom_dict_mut().import_file(&path, &dict);
                    if r.is_ok() {
                        let _ = eng.save_custom_dict();
                    }
                    r
                };
                match res {
                    Ok(n) => app
                        .settings
                        .set_custom_status(format!("✓ 已成功匯入 {} 筆自訂優先字詞", n)),
                    Err(e) => app.settings.set_custom_status(format!("⚠ 匯入失敗：{}", e)),
                }
                sync_settings_window(app);
            }
            SettingsAction::ExportCustomWords { path } => {
                let res = app.engine.borrow().custom_dict().export_file(&path);
                match res {
                    Ok(()) => {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        app.settings
                            .set_custom_status(format!("✓ 已匯出自訂優先詞庫至 {}", name));
                    }
                    Err(e) => app.settings.set_custom_status(format!("⚠ 匯出失敗：{}", e)),
                }
            }
        }
    }
}

fn dispatch_ipc_jobs(hwnd: HWND, app: &ServerApp) {
    let jobs = {
        let mut guard = match app.job_queue.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        std::mem::take(&mut *guard)
    };

    for job in jobs {
        let (resp, should_exit) = match job.req {
            IpcRequest::Ping => (
                IpcResponse::Pong {
                    version: env!("CARGO_PKG_VERSION").to_string(),
                },
                false,
            ),
            IpcRequest::TestKey { event } => {
                let handled = app.engine.borrow().will_handle_key(&event);
                (IpcResponse::TestKey { handled }, false)
            }
            IpcRequest::KeyEvent { event, client_id } => {
                if client_id != 0 {
                    app.active_client_id.set(client_id);
                }
                let mut r = app.engine.borrow_mut().handle_key(event);
                app.ui.update_state(&r.ui);
                // TSF DLL renders candidates inside this server's CandidateWindow and never reads
                // `r.ui.candidates`, so omit the full list from the Named Pipe response to keep IPC tiny.
                r.ui.candidates.clear();
                (IpcResponse::Engine(r), false)
            }
            IpcRequest::SetMode { mode } => {
                let mut eng = app.engine.borrow_mut();
                if eng.mode() != mode {
                    eng.set_mode(mode);
                    let r = eng.reset();
                    app.ui.update_state(&r.ui);
                }
                (IpcResponse::Ack, false)
            }
            IpcRequest::UpdateCaret {
                x,
                y,
                height,
                client_id,
            } => {
                let active = app.active_client_id.get();
                if client_id == 0 || active == 0 || active == client_id {
                    app.ui.set_caret_pos(x, y, height);
                }
                (IpcResponse::Ack, false)
            }
            IpcRequest::FocusChanged { focused, client_id } => {
                if focused {
                    if client_id != 0 {
                        app.active_client_id.set(client_id);
                    }
                } else {
                    let active = app.active_client_id.get();
                    if client_id == 0 || active == 0 || active == client_id {
                        app.active_client_id.set(0);
                        let r = app.engine.borrow_mut().reset();
                        app.ui.update_state(&r.ui);
                        let _ = app.engine.borrow_mut().save_user_dict();
                    }
                }
                (IpcResponse::Ack, false)
            }
            IpcRequest::Reset { client_id } => {
                let active = app.active_client_id.get();
                if client_id == 0 || active == 0 || active == client_id {
                    let mut r = app.engine.borrow_mut().reset();
                    app.ui.update_state(&r.ui);
                    r.ui.candidates.clear();
                    (IpcResponse::Engine(r), false)
                } else {
                    (IpcResponse::Ack, false)
                }
            }
            IpcRequest::GetConfig => (
                IpcResponse::Config(app.engine.borrow().config().clone()),
                false,
            ),
            IpcRequest::UpdateConfig { config } => {
                save_config(&app.config_path, &config);
                app.ui.apply_appearance(&config.appearance);
                *app.engine.borrow_mut().config_mut() = config;
                sync_settings_window(app);
                (IpcResponse::Ack, false)
            }
            IpcRequest::OpenSettings => {
                sync_settings_window(app);
                app.settings.show();
                (IpcResponse::Ack, false)
            }
            IpcRequest::Shutdown => (IpcResponse::Ack, true),
        };

        let _ = job.reply_tx.send((resp, should_exit));
        if should_exit {
            unsafe {
                PostQuitMessage(0);
                let _ = PostMessageW(Some(hwnd), WM_DESTROY, WPARAM(0), LPARAM(0));
            }
            break;
        }
    }
}

fn load_tray_icon() -> HICON {
    unsafe {
        if let Ok(module) = GetModuleHandleW(None) {
            let hinst: HINSTANCE = module.into();
            let cx = GetSystemMetrics(SM_CXSMICON).max(16);
            let cy = GetSystemMetrics(SM_CYSMICON).max(16);
            if let Ok(handle) = LoadImageW(
                Some(hinst),
                PCWSTR(1 as *const u16),
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR | LR_SHARED,
            ) && !handle.is_invalid()
            {
                return HICON(handle.0);
            }
            if let Ok(icon) = LoadIconW(Some(hinst), PCWSTR(1 as *const u16)) {
                return icon;
            }
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

fn write_tray_tip(nid: &mut NOTIFYICONDATAW, active_profile: &str) {
    let text = format!("SwiftBopo輸入法 — 詞庫：{}", active_profile);
    let tip: Vec<u16> = text.encode_utf16().collect();
    nid.szTip.fill(0);
    let len = tip.len().min(nid.szTip.len() - 1);
    nid.szTip[..len].copy_from_slice(&tip[..len]);
}

fn register_tray_icon(hwnd: HWND, active_profile: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        hIcon: load_tray_icon(),
        ..Default::default()
    };
    write_tray_tip(&mut nid, active_profile);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn update_tray_tooltip(hwnd: HWND, active_profile: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_TIP,
        ..Default::default()
    };
    write_tray_tip(&mut nid, active_profile);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn unregister_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn ensure_user_tip_enabled() {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\CTF\TIP\{E4A7B312-9C51-4F8A-B612-8D3C7E5A9104}"),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_ok()
        {
            let _ = RegCloseKey(hkey);
            type InstallLayoutOrTipFn = unsafe extern "system" fn(PCWSTR, u32) -> BOOL;
            if let Ok(hmod) = LoadLibraryW(w!("input.dll"))
                && let Some(proc) = GetProcAddress(hmod, s!("InstallLayoutOrTip"))
            {
                let func: InstallLayoutOrTipFn = std::mem::transmute(proc);
                let _ = func(
                    w!("0404:{E4A7B312-9C51-4F8A-B612-8D3C7E5A9104}{7B2F4D90-3A8E-41C5-9E71-2C6F8A4D3E19}"),
                    0,
                );
            }
        }
    }
}

fn show_tray_menu(hwnd: HWND, app: &ServerApp) {
    let (mode, cfg, profiles, active_profile_idx, active_profile_name) = {
        let eng = app.engine.borrow();
        let cd = eng.custom_dict();
        let profiles: Vec<(String, usize)> = cd
            .profiles()
            .iter()
            .map(|p| (p.name.clone(), p.entries.len()))
            .collect();
        (
            eng.mode(),
            eng.config().clone(),
            profiles,
            cd.active_profile_index(),
            cd.active_profile_name().to_string(),
        )
    };
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_OPEN_SETTINGS,
            w!("開啟設定視窗..."),
        );
        let _ = SetMenuDefaultItem(menu, CMD_OPEN_SETTINGS as u32, 0);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let mode_label = if mode == InputMode::Zhuyin {
            w!("目前模式：【注音】— 點擊切換為英文 (Shift)")
        } else {
            w!("目前模式：【英文】— 點擊切換為注音 (Shift)")
        };
        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_INPUT_MODE, mode_label);

        if let Ok(profile_submenu) = CreatePopupMenu() {
            for (idx, (name, word_count)) in profiles.iter().enumerate() {
                let cmd_id = CMD_CUSTOM_PROFILE_BASE + idx;
                if cmd_id > CMD_CUSTOM_PROFILE_MAX {
                    break;
                }
                let flag = if idx == active_profile_idx {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING | MF_UNCHECKED
                };
                let label: Vec<u16> = format!("{}（{} 詞）", name, word_count)
                    .encode_utf16()
                    .chain(Some(0))
                    .collect();
                let _ = AppendMenuW(profile_submenu, flag, cmd_id, PCWSTR(label.as_ptr()));
            }
            let parent_label: Vec<u16> = format!("優先字詞設定檔：【{}】", active_profile_name)
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let _ = AppendMenuW(
                menu,
                MF_POPUP,
                profile_submenu.0 as usize,
                PCWSTR(parent_label.as_ptr()),
            );
        }

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let space_flag = if !cfg.space_as_first_tone {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        let fuzzy_flag = if cfg.fuzzy.an_ang || cfg.fuzzy.adjacent_key_typo {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        let pair_flag = if cfg.auto_pair_brackets {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };

        let _ = AppendMenuW(
            menu,
            MF_STRING | space_flag,
            CMD_TOGGLE_SPACE_MODE,
            w!("智慧空白鍵（空白鍵確認首選／一聲免按）"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING | fuzzy_flag,
            CMD_TOGGLE_FUZZY,
            w!("模糊音與鄰近鍵智慧容錯"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING | pair_flag,
            CMD_TOGGLE_AUTOPAIR,
            w!("括號自動成對（「」『』（））"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_SAVE_USER_DICT,
            w!("立即儲存個人自學習詞庫"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, w!("結束背景解碼伺服器"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const ServerApp;
    match msg {
        WM_IPC_DISPATCH => {
            if !ptr.is_null() {
                dispatch_ipc_jobs(hwnd, unsafe { &*ptr });
            }
            LRESULT(0)
        }
        WM_SETTINGS_ACTION => {
            if !ptr.is_null() {
                dispatch_settings_actions(hwnd, unsafe { &*ptr });
            }
            LRESULT(0)
        }
        WM_TRAY_CALLBACK => {
            if !ptr.is_null() {
                let app = unsafe { &*ptr };
                match lparam.0 as u32 {
                    WM_RBUTTONUP => show_tray_menu(hwnd, app),
                    WM_LBUTTONDBLCLK => {
                        sync_settings_window(app);
                        app.settings.show();
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            if !ptr.is_null() {
                let app = unsafe { &*ptr };
                let cmd = wparam.0 & 0xFFFF;
                match cmd {
                    CMD_OPEN_SETTINGS => {
                        sync_settings_window(app);
                        app.settings.show();
                    }
                    CMD_TOGGLE_INPUT_MODE => {
                        let r = app.engine.borrow_mut().handle_key(KeyEvent {
                            code: KeyCode::ShiftTap,
                            shift: false,
                            ctrl: false,
                            alt: false,
                        });
                        app.ui.update_state(&r.ui);
                    }
                    CMD_TOGGLE_SPACE_MODE => {
                        {
                            let mut eng = app.engine.borrow_mut();
                            let cur = eng.config().space_as_first_tone;
                            eng.config_mut().space_as_first_tone = !cur;
                            save_config(&app.config_path, eng.config());
                        }
                        sync_settings_window(app);
                    }
                    CMD_TOGGLE_FUZZY => {
                        {
                            let mut eng = app.engine.borrow_mut();
                            let enable = !eng.config().fuzzy.adjacent_key_typo;
                            eng.config_mut().fuzzy.an_ang = enable;
                            eng.config_mut().fuzzy.en_eng = enable;
                            eng.config_mut().fuzzy.zh_z = enable;
                            eng.config_mut().fuzzy.ch_c = enable;
                            eng.config_mut().fuzzy.sh_s = enable;
                            eng.config_mut().fuzzy.adjacent_key_typo = enable;
                            save_config(&app.config_path, eng.config());
                        }
                        sync_settings_window(app);
                    }
                    CMD_TOGGLE_AUTOPAIR => {
                        {
                            let mut eng = app.engine.borrow_mut();
                            let cur = eng.config().auto_pair_brackets;
                            eng.config_mut().auto_pair_brackets = !cur;
                            save_config(&app.config_path, eng.config());
                        }
                        sync_settings_window(app);
                    }
                    CMD_SAVE_USER_DICT => {
                        let _ = app.engine.borrow_mut().save_user_dict();
                    }
                    CMD_EXIT => unsafe {
                        PostQuitMessage(0);
                    },
                    cmd if (CMD_CUSTOM_PROFILE_BASE..=CMD_CUSTOM_PROFILE_MAX).contains(&cmd) => {
                        let idx = cmd - CMD_CUSTOM_PROFILE_BASE;
                        let switched = {
                            let mut eng = app.engine.borrow_mut();
                            if eng.custom_dict_mut().switch_profile(idx) {
                                let _ = eng.save_custom_dict();
                                Some((
                                    eng.custom_dict().active_profile_name().to_string(),
                                    eng.mode(),
                                ))
                            } else {
                                None
                            }
                        };
                        if let Some((active_name, mode)) = switched {
                            update_tray_tooltip(hwnd, &active_name);
                            app.ui
                                .show_toast_at_cursor(format!("詞庫：{}", active_name), mode);
                            app.settings.set_custom_status(format!(
                                "✓ 已從系統匣切換至設定檔「{}」",
                                active_name
                            ));
                            sync_settings_window(app);
                        }
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => {
            if !ptr.is_null() {
                let app = unsafe { &*ptr };
                if app.wm_taskbar_created != 0 && msg == app.wm_taskbar_created {
                    // Re-register tray icon if Explorer shell starts/restarts after zhuyin-server at boot
                    let active_name = app
                        .engine
                        .borrow()
                        .custom_dict()
                        .active_profile_name()
                        .to_string();
                    register_tray_icon(hwnd, &active_name);
                    return LRESULT(0);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}
