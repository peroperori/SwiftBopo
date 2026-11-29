#![windows_subsystem = "windows"]

use anyhow::{Context, Result};
use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{self, Cursor};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH, FF_SWISS, GetStockObject,
    HBRUSH, HFONT, OUT_DEFAULT_PRECIS, WHITE_BRUSH, CLIP_DEFAULT_PRECIS,
};
use windows::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IPersistFile,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CW_USEDEFAULT,
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, HMENU, IDC_ARROW, IDYES, LoadCursorW, LoadIconW, MB_ICONERROR,
    MB_ICONINFORMATION,
    MB_ICONQUESTION, MB_OK, MB_YESNO, MSG, MessageBoxW, PostQuitMessage, RegisterClassW, SW_SHOW,
    SendMessageW, SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_SETFONT, WNDCLASSW, WS_CAPTION, WS_CHILD,
    WS_MINIMIZEBOX, WS_SYSMENU, WS_VISIBLE,
};
use windows::core::{Interface, PCWSTR, w};
use zip::ZipArchive;

const APP_NAME: &str = "SwiftBopo輸入法";
const APP_VERSION: &str = "1.1.0";
const APP_PUBLISHER: &str = "SwiftBopo Project";
const REG_KEY_NAME: &str = "SwiftBopo";
const DEFAULT_INSTALL_DIR: &str = r"C:\Program Files\SwiftBopo";
const LEGACY_INSTALL_DIR: &str = r"C:\Program Files\GboardZhuyinPC";
const START_MENU_DIR: &str = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\SwiftBopo輸入法";
const LEGACY_START_MENU_DIR: &str =
    r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Gboard 注音輸入法 (PC)";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const INSTALLER_CLASS: PCWSTR = w!("SwiftBopoInstallerWindow");
const ID_BTN_INSTALL: usize = 2001;
const ID_BTN_UNINSTALL: usize = 2002;
const ID_BTN_CLOSE: usize = 2003;
const ID_CHK_AUTOSTART: usize = 2010;
const ID_CHK_SHORTCUTS: usize = 2011;

static PAYLOAD_ZIP: &[u8] = include_bytes!(env!("ZHUYIN_PAYLOAD_ZIP_RESOLVED"));

struct InstallerOptions {
    install_dir: PathBuf,
    auto_start: bool,
    create_shortcuts: bool,
    launch_after: bool,
}

impl Default for InstallerOptions {
    fn default() -> Self {
        Self {
            install_dir: PathBuf::from(DEFAULT_INSTALL_DIR),
            auto_start: true,
            create_shortcuts: true,
            launch_after: true,
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let silent = args.iter().any(|a| a.eq_ignore_ascii_case("--silent") || a.eq_ignore_ascii_case("/S"));
    let uninstall = args
        .iter()
        .any(|a| a.eq_ignore_ascii_case("--uninstall") || a.eq_ignore_ascii_case("/uninstall"));
    let verify_only = args.iter().any(|a| a.eq_ignore_ascii_case("--verify-payload"));

    if verify_only {
        match verify_embedded_payload() {
            Ok(_) => std::process::exit(0),
            Err(_) => std::process::exit(2),
        }
    }

    if uninstall {
        if !silent {
            let confirm = msg_box(
                "解除安裝確認",
                "確定要解除安裝「SwiftBopo輸入法」並取消註冊系統輸入法嗎？\n（個人自學習詞庫位於 %LOCALAPPDATA%\\SwiftBopo，預設會保留）",
                MB_YESNO | MB_ICONQUESTION,
            );
            if confirm != IDYES.0 {
                return;
            }
        }
        match perform_uninstall(Path::new(DEFAULT_INSTALL_DIR)) {
            Ok(()) => {
                if !silent {
                    msg_box(
                        "解除安裝完成",
                        "已成功解除安裝「SwiftBopo輸入法」。",
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
            }
            Err(e) => {
                if !silent {
                    msg_box("解除安裝失敗", &format!("{e:#}"), MB_OK | MB_ICONERROR);
                }
                std::process::exit(1);
            }
        }
        return;
    }

    if silent {
        if perform_install(&InstallerOptions::default()).is_err() {
            std::process::exit(1);
        }
        return;
    }

    if let Err(e) = run_installer_gui() {
        msg_box("安裝程式錯誤", &format!("{e:#}"), MB_OK | MB_ICONERROR);
    }
}

fn verify_embedded_payload() -> Result<usize> {
    let cursor = Cursor::new(PAYLOAD_ZIP);
    let mut archive = ZipArchive::new(cursor).context("Embedded payload ZIP is invalid")?;
    let required = [
        "zhuyin_tsf_dll.dll",
        "zhuyin-server.exe",
        "zhuyin-sandbox.exe",
        "zhuyin-dict-builder.exe",
        "data/zhuyin.bin",
    ];
    let mut found = 0usize;
    for req in required {
        let mut f = archive
            .by_name(req)
            .with_context(|| format!("Missing required payload file: {req}"))?;
        if f.size() == 0 {
            anyhow::bail!("Empty required payload file: {req}");
        }
        let mut sink = io::sink();
        io::copy(&mut f, &mut sink)?;
        found += 1;
    }
    Ok(found)
}

// ============================================================================
// Core Install & Uninstall Logic
// ============================================================================

fn perform_install(opts: &InstallerOptions) -> Result<()> {
    // 1. Stop any running zhuyin-server.exe cleanly
    stop_running_server();

    // 2. Create destination directory and unpack embedded ZIP payload
    fs::create_dir_all(&opts.install_dir)
        .with_context(|| format!("無法建立安裝目錄：{}", opts.install_dir.display()))?;

    let cursor = Cursor::new(PAYLOAD_ZIP);
    let mut archive = ZipArchive::new(cursor).context("無法讀取內嵌安裝封裝")?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(rel_path) = entry.enclosed_name() else {
            continue;
        };
        let out_path = opts.install_dir.join(rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            // NTFS hot-replace: if an existing DLL/EXE is currently mapped into running apps,
            // rename the locked file aside and mark it for cleanup on reboot so upgrade never fails!
            let mut out_file = match File::create(&out_path) {
                Ok(f) => f,
                Err(_) if out_path.exists() => {
                    let pid = std::process::id();
                    let old_path = out_path.with_extension(format!("old.{pid}.{i}"));
                    let _ = fs::remove_file(&old_path);
                    fs::rename(&out_path, &old_path).with_context(|| {
                        format!("無法替換使用中的檔案：{}", out_path.display())
                    })?;
                    schedule_delete_on_reboot(&old_path);
                    File::create(&out_path).with_context(|| {
                        format!("無法寫入新檔案：{}", out_path.display())
                    })?
                }
                Err(e) => {
                    return Err(e).with_context(|| {
                        format!("無法寫入檔案：{}", out_path.display())
                    });
                }
            };
            io::copy(&mut entry, &mut out_file)?;
        }
    }

    // 3. Copy self as Uninstall.exe inside install_dir
    let uninstall_exe = opts.install_dir.join("Uninstall.exe");
    if let Ok(cur_exe) = std::env::current_exe()
        && cur_exe != uninstall_exe
    {
        let _ = fs::copy(&cur_exe, &uninstall_exe);
    }

    // 4. Register TSF COM DLL via regsvr32 /s
    let dll_path = opts.install_dir.join("zhuyin_tsf_dll.dll");
    let reg_status = Command::new("regsvr32.exe")
        .arg("/s")
        .arg(&dll_path)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .context("無法執行 regsvr32.exe 註冊輸入法 DLL")?;
    if !reg_status.success() {
        anyhow::bail!(
            "regsvr32 註冊 TSF DLL 失敗（結束碼：{:?}）。請確認以系統管理員身分執行。",
            reg_status.code()
        );
    }

    // 5. Write Windows Registry entries (Auto-start Run + Apps & Features Uninstall)
    let server_exe = opts.install_dir.join("zhuyin-server.exe");
    if opts.auto_start {
        register_autostart(&server_exe)?;
    }
    register_uninstall_entry(&opts.install_dir, &uninstall_exe, &server_exe)?;

    // 5b. Clean up legacy pre-rename GboardZhuyinPC artifacts (Run/Uninstall keys, Start Menu, old EXE)
    cleanup_legacy_gboard_install();

    // 6. Create Start Menu shortcuts
    if opts.create_shortcuts {
        let _ = create_start_menu_shortcuts(&opts.install_dir, &uninstall_exe);
    }

    // 7. Launch background zhuyin-server.exe via explorer.exe so Windows Shell spawns it
    // under the interactive logged-in user's Medium-integrity token instead of Elevated Admin!
    if opts.launch_after {
        let _ = Command::new("explorer.exe").arg(&server_exe).spawn();
    }

    Ok(())
}

fn perform_uninstall(install_dir: &Path) -> Result<()> {
    stop_running_server();

    let dll_path = install_dir.join("zhuyin_tsf_dll.dll");
    if dll_path.exists() {
        let _ = Command::new("regsvr32.exe")
            .arg("/u")
            .arg("/s")
            .arg(&dll_path)
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    // Remove Registry entries
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            Some(0),
            KEY_WRITE,
            &mut hkey,
        )
        .is_ok()
        {
            let _ = RegDeleteValueW(hkey, w!("SwiftBopo"));
            let _ = RegDeleteValueW(hkey, w!("GboardZhuyinPC"));
            let _ = RegCloseKey(hkey);
        }
        let _ = RegDeleteTreeW(
            HKEY_LOCAL_MACHINE,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SwiftBopo"),
        );
        let _ = RegDeleteTreeW(
            HKEY_LOCAL_MACHINE,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\GboardZhuyinPC"),
        );
    }

    // Remove Start Menu folder
    let _ = fs::remove_dir_all(START_MENU_DIR);

    // Remove installed files (mark locked DLL or self Uninstall.exe for delayed removal if busy)
    if install_dir.exists() {
        let self_exe = std::env::current_exe().ok();
        let pid = std::process::id();
        for (idx, rel) in [
            "zhuyin-server.exe",
            "zhuyin-sandbox.exe",
            "zhuyin-dict-builder.exe",
            "zhuyin_tsf_dll.dll",
            "README.md",
            "data\\zhuyin.bin",
            "data",
        ]
        .iter()
        .enumerate()
        {
            let p = install_dir.join(rel);
            if p.is_dir() {
                let _ = fs::remove_dir_all(&p);
            } else if p.exists() && fs::remove_file(&p).is_err() {
                // CRITICAL: NEVER register PendingFileRenameOperations on the canonical path
                // (e.g. zhuyin_tsf_dll.dll), otherwise reinstalling before reboot will have its new DLL
                // deleted on the next reboot! Always rename aside FIRST, then schedule deletion of the temp file!
                let temp_del = p.with_extension(format!("uninst.{pid}.{idx}"));
                let _ = fs::remove_file(&temp_del);
                if fs::rename(&p, &temp_del).is_ok() {
                    schedule_delete_on_reboot(&temp_del);
                }
            }
        }

        // If running from inside Uninstall.exe, rename Uninstall.exe to a temp `.uninst` name first,
        // then mark ONLY that renamed temp file for reboot cleanup (never touches canonical names!).
        let uninstall_exe = install_dir.join("Uninstall.exe");
        if self_exe.as_deref() == Some(uninstall_exe.as_path()) {
            let temp_self = install_dir.join(format!("Uninstall.uninst.{pid}.exe"));
            let _ = fs::remove_file(&temp_self);
            if fs::rename(&uninstall_exe, &temp_self).is_ok() {
                schedule_delete_on_reboot(&temp_self);
            }
        } else {
            let _ = fs::remove_file(&uninstall_exe);
            let _ = fs::remove_dir(install_dir);
        }
    }

    Ok(())
}

fn stop_running_server() {
    let _ = Command::new("taskkill.exe")
        .args(["/F", "/IM", "zhuyin-server.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    thread::sleep(Duration::from_millis(200));
}

/// Cleans up leftover registry entries, Start Menu shortcuts, and old executables from the
/// pre-rename `GboardZhuyinPC` installation so the old `zhuyin-server.exe` cannot conflict
/// with SwiftBopo. Any locked old DLL is renamed aside and scheduled for deletion on reboot.
fn cleanup_legacy_gboard_install() {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            Some(0),
            KEY_WRITE,
            &mut hkey,
        )
        .is_ok()
        {
            let _ = RegDeleteValueW(hkey, w!("GboardZhuyinPC"));
            let _ = RegCloseKey(hkey);
        }
        let _ = RegDeleteTreeW(
            HKEY_LOCAL_MACHINE,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\GboardZhuyinPC"),
        );
    }

    let _ = fs::remove_dir_all(LEGACY_START_MENU_DIR);

    let legacy_dir = Path::new(LEGACY_INSTALL_DIR);
    if legacy_dir.exists() {
        let pid = std::process::id();
        for (idx, rel) in [
            "zhuyin-server.exe",
            "zhuyin-sandbox.exe",
            "zhuyin-dict-builder.exe",
            "Uninstall.exe",
            "README.md",
            "zhuyin_tsf_dll.dll",
            "data",
        ]
        .iter()
        .enumerate()
        {
            let p = legacy_dir.join(rel);
            if p.is_dir() {
                let _ = fs::remove_dir_all(&p);
            } else if p.exists() && fs::remove_file(&p).is_err() {
                let temp_del = p.with_extension(format!("legacy.{pid}.{idx}"));
                let _ = fs::remove_file(&temp_del);
                if fs::rename(&p, &temp_del).is_ok() {
                    schedule_delete_on_reboot(&temp_del);
                }
            }
        }
        let _ = fs::remove_dir(legacy_dir);
    }
}

fn schedule_delete_on_reboot(path: &Path) {
    let wide = to_wide(path.to_string_lossy().as_ref());
    unsafe {
        let _ = MoveFileExW(PCWSTR(wide.as_ptr()), None, MOVEFILE_DELAY_UNTIL_REBOOT);
    }
}

fn register_autostart(server_exe: &Path) -> Result<()> {
    let mut hkey = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            Some(0),
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .context("無法開啟 Run 登錄機碼")?;
    }
    let val = format!("\"{}\"", server_exe.display());
    let res = set_reg_sz(hkey, REG_KEY_NAME, &val);
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    res
}

fn register_uninstall_entry(
    install_dir: &Path,
    uninstall_exe: &Path,
    server_exe: &Path,
) -> Result<()> {
    let mut hkey = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SwiftBopo"),
            Some(0),
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .context("無法寫入 Windows 應用程式與功能登錄項目")?;
    }

    let _ = set_reg_sz(hkey, "DisplayName", APP_NAME);
    let _ = set_reg_sz(hkey, "DisplayVersion", APP_VERSION);
    let _ = set_reg_sz(hkey, "Publisher", APP_PUBLISHER);
    let _ = set_reg_sz(hkey, "InstallLocation", &install_dir.display().to_string());
    let _ = set_reg_sz(
        hkey,
        "UninstallString",
        &format!("\"{}\" --uninstall", uninstall_exe.display()),
    );
    let _ = set_reg_sz(
        hkey,
        "QuietUninstallString",
        &format!("\"{}\" --uninstall --silent", uninstall_exe.display()),
    );
    let _ = set_reg_sz(hkey, "DisplayIcon", &format!("{},0", server_exe.display()));
    let _ = set_reg_dword(hkey, "EstimatedSize", 14_000);
    let _ = set_reg_dword(hkey, "NoModify", 1);
    let _ = set_reg_dword(hkey, "NoRepair", 1);

    unsafe {
        let _ = RegCloseKey(hkey);
    }
    Ok(())
}

fn create_start_menu_shortcuts(install_dir: &Path, uninstall_exe: &Path) -> Result<()> {
    fs::create_dir_all(START_MENU_DIR)?;
    let start_dir = Path::new(START_MENU_DIR);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let r1 = create_lnk(
        &start_dir.join("SwiftBopo輸入法背景服務.lnk"),
        &install_dir.join("zhuyin-server.exe"),
        "",
        install_dir,
        "啟動 SwiftBopo輸入法背景解碼與選字視窗服務",
    );
    let r_settings = create_lnk(
        &start_dir.join("SwiftBopo輸入法設定.lnk"),
        &install_dir.join("zhuyin-server.exe"),
        "--settings",
        install_dir,
        "開啟 SwiftBopo輸入法設定視窗（一般設定、自訂優先字詞、外觀配色）",
    );
    let r2 = create_lnk(
        &start_dir.join("SwiftBopo輸入法獨立測試台 (Sandbox).lnk"),
        &install_dir.join("zhuyin-sandbox.exe"),
        "gui",
        install_dir,
        "免切換系統輸入法直接測試 SwiftBopo輸入法與 Direct2D 懸浮選字窗",
    );
    let r3 = create_lnk(
        &start_dir.join("解除安裝 SwiftBopo輸入法.lnk"),
        uninstall_exe,
        "--uninstall",
        install_dir,
        "移除 SwiftBopo輸入法",
    );
    unsafe {
        CoUninitialize();
    }
    r1.and(r_settings).and(r2).and(r3)
}

fn create_lnk(
    lnk_path: &Path,
    target: &Path,
    args: &str,
    work_dir: &Path,
    desc: &str,
) -> Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let w_target = to_wide(&target.display().to_string());
        let w_args = to_wide(args);
        let w_dir = to_wide(&work_dir.display().to_string());
        let w_desc = to_wide(desc);
        link.SetPath(PCWSTR(w_target.as_ptr()))?;
        link.SetArguments(PCWSTR(w_args.as_ptr()))?;
        link.SetWorkingDirectory(PCWSTR(w_dir.as_ptr()))?;
        link.SetDescription(PCWSTR(w_desc.as_ptr()))?;

        let pf: IPersistFile = link.cast()?;
        let w_lnk = to_wide(&lnk_path.display().to_string());
        pf.Save(PCWSTR(w_lnk.as_ptr()), true)?;
    }
    Ok(())
}

fn set_reg_sz(key: HKEY, name: &str, value: &str) -> Result<()> {
    let w_name = to_wide(name);
    let w_val = to_wide(value);
    let bytes = unsafe { std::slice::from_raw_parts(w_val.as_ptr() as *const u8, w_val.len() * 2) };
    unsafe {
        RegSetValueExW(key, PCWSTR(w_name.as_ptr()), Some(0), REG_SZ, Some(bytes))
            .ok()
            .context("RegSetValueExW REG_SZ failed")
    }
}

fn set_reg_dword(key: HKEY, name: &str, value: u32) -> Result<()> {
    let w_name = to_wide(name);
    let bytes = value.to_le_bytes();
    unsafe {
        RegSetValueExW(
            key,
            PCWSTR(w_name.as_ptr()),
            Some(0),
            REG_DWORD,
            Some(&bytes),
        )
        .ok()
        .context("RegSetValueExW REG_DWORD failed")
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn msg_box(
    title: &str,
    body: &str,
    flags: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE,
) -> i32 {
    let wt = to_wide(title);
    let wb = to_wide(body);
    unsafe { MessageBoxW(None, PCWSTR(wb.as_ptr()), PCWSTR(wt.as_ptr()), flags).0 }
}

// ============================================================================
// Native Win32 Setup GUI
// ============================================================================

struct GuiHandles {
    chk_autostart: HWND,
    chk_shortcuts: HWND,
    lbl_status: HWND,
    busy: RefCell<bool>,
}

fn run_installer_gui() -> Result<()> {
    let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(gui_wnd_proc),
        hInstance: hinstance,
        lpszClassName: INSTALLER_CLASS,
        hIcon: unsafe { LoadIconW(Some(hinstance), PCWSTR(1 as *const u16)).unwrap_or_default() },
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW)? },
        hbrBackground: HBRUSH(unsafe { GetStockObject(WHITE_BRUSH) }.0),
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            INSTALLER_CLASS,
            w!("SwiftBopo輸入法 v1.1.0 安裝精靈"),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            520,
            340,
            None,
            Some(HMENU::default()),
            Some(hinstance),
            None,
        )
    }?;

    let font_title = create_ui_font(22, 700);
    let font_body = create_ui_font(15, 400);

    let lbl_title = create_child(
        hwnd,
        hinstance,
        w!("STATIC"),
        "SwiftBopo輸入法 — Windows 10/11 x64",
        WS_CHILD | WS_VISIBLE,
        24,
        18,
        460,
        30,
        0,
        font_title,
    )?;
    let _ = lbl_title;

    let _lbl_desc = create_child(
        hwnd,
        hinstance,
        w!("STATIC"),
        "完整支援：免按一聲連打、首音簡拼、遞進選詞、中英混輸、模糊音與鄰鍵容錯、Direct2D 2D 網格選字窗與事後聲調篩選。\n\n安裝位置：C:\\Program Files\\SwiftBopo",
        WS_CHILD | WS_VISIBLE,
        24,
        56,
        460,
        74,
        0,
        font_body,
    )?;

    let chk_autostart = create_child(
        hwnd,
        hinstance,
        w!("BUTTON"),
        "開機自動啟動背景解碼與選字視窗服務（建議）",
        WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        24,
        140,
        450,
        24,
        ID_CHK_AUTOSTART,
        font_body,
    )?;
    unsafe {
        SendMessageW(chk_autostart, BM_SETCHECK, Some(WPARAM(1)), None);
    }

    let chk_shortcuts = create_child(
        hwnd,
        hinstance,
        w!("BUTTON"),
        "建立開始功能表捷徑（含獨立測試台與解除安裝）",
        WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        24,
        170,
        450,
        24,
        ID_CHK_SHORTCUTS,
        font_body,
    )?;
    unsafe {
        SendMessageW(chk_shortcuts, BM_SETCHECK, Some(WPARAM(1)), None);
    }

    let lbl_status = create_child(
        hwnd,
        hinstance,
        w!("STATIC"),
        "準備就緒。點擊「立即安裝」將註冊系統 TSF 輸入法並啟動背景服務。",
        WS_CHILD | WS_VISIBLE,
        24,
        206,
        460,
        36,
        0,
        font_body,
    )?;

    let _btn_install = create_child(
        hwnd,
        hinstance,
        w!("BUTTON"),
        "立即安裝",
        WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
        24,
        252,
        140,
        36,
        ID_BTN_INSTALL,
        font_body,
    )?;

    let _btn_uninstall = create_child(
        hwnd,
        hinstance,
        w!("BUTTON"),
        "解除安裝",
        WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
        180,
        252,
        130,
        36,
        ID_BTN_UNINSTALL,
        font_body,
    )?;

    let _btn_close = create_child(
        hwnd,
        hinstance,
        w!("BUTTON"),
        "關閉",
        WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
        384,
        252,
        100,
        36,
        ID_BTN_CLOSE,
        font_body,
    )?;

    let handles = Box::into_raw(Box::new(GuiHandles {
        chk_autostart,
        chk_shortcuts,
        lbl_status,
        busy: RefCell::new(false),
    }));
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, handles as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0).as_bool() } {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(handles));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn create_child(
    parent: HWND,
    hinst: HINSTANCE,
    class: PCWSTR,
    text: &str,
    style: WINDOW_STYLE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
    font: HFONT,
) -> Result<HWND> {
    let w_text = to_wide(text);
    let child = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(w_text.as_ptr()),
            style,
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(id as *mut _)),
            Some(hinst),
            None,
        )
    }?;
    unsafe {
        SendMessageW(child, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
    }
    Ok(child)
}

fn create_ui_font(height: i32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            w!("Microsoft JhengHei UI"),
        )
    }
}

fn set_status(hwnd: HWND, text: &str) {
    let wt = to_wide(text);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wt.as_ptr()));
    }
}

unsafe extern "system" fn gui_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const GuiHandles;
            if !ptr.is_null() {
                let ui = unsafe { &*ptr };
                if *ui.busy.borrow() {
                    return LRESULT(0);
                }
                let id = wparam.0 & 0xFFFF;
                match id {
                    ID_BTN_INSTALL => {
                        *ui.busy.borrow_mut() = true;
                        set_status(ui.lbl_status, "正在解壓詞庫、註冊 Windows TSF 輸入法並啟動服務...");
                        let auto_start =
                            unsafe { SendMessageW(ui.chk_autostart, BM_GETCHECK, None, None).0 != 0 };
                        let create_shortcuts =
                            unsafe { SendMessageW(ui.chk_shortcuts, BM_GETCHECK, None, None).0 != 0 };
                        let opts = InstallerOptions {
                            install_dir: PathBuf::from(DEFAULT_INSTALL_DIR),
                            auto_start,
                            create_shortcuts,
                            launch_after: true,
                        };
                        match perform_install(&opts) {
                            Ok(()) => {
                                set_status(
                                    ui.lbl_status,
                                    "安裝完成！請按 Win + 空白鍵切換至「SwiftBopo輸入法」。",
                                );
                                msg_box(
                                    "安裝完成",
                                    "已成功安裝「SwiftBopo輸入法」！\n\n使用方式：\n1. 按 Win + 空白鍵 切換至「SwiftBopo輸入法」\n2. 系統匣右鍵可調整「智慧空白鍵 / 模糊音 / 自動成對括號」\n3. 亦可從開始功能表開啟「獨立測試台 (Sandbox)」即時試打",
                                    MB_OK | MB_ICONINFORMATION,
                                );
                            }
                            Err(e) => {
                                set_status(ui.lbl_status, "安裝失敗，請檢視錯誤訊息。");
                                msg_box("安裝失敗", &format!("{e:#}"), MB_OK | MB_ICONERROR);
                            }
                        }
                        *ui.busy.borrow_mut() = false;
                    }
                    ID_BTN_UNINSTALL => {
                        let ans = msg_box(
                            "解除安裝確認",
                            "確定要移除「SwiftBopo輸入法」嗎？",
                            MB_YESNO | MB_ICONQUESTION,
                        );
                        if ans == IDYES.0 {
                            *ui.busy.borrow_mut() = true;
                            set_status(ui.lbl_status, "正在停止服務並取消註冊輸入法...");
                            match perform_uninstall(Path::new(DEFAULT_INSTALL_DIR)) {
                                Ok(()) => {
                                    set_status(ui.lbl_status, "已成功解除安裝。");
                                    msg_box(
                                        "解除安裝完成",
                                        "已移除「SwiftBopo輸入法」。",
                                        MB_OK | MB_ICONINFORMATION,
                                    );
                                }
                                Err(e) => {
                                    set_status(ui.lbl_status, "解除安裝失敗。");
                                    msg_box("解除安裝失敗", &format!("{e:#}"), MB_OK | MB_ICONERROR);
                                }
                            }
                            *ui.busy.borrow_mut() = false;
                        }
                    }
                    ID_BTN_CLOSE => unsafe {
                        let _ = DestroyWindow(hwnd);
                    },
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
