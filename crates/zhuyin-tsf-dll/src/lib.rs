#![allow(non_snake_case)]

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, CloseHandle, E_FAIL, E_NOINTERFACE,
    HINSTANCE, HMODULE, LPARAM, POINT, RECT, S_FALSE, S_OK, WPARAM,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoInitializeEx, COINIT_APARTMENTTHREADED,
    IClassFactory, IClassFactory_Impl,
};
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW,
};
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessW, DETACHED_PROCESS, GetCurrentProcessId, PROCESS_INFORMATION,
    STARTUPINFOW,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::HiDpi::LogicalToPhysicalPointForPerMonitorDPI;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, HKL, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_F4, VK_F5,
    VK_F6, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB,
    VK_UP,
};
use windows::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, CLSID_TF_InputProcessorProfiles,
    GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION, GUID_COMPARTMENT_KEYBOARD_OPENCLOSE,
    GUID_TFCAT_TIP_KEYBOARD, GUID_TFCAT_TIPCAP_COMLESS, GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT, GUID_TFCAT_TIPCAP_SECUREMODE,
    GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT, GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
    INSERT_TEXT_AT_SELECTION_FLAGS, ITfCategoryMgr, ITfCompartmentEventSink,
    ITfCompartmentEventSink_Impl, ITfCompartmentMgr, ITfComposition, ITfCompositionSink,
    ITfCompositionSink_Impl, ITfContext, ITfContextComposition, ITfContextView, ITfDocumentMgr,
    ITfEditSession, ITfEditSession_Impl, ITfInputProcessorProfileMgr, ITfInsertAtSelection,
    ITfKeyEventSink, ITfKeyEventSink_Impl, ITfKeystrokeMgr, ITfRange, ITfSource,
    ITfTextInputProcessor_Impl, ITfTextInputProcessorEx, ITfTextInputProcessorEx_Impl,
    ITfThreadMgr, ITfThreadMgrEventSink, ITfThreadMgrEventSink_Impl, TF_AE_NONE,
    TF_DEFAULT_SELECTION, TF_ES_ASYNCDONTCARE, TF_ES_READ, TF_ES_READWRITE, TF_ES_SYNC,
    TF_IAS_QUERYONLY, TF_INVALID_COOKIE, TF_SELECTION,
};
use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo};
use windows::core::{
    BOOL, ComObjectInterface, GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR, Ref, implement, s,
    w,
};
use zhuyin_core::{EngineResponse, InputMode, KeyCode, KeyEvent};
use zhuyin_ipc::{IpcClient, IpcError, IpcRequest, IpcResponse};

/// Unique COM CLSID for Gboard Zhuyin PC Text Input Processor.
pub const CLSID_GBOARD_ZHUYIN_IME: GUID = GUID::from_u128(0xe4a7b312_9c51_4f8a_b612_8d3c7e5a9104);
/// Unique TSF Language Profile GUID (zh-TW).
pub const GUID_PROFILE_GBOARD_ZHUYIN: GUID =
    GUID::from_u128(0x7b2f4d90_3a8e_41c5_9e71_2c6f8a4d3e19);
const CLSID_STR: &str = "{E4A7B312-9C51-4F8A-B612-8D3C7E5A9104}";
const LANGID_ZH_TW: u16 = 0x0404;
const TIP_CATEGORIES: [GUID; 7] = [
    GUID_TFCAT_TIP_KEYBOARD,
    GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
    GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
    GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT,
    GUID_TFCAT_TIPCAP_COMLESS,
    GUID_TFCAT_TIPCAP_SECUREMODE,
];

static DLL_HMODULE: AtomicIsize = AtomicIsize::new(0);
static DLL_REF_COUNT: AtomicU32 = AtomicU32::new(0);
static NEXT_CLIENT_SEQ: AtomicU32 = AtomicU32::new(1);
static LAST_SERVER_LAUNCH_MS: AtomicU64 = AtomicU64::new(0);

fn next_ipc_client_id() -> u64 {
    let pid = unsafe { GetCurrentProcessId() } as u64;
    let seq = NEXT_CLIENT_SEQ.fetch_add(1, Ordering::Relaxed) as u64;
    (pid << 32) | seq
}

/// Rate-limited self-healing: if `zhuyin-server.exe` exited or failed to start at login,
/// spawn the sibling executable detached at most once every 3 seconds so the user recovers seamlessly.
fn try_launch_server_rate_limited() {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let prev = LAST_SERVER_LAUNCH_MS.load(Ordering::Relaxed);
    if now_ms.saturating_sub(prev) < 3000 {
        return;
    }
    if LAST_SERVER_LAUNCH_MS
        .compare_exchange(prev, now_ms, Ordering::SeqCst, Ordering::Relaxed)
        .is_err()
    {
        return;
    }

    let Ok(dll_path) = get_dll_path() else {
        return;
    };
    let Some(dir) = PathBuf::from(dll_path).parent().map(|p| p.to_path_buf()) else {
        return;
    };
    let server_exe = dir.join("zhuyin-server.exe");
    if !server_exe.exists() {
        return;
    }

    let mut cmd_wide: Vec<u16> = format!("\"{}\"", server_exe.display())
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    unsafe {
        if CreateProcessW(
            None,
            Some(PWSTR(cmd_wide.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_NO_WINDOW | DETACHED_PROCESS,
            None,
            None,
            &si,
            &mut pi,
        )
        .is_ok()
        {
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn DllMain(hinst: HINSTANCE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        DLL_HMODULE.store(hinst.0 as isize, Ordering::SeqCst);
    }
    BOOL(1)
}

#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if DLL_REF_COUNT.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || rclsid.is_null() || riid.is_null() {
        return E_FAIL;
    }
    unsafe {
        *ppv = std::ptr::null_mut();
        if *rclsid != CLSID_GBOARD_ZHUYIN_IME {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory: IClassFactory = TipClassFactory.into();
        factory.query(riid, ppv)
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn DllRegisterServer() -> HRESULT {
    match register_server_impl() {
        Ok(()) => S_OK,
        Err(e) => e.code(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn DllUnregisterServer() -> HRESULT {
    match unregister_server_impl() {
        Ok(()) => S_OK,
        Err(e) => e.code(),
    }
}

fn get_dll_path() -> windows::core::Result<String> {
    let raw = DLL_HMODULE.load(Ordering::SeqCst);
    let hmod = HMODULE(raw as *mut c_void);
    let mut buf = [0u16; 1024];
    let len = unsafe { GetModuleFileNameW(Some(hmod), &mut buf) } as usize;
    if len == 0 {
        return Err(windows::core::Error::from_win32());
    }
    Ok(String::from_utf16_lossy(&buf[..len]))
}

fn set_reg_sz(key: HKEY, name: PCWSTR, value: &str) -> windows::core::Result<()> {
    let wide: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let bytes =
        unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
    unsafe { RegSetValueExW(key, name, Some(0), REG_SZ, Some(bytes)) }.ok()
}

fn register_server_impl() -> windows::core::Result<()> {
    let dll_path = get_dll_path()?;
    let clsid_key_path: Vec<u16> = format!(r"CLSID\{CLSID_STR}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let inproc_key_path: Vec<u16> = format!(r"CLSID\{CLSID_STR}\InprocServer32")
        .encode_utf16()
        .chain(Some(0))
        .collect();

    let mut hk_clsid = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CLASSES_ROOT,
            PCWSTR(clsid_key_path.as_ptr()),
            Some(0),
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hk_clsid,
            None,
        )
        .ok()?;
    }
    let _ = set_reg_sz(hk_clsid, PCWSTR::null(), "SwiftBopo輸入法");
    unsafe {
        let _ = RegCloseKey(hk_clsid);
    }

    let mut hk_inproc = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CLASSES_ROOT,
            PCWSTR(inproc_key_path.as_ptr()),
            Some(0),
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hk_inproc,
            None,
        )
        .ok()?;
    }
    set_reg_sz(hk_inproc, PCWSTR::null(), &dll_path)?;
    set_reg_sz(hk_inproc, w!("ThreadingModel"), "Apartment")?;
    unsafe {
        let _ = RegCloseKey(hk_inproc);
    }

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let profile_mgr: ITfInputProcessorProfileMgr =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
        let desc: Vec<u16> = "SwiftBopo輸入法".encode_utf16().collect();
        let icon_file: Vec<u16> = dll_path.encode_utf16().collect();
        profile_mgr.RegisterProfile(
            &CLSID_GBOARD_ZHUYIN_IME,
            LANGID_ZH_TW,
            &GUID_PROFILE_GBOARD_ZHUYIN,
            &desc,
            &icon_file,
            0,
            HKL::default(),
            0,
            true,
            0,
        )?;

        let cat_mgr: ITfCategoryMgr =
            CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)?;
        for cat in TIP_CATEGORIES {
            cat_mgr.RegisterCategory(&CLSID_GBOARD_ZHUYIN_IME, &cat, &CLSID_GBOARD_ZHUYIN_IME)?;
        }
        install_layout_or_tip(false);
    }

    Ok(())
}

fn unregister_server_impl() -> windows::core::Result<()> {
    unsafe {
        install_layout_or_tip(true);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(cat_mgr) =
            CoCreateInstance::<_, ITfCategoryMgr>(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)
        {
            for cat in TIP_CATEGORIES {
                let _ = cat_mgr.UnregisterCategory(
                    &CLSID_GBOARD_ZHUYIN_IME,
                    &cat,
                    &CLSID_GBOARD_ZHUYIN_IME,
                );
            }
        }
        if let Ok(profile_mgr) = CoCreateInstance::<_, ITfInputProcessorProfileMgr>(
            &CLSID_TF_InputProcessorProfiles,
            None,
            CLSCTX_INPROC_SERVER,
        ) {
            let _ = profile_mgr.UnregisterProfile(
                &CLSID_GBOARD_ZHUYIN_IME,
                LANGID_ZH_TW,
                &GUID_PROFILE_GBOARD_ZHUYIN,
                0,
            );
        }
        let clsid_key_path: Vec<u16> = format!(r"CLSID\{CLSID_STR}")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let _ = RegDeleteTreeW(HKEY_CLASSES_ROOT, PCWSTR(clsid_key_path.as_ptr()));
        let tip_key_path: Vec<u16> = format!(r"SOFTWARE\Microsoft\CTF\TIP\{CLSID_STR}")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(tip_key_path.as_ptr()));
    }
    Ok(())
}

unsafe fn install_layout_or_tip(uninstall: bool) {
    type InstallLayoutOrTipFn = unsafe extern "system" fn(PCWSTR, u32) -> BOOL;
    if let Ok(hmod) = unsafe { LoadLibraryW(w!("input.dll")) }
        && let Some(proc) = unsafe { GetProcAddress(hmod, s!("InstallLayoutOrTip")) }
    {
        let func: InstallLayoutOrTipFn = unsafe { std::mem::transmute(proc) };
        let flags = if uninstall { 0x0000_0001 } else { 0 };
        let _ = unsafe {
            func(
                w!("0404:{E4A7B312-9C51-4F8A-B612-8D3C7E5A9104}{7B2F4D90-3A8E-41C5-9E71-2C6F8A4D3E19}"),
                flags,
            )
        };
    }
}

// ============================================================================
// COM Class Factory
// ============================================================================

#[implement(IClassFactory)]
struct TipClassFactory;

impl IClassFactory_Impl for TipClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Ref<'_, IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> windows::core::Result<()> {
        if ppvobject.is_null() || riid.is_null() {
            return Err(E_FAIL.into());
        }
        unsafe {
            *ppvobject = std::ptr::null_mut();
        }
        if !punkouter.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let tip: ITfTextInputProcessorEx = GboardZhuyinTip::new().into();
        let hr = unsafe { tip.query(riid, ppvobject) };
        if hr.is_ok() {
            Ok(())
        } else {
            Err(E_NOINTERFACE.into())
        }
    }

    fn LockServer(&self, flock: BOOL) -> windows::core::Result<()> {
        if flock.as_bool() {
            DLL_REF_COUNT.fetch_add(1, Ordering::SeqCst);
        } else {
            DLL_REF_COUNT.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

// ============================================================================
// Lightweight Windows TSF Text Input Processor (IPC Forwarder)
// ============================================================================

#[implement(
    ITfTextInputProcessorEx,
    ITfThreadMgrEventSink,
    ITfKeyEventSink,
    ITfCompositionSink,
    ITfCompartmentEventSink
)]
struct GboardZhuyinTip {
    thread_mgr: RefCell<Option<ITfThreadMgr>>,
    client_id: Cell<u32>,
    ipc_client_id: u64,
    thread_sink_cookie: Cell<u32>,
    openclose_sink_cookie: Cell<u32>,
    updating_compartment: Cell<bool>,
    composition: Rc<RefCell<Option<ITfComposition>>>,
    ipc: IpcClient,
    shift_down_alone: Cell<bool>,
    shift_press_time: Cell<Option<Instant>>,
    test_keydown_pending_vk: Cell<Option<u16>>,
}

impl GboardZhuyinTip {
    fn new() -> Self {
        DLL_REF_COUNT.fetch_add(1, Ordering::SeqCst);
        Self {
            thread_mgr: RefCell::new(None),
            client_id: Cell::new(0),
            ipc_client_id: next_ipc_client_id(),
            thread_sink_cookie: Cell::new(TF_INVALID_COOKIE),
            openclose_sink_cookie: Cell::new(TF_INVALID_COOKIE),
            updating_compartment: Cell::new(false),
            composition: Rc::new(RefCell::new(None)),
            ipc: IpcClient::default(),
            shift_down_alone: Cell::new(false),
            shift_press_time: Cell::new(None),
            test_keydown_pending_vk: Cell::new(None),
        }
    }
}

impl GboardZhuyinTip_Impl {
    fn send_ipc(&self, req: &IpcRequest) -> Result<IpcResponse, IpcError> {
        let res = self.ipc.send(req);
        if let Err(ref e) = res
            && e.is_pipe_not_found()
        {
            try_launch_server_rate_limited();
        }
        res
    }

    /// Keep `GUID_COMPARTMENT_KEYBOARD_OPENCLOSE` always = 1 (Open) so Windows 11 TSF never stops
    /// routing Shift key events in English mode, and update `GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION`
    /// (1 = TF_CONVERSIONMODE_NATIVE `中`, 0 = TF_CONVERSIONMODE_ALPHANUMERIC `英`) for the taskbar indicator!
    fn sync_mode_compartments(&self, mode: InputMode) {
        let Some(tm) = self.thread_mgr.borrow().clone() else {
            return;
        };
        if let Ok(comp_mgr) = tm.cast::<ITfCompartmentMgr>() {
            self.updating_compartment.set(true);
            if let Ok(open_comp) =
                unsafe { comp_mgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) }
            {
                let var_open = VARIANT::from(1i32);
                unsafe {
                    let _ = open_comp.SetValue(self.client_id.get(), &var_open);
                }
            }
            if let Ok(conv_comp) =
                unsafe { comp_mgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) }
            {
                let target = if mode == InputMode::Zhuyin { 1i32 } else { 0i32 };
                let var_conv = VARIANT::from(target);
                unsafe {
                    let _ = conv_comp.SetValue(self.client_id.get(), &var_conv);
                }
            }
            self.updating_compartment.set(false);
        }
    }

    fn apply_response(&self, context: &ITfContext, resp: &EngineResponse) {
        self.sync_mode_compartments(resp.ui.mode);
        let comp_sink: ITfCompositionSink =
            ComObjectInterface::<ITfCompositionSink>::as_interface_ref(self).to_owned();
        let session: ITfEditSession = ApplyResponseSession {
            context: context.clone(),
            composition_slot: self.composition.clone(),
            comp_sink,
            commit_text: resp.commit_text.clone(),
            caret_move_left: resp.caret_move_left,
            composition_text: resp.composition_text.clone(),
            ipc: IpcClient::default(),
            ipc_client_id: self.ipc_client_id,
        }
        .into();

        // Use TF_ES_ASYNCDONTCARE | TF_ES_READWRITE (just like WeaselTSF) so both synchronous
        // Win32 editors (Notepad) and asynchronous TSF stores (Chrome/Edge/VSCode/UWP) succeed!
        let _ = unsafe {
            context.RequestEditSession(
                self.client_id.get(),
                &session,
                TF_ES_ASYNCDONTCARE | TF_ES_READWRITE,
            )
        };
    }

    /// Arm standalone Shift-tap detection on initial Shift press.
    fn record_shift_press(&self, lparam: LPARAM) {
        if ctrl_or_alt_down() {
            self.shift_down_alone.set(false);
            self.shift_press_time.set(None);
        } else if (lparam.0 & 0x4000_0000) == 0 {
            // Bit 30 == 0 means fresh press (not key auto-repeat)
            self.shift_down_alone.set(true);
            self.shift_press_time.set(Some(Instant::now()));
        }
    }

    /// Trigger ShiftTap mode toggle directly on key-up (matching WeaselTSF + librime ascii_composer)
    /// and return FALSE to TSF so WM_KEYUP(VK_SHIFT) still passes cleanly to the host window!
    fn try_trigger_shift_tap(&self, pic: &Ref<'_, ITfContext>) {
        if !self.shift_down_alone.replace(false) {
            return;
        }
        let within_window = self
            .shift_press_time
            .replace(None)
            .is_some_and(|t0| t0.elapsed() <= Duration::from_millis(600));
        if !within_window || ctrl_or_alt_down() {
            return;
        }
        let ev = KeyEvent {
            code: KeyCode::ShiftTap,
            shift: false,
            ctrl: false,
            alt: false,
        };
        if let Ok(IpcResponse::Engine(resp)) = self.send_ipc(&IpcRequest::KeyEvent {
            event: ev,
            client_id: self.ipc_client_id,
        }) && resp.handled
        {
            self.sync_mode_compartments(resp.ui.mode);
            if let Ok(ctx) = pic.ok() {
                self.apply_response(ctx, &resp);
            }
        }
    }
}

impl Drop for GboardZhuyinTip {
    fn drop(&mut self) {
        DLL_REF_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

impl ITfTextInputProcessor_Impl for GboardZhuyinTip_Impl {
    fn Activate(&self, ptim: Ref<'_, ITfThreadMgr>, tid: u32) -> windows::core::Result<()> {
        let tm = ptim.ok()?.clone();
        self.client_id.set(tid);
        *self.thread_mgr.borrow_mut() = Some(tm.clone());

        // Advise thread focus sink
        if let Ok(source) = tm.cast::<ITfSource>() {
            let sink: ITfThreadMgrEventSink =
                ComObjectInterface::<ITfThreadMgrEventSink>::as_interface_ref(self).to_owned();
            if let Ok(cookie) = unsafe { source.AdviseSink(&ITfThreadMgrEventSink::IID, &sink) } {
                self.thread_sink_cookie.set(cookie);
            }
        }

        // Advise key event sink
        if let Ok(ks_mgr) = tm.cast::<ITfKeystrokeMgr>() {
            let ks_sink: ITfKeyEventSink =
                ComObjectInterface::<ITfKeyEventSink>::as_interface_ref(self).to_owned();
            unsafe {
                ks_mgr.AdviseKeyEventSink(tid, &ks_sink, true)?;
            }
        }

        // Initialize OPENCLOSE = 1 and INPUTMODE_CONVERSION = 1 (`中`), and watch taskbar clicks
        self.sync_mode_compartments(InputMode::Zhuyin);
        if let Ok(comp_mgr) = tm.cast::<ITfCompartmentMgr>()
            && let Ok(comp) =
                unsafe { comp_mgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) }
            && let Ok(src) = comp.cast::<ITfSource>()
        {
            let sink: ITfCompartmentEventSink =
                ComObjectInterface::<ITfCompartmentEventSink>::as_interface_ref(self).to_owned();
            if let Ok(cookie) = unsafe { src.AdviseSink(&ITfCompartmentEventSink::IID, &sink) } {
                self.openclose_sink_cookie.set(cookie);
            }
        }
        let _ = self.send_ipc(&IpcRequest::SetMode {
            mode: InputMode::Zhuyin,
        });
        Ok(())
    }

    fn Deactivate(&self) -> windows::core::Result<()> {
        let _ = self.ipc.send(&IpcRequest::FocusChanged {
            focused: false,
            client_id: self.ipc_client_id,
        });
        if let Some(tm) = self.thread_mgr.borrow_mut().take() {
            let oc_cookie = self.openclose_sink_cookie.replace(TF_INVALID_COOKIE);
            if oc_cookie != TF_INVALID_COOKIE
                && let Ok(comp_mgr) = tm.cast::<ITfCompartmentMgr>()
                && let Ok(comp) =
                    unsafe { comp_mgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) }
                && let Ok(src) = comp.cast::<ITfSource>()
            {
                unsafe {
                    let _ = src.UnadviseSink(oc_cookie);
                }
            }
            if let Ok(ks_mgr) = tm.cast::<ITfKeystrokeMgr>() {
                unsafe {
                    let _ = ks_mgr.UnadviseKeyEventSink(self.client_id.get());
                }
            }
            let cookie = self.thread_sink_cookie.replace(TF_INVALID_COOKIE);
            if cookie != TF_INVALID_COOKIE
                && let Ok(source) = tm.cast::<ITfSource>()
            {
                unsafe {
                    let _ = source.UnadviseSink(cookie);
                }
            }
        }
        *self.composition.borrow_mut() = None;
        Ok(())
    }
}

impl ITfTextInputProcessorEx_Impl for GboardZhuyinTip_Impl {
    fn ActivateEx(
        &self,
        ptim: Ref<'_, ITfThreadMgr>,
        tid: u32,
        _dwflags: u32,
    ) -> windows::core::Result<()> {
        ITfTextInputProcessor_Impl::Activate(self, ptim, tid)
    }
}

impl ITfThreadMgrEventSink_Impl for GboardZhuyinTip_Impl {
    fn OnInitDocumentMgr(&self, _pdim: Ref<'_, ITfDocumentMgr>) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnUninitDocumentMgr(&self, _pdim: Ref<'_, ITfDocumentMgr>) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnSetFocus(
        &self,
        pdimfocus: Ref<'_, ITfDocumentMgr>,
        _pdimprevfocus: Ref<'_, ITfDocumentMgr>,
    ) -> windows::core::Result<()> {
        let focused = !pdimfocus.is_null();
        let _ = self.ipc.send(&IpcRequest::FocusChanged {
            focused,
            client_id: self.ipc_client_id,
        });
        if !focused {
            *self.composition.borrow_mut() = None;
        }
        Ok(())
    }
    fn OnPushContext(&self, _pic: Ref<'_, ITfContext>) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnPopContext(&self, _pic: Ref<'_, ITfContext>) -> windows::core::Result<()> {
        Ok(())
    }
}

impl ITfCompositionSink_Impl for GboardZhuyinTip_Impl {
    fn OnCompositionTerminated(
        &self,
        _ecwrite: u32,
        pcomposition: Ref<'_, ITfComposition>,
    ) -> windows::core::Result<()> {
        // Only reset global engine state if the terminated composition is actually our active one;
        // stale/orphaned compositions terminated later by a host must not hide the live candidate bar!
        let is_current = match (self.composition.borrow().as_ref(), pcomposition.as_ref()) {
            (Some(cur), Some(term)) => cur == term,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if is_current {
            *self.composition.borrow_mut() = None;
            let _ = self.ipc.send(&IpcRequest::Reset {
                client_id: self.ipc_client_id,
            });
        }
        Ok(())
    }
}

impl ITfCompartmentEventSink_Impl for GboardZhuyinTip_Impl {
    fn OnChange(&self, rguid: *const GUID) -> windows::core::Result<()> {
        if self.updating_compartment.get() || rguid.is_null() {
            return Ok(());
        }
        if unsafe { *rguid } != GUID_COMPARTMENT_KEYBOARD_OPENCLOSE {
            return Ok(());
        }
        // When the user clicks the Windows Taskbar `中 / 英` icon, Windows toggles OPENCLOSE -> 0.
        // Just like WeaselTSF: toggle our Zhuyin/English mode and immediately restore OPENCLOSE = 1!
        let Some(tm) = self.thread_mgr.borrow().clone() else {
            return Ok(());
        };
        if let Ok(comp_mgr) = tm.cast::<ITfCompartmentMgr>()
            && let Ok(comp) =
                unsafe { comp_mgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) }
            && let Ok(val) = unsafe { comp.GetValue() }
            && let Ok(open_i32) = i32::try_from(&val)
            && open_i32 == 0
        {
            let ev = KeyEvent {
                code: KeyCode::ShiftTap,
                shift: false,
                ctrl: false,
                alt: false,
            };
            if let Ok(IpcResponse::Engine(resp)) = self.send_ipc(&IpcRequest::KeyEvent {
                event: ev,
                client_id: self.ipc_client_id,
            }) {
                self.sync_mode_compartments(resp.ui.mode);
            } else {
                self.sync_mode_compartments(InputMode::Zhuyin);
            }
        }
        Ok(())
    }
}

impl ITfKeyEventSink_Impl for GboardZhuyinTip_Impl {
    fn OnSetFocus(&self, fforeground: BOOL) -> windows::core::Result<()> {
        let _ = self.ipc.send(&IpcRequest::FocusChanged {
            focused: fforeground.as_bool(),
            client_id: self.ipc_client_id,
        });
        Ok(())
    }

    fn OnTestKeyDown(
        &self,
        pic: Ref<'_, ITfContext>,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> windows::core::Result<BOOL> {
        let vk = wparam.0 as u16;
        if is_shift_vk(vk) {
            self.test_keydown_pending_vk.set(None);
            self.record_shift_press(lparam);
            return Ok(BOOL(0));
        }

        // Any other key cancels standalone Shift-tap detection
        self.shift_down_alone.set(false);
        self.shift_press_time.set(None);
        if is_modifier_vk(vk) {
            self.test_keydown_pending_vk.set(None);
            return Ok(BOOL(0));
        }

        // Deduplicate multiple OnTestKeyDown calls for the same VK from apps like Word / RichEdit
        if self.test_keydown_pending_vk.get() == Some(vk) {
            return Ok(BOOL(1));
        }

        let Some(event) = translate_vk_event(vk) else {
            return Ok(BOOL(0));
        };
        let Ok(IpcResponse::Engine(resp)) = self.send_ipc(&IpcRequest::KeyEvent {
            event,
            client_id: self.ipc_client_id,
        }) else {
            return Ok(BOOL(0));
        };
        if !resp.handled {
            return Ok(BOOL(0));
        }
        if let Ok(ctx) = pic.ok() {
            self.apply_response(ctx, &resp);
        }
        self.test_keydown_pending_vk.set(Some(vk));
        Ok(BOOL(1))
    }

    fn OnKeyDown(
        &self,
        pic: Ref<'_, ITfContext>,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> windows::core::Result<BOOL> {
        let vk = wparam.0 as u16;
        if is_shift_vk(vk) {
            self.test_keydown_pending_vk.set(None);
            self.record_shift_press(lparam);
            return Ok(BOOL(0));
        }

        self.shift_down_alone.set(false);
        self.shift_press_time.set(None);
        if is_modifier_vk(vk) {
            self.test_keydown_pending_vk.set(None);
            return Ok(BOOL(0));
        }

        // Already processed during OnTestKeyDown for this exact VK!
        if self.test_keydown_pending_vk.take() == Some(vk) {
            return Ok(BOOL(1));
        }

        // Fallback for hosts that invoke OnKeyDown directly without OnTestKeyDown
        let Some(event) = translate_vk_event(vk) else {
            return Ok(BOOL(0));
        };
        let Ok(IpcResponse::Engine(resp)) = self.send_ipc(&IpcRequest::KeyEvent {
            event,
            client_id: self.ipc_client_id,
        }) else {
            return Ok(BOOL(0));
        };
        if !resp.handled {
            return Ok(BOOL(0));
        }
        if let Ok(ctx) = pic.ok() {
            self.apply_response(ctx, &resp);
        }
        Ok(BOOL(1))
    }

    fn OnTestKeyUp(
        &self,
        pic: Ref<'_, ITfContext>,
        wparam: WPARAM,
        _lparam: LPARAM,
    ) -> windows::core::Result<BOOL> {
        self.test_keydown_pending_vk.set(None);
        let vk = wparam.0 as u16;
        if is_shift_vk(vk) {
            self.try_trigger_shift_tap(&pic);
        }
        // Always return FALSE so WM_KEYUP(VK_SHIFT) passes through to the app (never leaves Shift stuck!)
        Ok(BOOL(0))
    }

    fn OnKeyUp(
        &self,
        pic: Ref<'_, ITfContext>,
        wparam: WPARAM,
        _lparam: LPARAM,
    ) -> windows::core::Result<BOOL> {
        self.test_keydown_pending_vk.set(None);
        let vk = wparam.0 as u16;
        if is_shift_vk(vk) {
            self.try_trigger_shift_tap(&pic);
        }
        Ok(BOOL(0))
    }

    fn OnPreservedKey(
        &self,
        _pic: Ref<'_, ITfContext>,
        _rguid: *const GUID,
    ) -> windows::core::Result<BOOL> {
        Ok(BOOL(0))
    }
}

#[inline]
fn is_shift_vk(vk: u16) -> bool {
    matches!(vk, 0x10 | 0xA0 | 0xA1)
}

#[inline]
fn is_modifier_vk(vk: u16) -> bool {
    matches!(vk, 0x11 | 0x12 | 0xA2..=0xA5 | 0x5B | 0x5C)
}

#[inline]
fn ctrl_or_alt_down() -> bool {
    unsafe {
        ((GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0)
            || ((GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0)
    }
}

/// Hardware-layout-independent Virtual-Key translator so Daqian keys and punctuation
/// work identically regardless of whether Windows has a US, Japanese JIS, or UK keyboard HKL.
fn translate_vk_event(vk: u16) -> Option<KeyEvent> {
    let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
    let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
    let alt = unsafe { (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };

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
        0x41..=0x5A => {
            let base = (b'a' + (vk as u8 - 0x41)) as char;
            let ch = if shift { base.to_ascii_uppercase() } else { base };
            Some(KeyCode::Char(ch))
        }
        0x30..=0x39 => {
            let ch = (b'0' + (vk as u8 - 0x30)) as char;
            Some(KeyCode::Char(ch))
        }
        0x60..=0x69 => {
            let ch = (b'0' + (vk as u8 - 0x60)) as char;
            Some(KeyCode::Char(ch))
        }
        0xBC => Some(KeyCode::Char(',')),
        0xBE => Some(KeyCode::Char('.')),
        0xBF => Some(KeyCode::Char('/')),
        0xBA => Some(KeyCode::Char(';')),
        0xDE => Some(KeyCode::Char('\'')),
        0xDB => Some(KeyCode::Char('[')),
        0xDD => Some(KeyCode::Char(']')),
        0xBD => Some(KeyCode::Char('-')),
        0xBB => Some(KeyCode::Char('=')),
        0xC0 => Some(KeyCode::Char('`')),
        _ => None,
    }?;

    Some(KeyEvent {
        code,
        shift,
        ctrl,
        alt,
    })
}

// ============================================================================
// TSF Edit Session: Commit text, update inline composition, and sync Caret Rect
// ============================================================================

#[implement(ITfEditSession)]
struct ApplyResponseSession {
    context: ITfContext,
    composition_slot: Rc<RefCell<Option<ITfComposition>>>,
    comp_sink: ITfCompositionSink,
    commit_text: Option<String>,
    caret_move_left: usize,
    composition_text: String,
    ipc: IpcClient,
    ipc_client_id: u64,
}

impl ITfEditSession_Impl for ApplyResponseSession_Impl {
    fn DoEditSession(&self, ec: u32) -> windows::core::Result<()> {
        let mut cur_comp = self.composition_slot.borrow().clone();

        // 1. If we have committed text, finalize composition or insert at selection
        if let Some(commit) = &self.commit_text {
            let wide: Vec<u16> = commit.encode_utf16().collect();
            if let Some(comp) = cur_comp.take() {
                if let Ok(range) = unsafe { comp.GetRange() } {
                    unsafe {
                        let _ = range.SetText(ec, 0, &wide);
                        let _ = range.Collapse(ec, windows::Win32::UI::TextServices::TF_ANCHOR_END);
                        if self.caret_move_left > 0 {
                            let mut shifted = 0i32;
                            let _ = range.ShiftStart(ec, -(self.caret_move_left as i32), &mut shifted, std::ptr::null());
                            let _ = range.Collapse(ec, windows::Win32::UI::TextServices::TF_ANCHOR_START);
                        }
                        let sel = [TF_SELECTION {
                            range: std::mem::ManuallyDrop::new(Some(range)),
                            style: windows::Win32::UI::TextServices::TF_SELECTIONSTYLE {
                                ase: TF_AE_NONE,
                                fInterimChar: BOOL(0),
                            },
                        }];
                        let _ = self.context.SetSelection(ec, &sel);
                        let _ = comp.EndComposition(ec);
                    }
                }
            } else if let Ok(insert) = self.context.cast::<ITfInsertAtSelection>() {
                if let Ok(range) = unsafe {
                    insert.InsertTextAtSelection(ec, INSERT_TEXT_AT_SELECTION_FLAGS(0), &wide)
                } {
                    unsafe {
                        let _ = range.Collapse(ec, windows::Win32::UI::TextServices::TF_ANCHOR_END);
                        if self.caret_move_left > 0 {
                            let mut shifted = 0i32;
                            let _ = range.ShiftStart(ec, -(self.caret_move_left as i32), &mut shifted, std::ptr::null());
                            let _ = range.Collapse(ec, windows::Win32::UI::TextServices::TF_ANCHOR_START);
                        }
                        let sel = [TF_SELECTION {
                            range: std::mem::ManuallyDrop::new(Some(range)),
                            style: windows::Win32::UI::TextServices::TF_SELECTIONSTYLE {
                                ase: TF_AE_NONE,
                                fInterimChar: BOOL(0),
                            },
                        }];
                        let _ = self.context.SetSelection(ec, &sel);
                    }
                }
            }
        }

        // 2. Update or end inline composition string
        if !self.composition_text.is_empty() {
            let wide: Vec<u16> = self.composition_text.encode_utf16().collect();
            if cur_comp.is_none()
                && let (Ok(ctx_comp), Ok(insert)) = (
                    self.context.cast::<ITfContextComposition>(),
                    self.context.cast::<ITfInsertAtSelection>(),
                )
            {
                if let Ok(range) =
                    unsafe { insert.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[]) }
                {
                    if let Ok(comp) =
                        unsafe { ctx_comp.StartComposition(ec, &range, &self.comp_sink) }
                    {
                        cur_comp = Some(comp);
                    }
                }
            }
            if let Some(comp) = &cur_comp
                && let Ok(range) = unsafe { comp.GetRange() }
            {
                unsafe {
                    let _ = range.SetText(ec, 0, &wide);
                    self.sync_caret_rect(ec, &range);
                }
            }
        } else {
            if let Some(comp) = cur_comp.take()
                && let Ok(range) = unsafe { comp.GetRange() }
            {
                unsafe {
                    let _ = range.SetText(ec, 0, &[]);
                    let _ = comp.EndComposition(ec);
                }
            }
            // Sync caret position for standalone popups (e.g. Shift mode toast or `` ` `` punctuation menu)
            let mut sel = [TF_SELECTION::default(); 1];
            let mut fetched = 0u32;
            if unsafe { self.context.GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched) }.is_ok()
                && fetched > 0
            {
                if let Some(range) = sel[0].range.as_ref() {
                    unsafe {
                        self.sync_caret_rect(ec, range);
                    }
                }
                unsafe {
                    std::mem::ManuallyDrop::drop(&mut sel[0].range);
                }
            }
        }

        *self.composition_slot.borrow_mut() = cur_comp;
        let _ = (TF_ES_SYNC, TF_ES_READ);
        Ok(())
    }
}

impl ApplyResponseSession {
    unsafe fn sync_caret_rect(&self, ec: u32, range: &ITfRange) {
        let mut resolved: Option<(i32, i32, i32)> = None;

        if let Ok(view) = unsafe { self.context.GetActiveView() } {
            let mut rc = RECT::default();
            let mut clipped = BOOL(0);
            if unsafe { view.GetTextExt(ec, range, &mut rc, &mut clipped) }.is_ok() {
                resolved = normalize_rect_to_physical(&view, rc);
            }
        }

        // Fallback when GetTextExt returns TS_E_NOLAYOUT or an invalid zero/sentinel rect:
        // query the active thread's Win32 caret rect via GetGUIThreadInfo + ClientToScreen.
        if resolved.is_none() {
            resolved = query_gui_thread_caret_physical();
        }

        if let Some((x, y, height)) = resolved {
            let _ = self.ipc.send(&IpcRequest::UpdateCaret {
                x,
                y,
                height,
                client_id: self.ipc_client_id,
            });
        }
    }
}

fn is_valid_rect(rc: RECT) -> bool {
    let all_zero = rc.left == 0 && rc.top == 0 && rc.right == 0 && rc.bottom == 0;
    let out_of_bounds =
        rc.left <= -10000 || rc.top <= -10000 || rc.left >= 32000 || rc.top >= 32000;
    !all_zero && !out_of_bounds
}

fn normalize_rect_to_physical(view: &ITfContextView, rc: RECT) -> Option<(i32, i32, i32)> {
    if !is_valid_rect(rc) {
        return None;
    }
    let mut tl = POINT {
        x: rc.left,
        y: rc.top,
    };
    let mut br = POINT {
        x: rc.right,
        y: rc.bottom,
    };
    if let Ok(hwnd) = unsafe { view.GetWnd() }
        && !hwnd.is_invalid()
    {
        unsafe {
            let _ = LogicalToPhysicalPointForPerMonitorDPI(Some(hwnd), &mut tl);
            let _ = LogicalToPhysicalPointForPerMonitorDPI(Some(hwnd), &mut br);
        }
    }
    let h = (br.y - tl.y).clamp(16, 120);
    Some((tl.x, tl.y, h))
}

fn query_gui_thread_caret_physical() -> Option<(i32, i32, i32)> {
    let mut gti = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(0, &mut gti) }.is_err() || gti.hwndCaret.is_invalid() {
        return None;
    }
    if gti.rcCaret.left == 0
        && gti.rcCaret.top == 0
        && gti.rcCaret.right == 0
        && gti.rcCaret.bottom == 0
    {
        return None;
    }
    let mut tl = POINT {
        x: gti.rcCaret.left,
        y: gti.rcCaret.top,
    };
    let mut br = POINT {
        x: gti.rcCaret.right,
        y: gti.rcCaret.bottom,
    };
    unsafe {
        if !ClientToScreen(gti.hwndCaret, &mut tl).as_bool()
            || !ClientToScreen(gti.hwndCaret, &mut br).as_bool()
        {
            return None;
        }
        let _ = LogicalToPhysicalPointForPerMonitorDPI(Some(gti.hwndCaret), &mut tl);
        let _ = LogicalToPhysicalPointForPerMonitorDPI(Some(gti.hwndCaret), &mut br);
    }
    let rc = RECT {
        left: tl.x,
        top: tl.y,
        right: br.x,
        bottom: br.y,
    };
    if !is_valid_rect(rc) {
        return None;
    }
    let h = (br.y - tl.y).clamp(16, 120);
    Some((tl.x, tl.y, h))
}
