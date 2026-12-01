pub mod settings;

pub use settings::{SettingsAction, SettingsSnapshot, SettingsWindow};

use anyhow::{Context, Result};
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_U, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1CreateFactory,
    ID2D1Factory, ID2D1HwndRenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, PAINTSTRUCT, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_DWORD, RegCloseKey, RegGetValueW, RegOpenKeyExW,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetCursorPos, GetSystemMetrics,
    GetWindowLongPtrW, HMENU, HWND_TOPMOST, IDC_ARROW, KillTimer, LWA_ALPHA, LoadCursorW,
    MA_NOACTIVATE, RegisterClassW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_PAINT, WM_TIMER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};
use zhuyin_core::{AppearanceConfig, CandidateKind, CustomColorScheme, InputMode, RgbColor, Tone, UiState};

const WINDOW_CLASS: PCWSTR = w!("SwiftBopoCandidateWindow");
const TIMER_HIDE_TOAST: usize = 77;

/// Opt the calling UI process into Per-Monitor DPI Awareness V2 (with V1 fallback) so
/// screen coordinates received from Per-Monitor DPI-Aware host apps match `SetWindowPos`
/// and `GetMonitorInfoW` 1:1 on high-DPI and mixed-DPI multi-monitor setups.
pub fn enable_per_monitor_dpi_awareness() {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_err() {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE);
        }
    }
}

#[derive(Debug, Clone)]
pub enum UiAction {
    SelectCandidate(usize),
    ToggleGrid,
    SetToneFilter(Option<Tone>),
}

#[derive(Debug, Clone)]
struct HitBox {
    rect: D2D_RECT_F,
    action: UiAction,
}

pub(crate) struct ThemePalette {
    pub(crate) bg: D2D1_COLOR_F,
    pub(crate) border: D2D1_COLOR_F,
    pub(crate) divider: D2D1_COLOR_F,
    pub(crate) accent: D2D1_COLOR_F,
    pub(crate) accent_soft: D2D1_COLOR_F,
    pub(crate) text_primary: D2D1_COLOR_F,
    pub(crate) text_secondary: D2D1_COLOR_F,
    pub(crate) text_on_accent: D2D1_COLOR_F,
    pub(crate) eng_badge: D2D1_COLOR_F,
    pub(crate) pill_bg: D2D1_COLOR_F,
    pub(crate) raw_bg: RgbColor,
    pub(crate) raw_pill_bg: RgbColor,
    pub(crate) raw_text_primary: RgbColor,
}

impl ThemePalette {
    pub(crate) fn from_colors(colors: &CustomColorScheme, bg_alpha: f32) -> Self {
        let dark = colors.bg.is_dark();
        let divider_rgb = colors.bg.blend(colors.border, 0.55);
        let accent_soft_rgb = colors.bg.blend(colors.accent, if dark { 0.24 } else { 0.14 });
        let pill_rgb = colors.bg.blend(colors.border, if dark { 0.42 } else { 0.34 });
        let eng_rgb = colors
            .accent
            .blend(colors.text_primary, if dark { 0.32 } else { 0.08 });

        Self {
            bg: rgb_f(colors.bg, bg_alpha),
            border: rgb_f(colors.border, 1.0),
            divider: rgb_f(divider_rgb, 1.0),
            accent: rgb_f(colors.accent, 1.0),
            accent_soft: rgb_f(accent_soft_rgb, 1.0),
            text_primary: rgb_f(colors.text_primary, 1.0),
            text_secondary: rgb_f(colors.text_secondary, 1.0),
            text_on_accent: rgb_f(colors.text_on_accent, 1.0),
            eng_badge: rgb_f(eng_rgb, 1.0),
            pill_bg: rgb_f(pill_rgb, 1.0),
            raw_bg: colors.bg,
            raw_pill_bg: pill_rgb,
            raw_text_primary: colors.text_primary,
        }
    }

    pub(crate) fn from_appearance(cfg: &AppearanceConfig) -> Self {
        let colors = cfg.resolved_colors(is_system_dark_mode());
        Self::from_colors(&colors, 0.98)
    }
}

pub(crate) fn rgb_f(c: RgbColor, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a,
    }
}

struct WindowInner {
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    render_target: RefCell<Option<ID2D1HwndRenderTarget>>,
    font_header: RefCell<IDWriteTextFormat>,
    font_cand: RefCell<IDWriteTextFormat>,
    font_small: RefCell<IDWriteTextFormat>,
    font_center: RefCell<IDWriteTextFormat>,
    appearance: RefCell<AppearanceConfig>,
    state: RefCell<Option<UiState>>,
    hit_boxes: RefCell<Vec<HitBox>>,
    on_action: RefCell<Option<Box<dyn FnMut(UiAction)>>>,
    width_dip: RefCell<f32>,
    height_dip: RefCell<f32>,
    caret_x: RefCell<i32>,
    caret_y: RefCell<i32>,
    caret_h: RefCell<i32>,
    caret_valid: Cell<bool>,
}

/// Caret-following modern Direct2D + DirectWrite floating Candidate Window.
/// Never steals focus (`WS_EX_NOACTIVATE` + `MA_NOACTIVATE`), supports Fluent Light/Dark mode,
/// horizontal bar view, and Gboard-style 2D Grid View with post-input tone filter pills.
pub struct CandidateWindow {
    hwnd: HWND,
    inner_ptr: *mut WindowInner,
}

impl CandidateWindow {
    pub fn create() -> Result<Self> {
        let d2d_factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .context("D2D1CreateFactory failed")?;
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .context("DWriteCreateFactory failed")?;

        let font_header = create_text_format(&dwrite_factory, 13.5, true, false)?;
        let font_cand = create_text_format(&dwrite_factory, 15.5, false, false)?;
        let font_small = create_text_format(&dwrite_factory, 11.5, false, false)?;
        let font_center = create_text_format(&dwrite_factory, 12.0, true, true)?;

        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            lpszClassName: WINDOW_CLASS,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW)? },
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }

        let inner = Box::new(WindowInner {
            d2d_factory,
            dwrite_factory,
            render_target: RefCell::new(None),
            font_header: RefCell::new(font_header),
            font_cand: RefCell::new(font_cand),
            font_small: RefCell::new(font_small),
            font_center: RefCell::new(font_center),
            appearance: RefCell::new(AppearanceConfig::default()),
            state: RefCell::new(None),
            hit_boxes: RefCell::new(Vec::new()),
            on_action: RefCell::new(None),
            width_dip: RefCell::new(420.0),
            height_dip: RefCell::new(86.0),
            caret_x: RefCell::new(200),
            caret_y: RefCell::new(200),
            caret_h: RefCell::new(24),
            caret_valid: Cell::new(false),
        });
        let inner_ptr = Box::into_raw(inner);

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                WINDOW_CLASS,
                w!("SwiftBopo UI"),
                WS_POPUP,
                200,
                200,
                420,
                86,
                None,
                Some(HMENU::default()),
                Some(hinstance),
                None,
            )
        }
        .context("CreateWindowExW failed")?;

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, inner_ptr as isize);
            let _ = SetLayeredWindowAttributes(
                hwnd,
                COLORREF(0),
                AppearanceConfig::default().clamped_opacity_byte(),
                LWA_ALPHA,
            );
        }

        Ok(Self { hwnd, inner_ptr })
    }

    pub fn apply_appearance(&self, cfg: &AppearanceConfig) {
        let inner = unsafe { &*self.inner_ptr };
        let scale = cfg.clamped_font_scale();
        *inner.appearance.borrow_mut() = cfg.clone();

        if let Ok(f) = create_text_format(&inner.dwrite_factory, 13.5 * scale, true, false) {
            *inner.font_header.borrow_mut() = f;
        }
        if let Ok(f) = create_text_format(&inner.dwrite_factory, 15.5 * scale, false, false) {
            *inner.font_cand.borrow_mut() = f;
        }
        if let Ok(f) = create_text_format(&inner.dwrite_factory, 11.5 * scale, false, false) {
            *inner.font_small.borrow_mut() = f;
        }
        if let Ok(f) = create_text_format(&inner.dwrite_factory, 12.0 * scale, true, true) {
            *inner.font_center.borrow_mut() = f;
        }

        unsafe {
            let _ = SetLayeredWindowAttributes(
                self.hwnd,
                COLORREF(0),
                cfg.clamped_opacity_byte(),
                LWA_ALPHA,
            );
        }

        let current_state = inner.state.borrow().clone();
        if let Some(st) = current_state {
            let (w_dip, h_dip) = if !st.visible && let Some(toast) = st.mode_toast.as_deref() {
                (toast_width_dip(toast), 40.0)
            } else {
                compute_window_size(&st, scale)
            };
            *inner.width_dip.borrow_mut() = w_dip;
            *inner.height_dip.borrow_mut() = h_dip;
            self.reposition(false);
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
                let _ = UpdateWindow(self.hwnd);
            }
        }
    }

    pub fn set_action_callback(&self, cb: impl FnMut(UiAction) + 'static) {
        let inner = unsafe { &*self.inner_ptr };
        *inner.on_action.borrow_mut() = Some(Box::new(cb));
    }

    pub fn set_caret_pos(&self, x: i32, y: i32, height: i32) {
        if !is_reasonable_caret(x, y, height) {
            return;
        }
        let inner = unsafe { &*self.inner_ptr };
        *inner.caret_x.borrow_mut() = x;
        *inner.caret_y.borrow_mut() = y;
        *inner.caret_h.borrow_mut() = height.clamp(16, 120);
        inner.caret_valid.set(true);
        if inner.state.borrow().is_some() {
            self.reposition(true);
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    pub fn update_state(&self, state: &UiState) {
        let inner = unsafe { &*self.inner_ptr };
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_HIDE_TOAST);
        }

        if !state.visible && state.mode_toast.is_none() {
            *inner.state.borrow_mut() = None;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            return;
        }

        // If no caret coordinate has been received yet, anchor near the mouse pointer rather than a hardcoded point
        if !inner.caret_valid.get() {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                *inner.caret_x.borrow_mut() = pt.x;
                *inner.caret_y.borrow_mut() = pt.y;
                *inner.caret_h.borrow_mut() = 24;
            }
        }

        let font_scale = inner.appearance.borrow().clamped_font_scale();
        let (w_dip, h_dip) = if !state.visible && let Some(toast) = state.mode_toast.as_deref() {
            (toast_width_dip(toast), 40.0)
        } else {
            compute_window_size(state, font_scale)
        };
        *inner.width_dip.borrow_mut() = w_dip;
        *inner.height_dip.borrow_mut() = h_dip;
        *inner.state.borrow_mut() = Some(state.clone());

        self.reposition(true);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(Some(self.hwnd), None, false);
            let _ = UpdateWindow(self.hwnd);
            if !state.visible && state.mode_toast.is_some() {
                let _ = SetTimer(Some(self.hwnd), TIMER_HIDE_TOAST, 1100, None);
            }
        }
    }

    /// Show a transient floating toast near the current cursor position (e.g. after switching profiles from tray).
    pub fn show_toast_at_cursor(&self, text: impl Into<String>, mode: InputMode) {
        let inner = unsafe { &*self.inner_ptr };
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            *inner.caret_x.borrow_mut() = pt.x;
            *inner.caret_y.borrow_mut() = pt.y;
            *inner.caret_h.borrow_mut() = 24;
            inner.caret_valid.set(true);
        }
        let toast_state = UiState {
            visible: false,
            mode,
            locked_text: String::new(),
            inline_preview: String::new(),
            pending_zhuyin: String::new(),
            raw_pending_keys: String::new(),
            candidates: Vec::new(),
            selected_index: 0,
            page_offset: 0,
            page_size: 9,
            grid_expanded: false,
            grid_cols: 5,
            grid_rows: 4,
            tone_filter: None,
            punctuation_menu: false,
            selecting: false,
            mode_toast: Some(text.into()),
        };
        self.update_state(&toast_state);
    }

    pub fn hide(&self) {
        let inner = unsafe { &*self.inner_ptr };
        *inner.state.borrow_mut() = None;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn reposition(&self, ensure_topmost: bool) {
        let inner = unsafe { &*self.inner_ptr };
        let cx = *inner.caret_x.borrow();
        let cy = *inner.caret_y.borrow();
        let ch = *inner.caret_h.borrow();

        let monitor = unsafe { MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTONEAREST) };
        let dpi = query_monitor_dpi(monitor, self.hwnd);
        let scale = dpi / 96.0;
        let w_px = (*inner.width_dip.borrow() * scale).ceil().max(1.0) as i32;
        let h_px = (*inner.height_dip.borrow() * scale).ceil().max(1.0) as i32;

        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (x, y) = if unsafe { GetMonitorInfoW(monitor, &mut mi).as_bool() } {
            compute_clamped_pos(cx, cy, ch, w_px, h_px, mi.rcWork)
        } else {
            (cx, cy + ch + 6)
        };

        let flags = if ensure_topmost {
            SWP_NOACTIVATE | SWP_SHOWWINDOW
        } else {
            SWP_NOACTIVATE | SWP_NOZORDER
        };

        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                w_px,
                h_px,
                flags,
            );
        }

        let resize_failed = {
            let rt_ref = inner.render_target.borrow();
            if let Some(rt) = rt_ref.as_ref() {
                unsafe {
                    rt.SetDpi(dpi, dpi);
                    rt.Resize(&D2D_SIZE_U {
                        width: w_px.max(1) as u32,
                        height: h_px.max(1) as u32,
                    })
                }
                .is_err()
            } else {
                false
            }
        };
        if resize_failed {
            // Render target lost (e.g. display reset / GPU recovery); force clean recreation on next paint
            *inner.render_target.borrow_mut() = None;
        }
    }
}

fn query_monitor_dpi(monitor: windows::Win32::Graphics::Gdi::HMONITOR, hwnd: HWND) -> f32 {
    let mut dpi_x = 0u32;
    let mut dpi_y = 0u32;
    if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_ok()
        && dpi_x >= 96
    {
        return dpi_x as f32;
    }
    unsafe { GetDpiForWindow(hwnd) }.max(96) as f32
}

fn is_reasonable_caret(x: i32, y: i32, height: i32) -> bool {
    if x == 0 && y == 0 && height <= 1 {
        return false;
    }
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    if vw > 0 && vh > 0 {
        let margin = 512;
        x >= vx - margin && x <= vx + vw + margin && y >= vy - margin && y <= vy + vh + margin
    } else {
        (-10000..=32000).contains(&x) && (-10000..=32000).contains(&y)
    }
}

/// Strictly clamps candidate window coordinates inside the target monitor's work area on all 4 edges.
fn compute_clamped_pos(cx: i32, cy: i32, ch: i32, w_px: i32, h_px: i32, work: RECT) -> (i32, i32) {
    let min_x = work.left + 8;
    let max_x = (work.right - w_px - 8).max(min_x);
    let x = cx.clamp(min_x, max_x);

    let min_y = work.top + 8;
    let max_y = (work.bottom - h_px - 8).max(min_y);
    let mut y = cy + ch + 6;
    if y > max_y {
        // Flip above caret if too close to taskbar/bottom edge
        y = cy - h_px - 6;
    }
    let y = y.clamp(min_y, max_y);
    (x, y)
}

impl Drop for CandidateWindow {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            drop(Box::from_raw(self.inner_ptr));
        }
    }
}

fn toast_width_dip(text: &str) -> f32 {
    let content_w: f32 = text
        .chars()
        .map(|c| if c.is_ascii() { 8.5 } else { 15.0 })
        .sum();
    (content_w + 36.0).clamp(152.0, 340.0)
}

fn compute_window_size(state: &UiState, font_scale: f32) -> (f32, f32) {
    let s = font_scale.clamp(0.85, 1.35);
    if state.grid_expanded {
        let cols = state.grid_cols.max(3) as f32;
        let rows = state.grid_rows.max(3) as f32;
        let w = (cols * 88.0 * s + 28.0).clamp(420.0, 680.0);
        let h = 38.0 + 34.0 + rows * (38.0 * s) + 18.0; // header + tone pills + grid + padding
        (w, h)
    } else {
        let visible_cnt = state
            .candidates
            .len()
            .saturating_sub(state.page_offset)
            .min(state.page_size);
        let mut est_w = 24.0_f32;
        for c in state
            .candidates
            .iter()
            .skip(state.page_offset)
            .take(visible_cnt)
        {
            let chars = c.text.chars().count() as f32;
            let item_w = (chars * 16.5 * s + 30.0 * s).max(52.0 * s);
            est_w += item_w + 5.0;
        }
        let header_w = (state.locked_text.chars().count() + state.pending_zhuyin.chars().count())
            as f32
            * 15.0
            * s
            + 180.0;
        let w = est_w.max(header_w).clamp(320.0, 1140.0);
        let h = (42.0 + 36.0 * s + 8.0).round();
        (w, h)
    }
}

pub(crate) fn create_text_format(
    factory: &IDWriteFactory,
    size: f32,
    bold: bool,
    centered: bool,
) -> Result<IDWriteTextFormat> {
    let weight = if bold {
        DWRITE_FONT_WEIGHT_SEMI_BOLD
    } else {
        DWRITE_FONT_WEIGHT_NORMAL
    };
    let fmt = unsafe {
        factory.CreateTextFormat(
            w!("Microsoft JhengHei UI"),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("zh-TW"),
        )
    }?;
    unsafe {
        fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        fmt.SetTextAlignment(if centered {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        })?;
    }
    Ok(fmt)
}

pub(crate) fn is_system_dark_mode() -> bool {
    let mut hkey = Default::default();
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
    };
    if opened.is_err() {
        return true;
    }
    let mut val: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let res = unsafe {
        RegGetValueW(
            hkey,
            None,
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    res.is_ok() && val == 0
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER => {
            if wparam.0 == TIMER_HIDE_TOAST {
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowInner;
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_HIDE_TOAST);
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                if !ptr.is_null() {
                    let inner = unsafe { &*ptr };
                    *inner.state.borrow_mut() = None;
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowInner;
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
            }
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                paint_window_with_recovery(hwnd, inner);
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowInner;
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                // Drop render target so it is cleanly recreated with the new display/DPI state
                *inner.render_target.borrow_mut() = None;
                if inner.state.borrow().is_some() {
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowInner;
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                let x_px = (lparam.0 & 0xFFFF) as i16 as f32;
                let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
                let scale = dpi / 96.0;
                let x_dip = x_px / scale;
                let y_dip = y_px / scale;

                let clicked_action = inner.hit_boxes.borrow().iter().find_map(|hb| {
                    if x_dip >= hb.rect.left
                        && x_dip <= hb.rect.right
                        && y_dip >= hb.rect.top
                        && y_dip <= hb.rect.bottom
                    {
                        Some(hb.action.clone())
                    } else {
                        None
                    }
                });
                if let Some(act) = clicked_action
                    && let Some(cb) = inner.on_action.borrow_mut().as_mut()
                {
                    cb(act);
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn ensure_render_target(hwnd: HWND, inner: &WindowInner) -> Result<ID2D1HwndRenderTarget> {
    let cx = *inner.caret_x.borrow();
    let cy = *inner.caret_y.borrow();
    let monitor = unsafe { MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTONEAREST) };
    let dpi = query_monitor_dpi(monitor, hwnd);

    if let Some(rt) = inner.render_target.borrow().as_ref() {
        unsafe {
            rt.SetDpi(dpi, dpi);
        }
        return Ok(rt.clone());
    }
    let scale = dpi / 96.0;
    let w_px = (*inner.width_dip.borrow() * scale).ceil().max(1.0) as u32;
    let h_px = (*inner.height_dip.borrow() * scale).ceil().max(1.0) as u32;

    let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
        dpiX: dpi,
        dpiY: dpi,
        ..Default::default()
    };
    let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
        hwnd,
        pixelSize: D2D_SIZE_U {
            width: w_px,
            height: h_px,
        },
        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
    };
    let rt = unsafe { inner.d2d_factory.CreateHwndRenderTarget(&rt_props, &hwnd_props) }?;
    *inner.render_target.borrow_mut() = Some(rt.clone());
    Ok(rt)
}

/// Paints the candidate window and immediately recovers once if Direct2D reports device loss
/// (e.g. after sleep/wake, UAC secure desktop, RDP reconnect, display change, or GPU reset).
fn paint_window_with_recovery(hwnd: HWND, inner: &WindowInner) {
    if paint_window(hwnd, inner).is_err() {
        *inner.render_target.borrow_mut() = None;
        if paint_window(hwnd, inner).is_err() {
            *inner.render_target.borrow_mut() = None;
        }
    }
}

fn paint_window(hwnd: HWND, inner: &WindowInner) -> Result<()> {
    let state_opt = inner.state.borrow().clone();
    let Some(state) = state_opt else {
        return Ok(());
    };

    let rt = ensure_render_target(hwnd, inner)?;
    let appearance = inner.appearance.borrow().clone();
    let palette = ThemePalette::from_appearance(&appearance);
    let font_scale = appearance.clamped_font_scale();

    let w = *inner.width_dip.borrow();
    let h = *inner.height_dip.borrow();
    let mut hit_boxes = Vec::new();

    unsafe {
        rt.BeginDraw();
    }
    // Always pair BeginDraw() with EndDraw(), even if brush creation or drawing returns Err!
    let draw_res =
        draw_window_contents(&rt, inner, &state, &palette, font_scale, w, h, &mut hit_boxes);
    let end_res = unsafe { rt.EndDraw(None, None) };

    if draw_res.is_err() || end_res.is_err() {
        *inner.render_target.borrow_mut() = None;
        draw_res?;
        end_res?;
    }

    *inner.hit_boxes.borrow_mut() = hit_boxes;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_window_contents(
    rt: &ID2D1HwndRenderTarget,
    inner: &WindowInner,
    state: &UiState,
    palette: &ThemePalette,
    font_scale: f32,
    w: f32,
    h: f32,
    hit_boxes: &mut Vec<HitBox>,
) -> Result<()> {
    let font_header = inner.font_header.borrow();
    let font_cand = inner.font_cand.borrow();
    let font_small = inner.font_small.borrow();
    let font_center = inner.font_center.borrow();

    unsafe {
        rt.Clear(Some(&palette.bg));

        let bg_brush = rt.CreateSolidColorBrush(&palette.bg, None)?;
        let border_brush = rt.CreateSolidColorBrush(&palette.border, None)?;
        let div_brush = rt.CreateSolidColorBrush(&palette.divider, None)?;
        let accent_brush = rt.CreateSolidColorBrush(&palette.accent, None)?;
        let accent_soft_brush = rt.CreateSolidColorBrush(&palette.accent_soft, None)?;
        let text_brush = rt.CreateSolidColorBrush(&palette.text_primary, None)?;
        let sub_brush = rt.CreateSolidColorBrush(&palette.text_secondary, None)?;
        let on_accent_brush = rt.CreateSolidColorBrush(&palette.text_on_accent, None)?;
        let eng_brush = rt.CreateSolidColorBrush(&palette.eng_badge, None)?;
        let pill_brush = rt.CreateSolidColorBrush(&palette.pill_bg, None)?;

        // Outer rounded card border
        let outer = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 1.0,
                top: 1.0,
                right: w - 1.0,
                bottom: h - 1.0,
            },
            radiusX: 10.0,
            radiusY: 10.0,
        };
        rt.FillRoundedRectangle(&outer, &bg_brush);
        rt.DrawRoundedRectangle(&outer, &border_brush, 1.2, None);

        // Compact Mode Toast rendering when pressing Shift to switch Zhuyin / English
        if !state.visible
            && let Some(toast) = &state.mode_toast
        {
            let badge = if state.mode == InputMode::Zhuyin { "注" } else { "EN" };
            let b_rect = D2D_RECT_F {
                left: 10.0,
                top: 8.0,
                right: 36.0,
                bottom: 32.0,
            };
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: b_rect,
                    radiusX: 5.0,
                    radiusY: 5.0,
                },
                &accent_brush,
            );
            draw_text(rt, badge, &font_center, &b_rect, &on_accent_brush);
            let label = if state.mode == InputMode::Zhuyin {
                "注音模式"
            } else {
                "英文模式"
            };
            let _ = toast;
            let t_rect = D2D_RECT_F {
                left: 44.0,
                top: 4.0,
                right: w - 8.0,
                bottom: 36.0,
            };
            draw_text(rt, label, &font_header, &t_rect, &text_brush);
            return Ok(());
        }

        // Top composition header bar (height: 34 DIP)
        let mode_badge = if state.punctuation_menu {
            "符號"
        } else if state.mode == InputMode::Zhuyin {
            "注"
        } else {
            "EN"
        };
        let badge_rect = D2D_RECT_F {
            left: 10.0,
            top: 7.0,
            right: if state.punctuation_menu { 46.0 } else { 34.0 },
            bottom: 29.0,
        };
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: badge_rect,
                radiusX: 5.0,
                radiusY: 5.0,
            },
            &accent_soft_brush,
        );
        draw_text(rt, mode_badge, &font_center, &badge_rect, &accent_brush);

        let header_text = if state.punctuation_menu {
            "全形標點符號（按數字或方向鍵選取）".to_string()
        } else if state.locked_text.is_empty() {
            state.pending_zhuyin.clone()
        } else {
            format!("{}｜{}", state.locked_text, state.pending_zhuyin)
        };
        let hint_w = if state.selecting && !state.punctuation_menu {
            92.0_f32
        } else {
            0.0_f32
        };
        let header_rect = D2D_RECT_F {
            left: badge_rect.right + 8.0,
            top: 4.0,
            right: (w - 44.0 - hint_w).max(badge_rect.right + 40.0),
            bottom: 32.0,
        };
        draw_text(rt, &header_text, &font_header, &header_rect, &text_brush);

        if state.selecting && !state.punctuation_menu {
            let hint_rect = D2D_RECT_F {
                left: w - 130.0,
                top: 7.0,
                right: w - 40.0,
                bottom: 29.0,
            };
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: hint_rect,
                    radiusX: 5.0,
                    radiusY: 5.0,
                },
                &accent_soft_brush,
            );
            draw_text(rt, "選字 1~9", &font_center, &hint_rect, &accent_brush);
        }

        // Expand/collapse Grid View button (`⌄` / `⌃`)
        let toggle_rect = D2D_RECT_F {
            left: w - 34.0,
            top: 6.0,
            right: w - 8.0,
            bottom: 30.0,
        };
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: toggle_rect,
                radiusX: 5.0,
                radiusY: 5.0,
            },
            &pill_brush,
        );
        draw_text(
            rt,
            if state.grid_expanded { "▲" } else { "▼" },
            &font_center,
            &toggle_rect,
            &sub_brush,
        );
        hit_boxes.push(HitBox {
            rect: toggle_rect,
            action: UiAction::ToggleGrid,
        });

        // Header separator line
        rt.FillRectangle(
            &D2D_RECT_F {
                left: 10.0,
                top: 35.0,
                right: w - 10.0,
                bottom: 36.0,
            },
            &div_brush,
        );

        if state.grid_expanded {
            // Post-input Tone Filter Pill Bar (全部 / 一聲 / ˊ / ˇ / ˋ / ˙)
            let tones: &[(Option<Tone>, &str)] = &[
                (None, "全部"),
                (Some(Tone::First), "一聲"),
                (Some(Tone::Second), "ˊ"),
                (Some(Tone::Third), "ˇ"),
                (Some(Tone::Fourth), "ˋ"),
                (Some(Tone::Neutral), "˙"),
            ];
            let mut tx = 12.0_f32;
            for &(tone_opt, label) in tones {
                let active = state.tone_filter == tone_opt;
                let pill_w = if label.chars().count() >= 2 { 44.0 } else { 32.0 };
                let r = D2D_RECT_F {
                    left: tx,
                    top: 42.0,
                    right: tx + pill_w,
                    bottom: 66.0,
                };
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: r,
                        radiusX: 6.0,
                        radiusY: 6.0,
                    },
                    if active { &accent_brush } else { &pill_brush },
                );
                draw_text(
                    rt,
                    label,
                    &font_center,
                    &r,
                    if active { &on_accent_brush } else { &sub_brush },
                );
                hit_boxes.push(HitBox {
                    rect: r,
                    action: UiAction::SetToneFilter(tone_opt),
                });
                tx += pill_w + 6.0;
            }

            // 2D Multi-Row Candidate Grid
            let cols = state.grid_cols.max(3);
            let rows = state.grid_rows.max(3);
            let grid_page_size = cols * rows;
            let cell_w = (w - 24.0) / cols as f32;
            let cell_h = 34.0 * font_scale;
            let start_y = 74.0_f32;

            for slot in 0..grid_page_size {
                let abs_idx = state.page_offset + slot;
                let Some(cand) = state.candidates.get(abs_idx) else {
                    break;
                };
                let row = slot / cols;
                let col = slot % cols;
                let cell = D2D_RECT_F {
                    left: 12.0 + col as f32 * cell_w + 2.0,
                    top: start_y + row as f32 * (cell_h + 4.0),
                    right: 12.0 + (col + 1) as f32 * cell_w - 2.0,
                    bottom: start_y + row as f32 * (cell_h + 4.0) + cell_h,
                };
                let is_selected = abs_idx == state.selected_index;
                if is_selected {
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: cell,
                            radiusX: 7.0,
                            radiusY: 7.0,
                        },
                        &accent_brush,
                    );
                } else {
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: cell,
                            radiusX: 7.0,
                            radiusY: 7.0,
                        },
                        &pill_brush,
                    );
                }

                let label = if slot < 9 {
                    format!("{} {}", slot + 1, cand.text)
                } else {
                    cand.text.clone()
                };
                let label_rect = D2D_RECT_F {
                    left: cell.left + 8.0,
                    top: cell.top,
                    right: cell.right - 4.0,
                    bottom: cell.bottom,
                };
                let brush = if is_selected {
                    &on_accent_brush
                } else if cand.kind == CandidateKind::EnglishMixed {
                    &eng_brush
                } else {
                    &text_brush
                };
                draw_text(rt, &label, &font_cand, &label_rect, brush);
                hit_boxes.push(HitBox {
                    rect: cell,
                    action: UiAction::SelectCandidate(abs_idx),
                });
            }
        } else {
            // Horizontal Candidate Bar (1..=9)
            let mut x = 10.0_f32;
            let bar_top = 42.0_f32;
            let bar_bottom = (h - 8.0).max(bar_top + 32.0);

            for slot in 0..state.page_size {
                let abs_idx = state.page_offset + slot;
                let Some(cand) = state.candidates.get(abs_idx) else {
                    break;
                };
                let char_cnt = cand.text.chars().count() as f32;
                let item_w = (char_cnt * 16.5 * font_scale + 30.0 * font_scale).max(52.0 * font_scale);
                if x + item_w > w - 10.0 && slot > 0 {
                    break;
                }
                let pill = D2D_RECT_F {
                    left: x,
                    top: bar_top,
                    right: x + item_w,
                    bottom: bar_bottom,
                };
                let is_selected = abs_idx == state.selected_index;
                if is_selected {
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: pill,
                            radiusX: 7.0,
                            radiusY: 7.0,
                        },
                        &accent_brush,
                    );
                }

                let num_rect = D2D_RECT_F {
                    left: pill.left + 6.0,
                    top: pill.top,
                    right: pill.left + 20.0 * font_scale.max(1.0),
                    bottom: pill.bottom,
                };
                draw_text(
                    rt,
                    &format!("{}", slot + 1),
                    &font_small,
                    &num_rect,
                    if is_selected { &on_accent_brush } else { &sub_brush },
                );

                let text_rect = D2D_RECT_F {
                    left: pill.left + 20.0 * font_scale.max(1.0),
                    top: pill.top,
                    right: pill.right - 4.0,
                    bottom: pill.bottom,
                };
                let txt_brush = if is_selected {
                    &on_accent_brush
                } else if cand.kind == CandidateKind::EnglishMixed {
                    &eng_brush
                } else {
                    &text_brush
                };
                draw_text(rt, &cand.text, &font_cand, &text_rect, txt_brush);

                hit_boxes.push(HitBox {
                    rect: pill,
                    action: UiAction::SelectCandidate(abs_idx),
                });
                x += item_w + 5.0;
            }
        }
    }

    Ok(())
}

/// Shared live candidate preview renderer embedded in the Appearance settings tab.
pub(crate) fn draw_candidate_preview(
    rt: &ID2D1HwndRenderTarget,
    dwrite: &IDWriteFactory,
    appearance: &AppearanceConfig,
    rect: D2D_RECT_F,
) -> Result<()> {
    let colors = appearance.resolved_colors(is_system_dark_mode());
    let alpha = (appearance.opacity.clamp(70, 100) as f32) / 100.0;
    let palette = ThemePalette::from_colors(&colors, alpha);
    let scale = appearance.clamped_font_scale();

    let font_header = create_text_format(dwrite, 13.5 * scale, true, false)?;
    let font_cand = create_text_format(dwrite, 15.5 * scale, false, false)?;
    let font_small = create_text_format(dwrite, 11.5 * scale, false, false)?;
    let font_center = create_text_format(dwrite, 12.0 * scale, true, true)?;

    let card_h = (42.0 + 36.0 * scale + 8.0).min(rect.bottom - rect.top - 12.0);
    let card_w = (rect.right - rect.left - 24.0).min(520.0);
    let cx = rect.left + ((rect.right - rect.left) - card_w) * 0.5;
    let cy = rect.top + ((rect.bottom - rect.top) - card_h) * 0.5;

    unsafe {
        // Subtle checkerboard backdrop so opacity slider effect is visually obvious
        let checker_a = if colors.bg.is_dark() {
            rgb_f(RgbColor::new(0x28, 0x2B, 0x33), 1.0)
        } else {
            rgb_f(RgbColor::new(0xE4, 0xE7, 0xEE), 1.0)
        };
        let checker_b = if colors.bg.is_dark() {
            rgb_f(RgbColor::new(0x1E, 0x20, 0x27), 1.0)
        } else {
            rgb_f(RgbColor::new(0xF3, 0xF5, 0xF9), 1.0)
        };
        let brush_ca = rt.CreateSolidColorBrush(&checker_a, None)?;
        let brush_cb = rt.CreateSolidColorBrush(&checker_b, None)?;
        let tile = 14.0_f32;
        let mut y = rect.top;
        let mut row = 0usize;
        while y < rect.bottom {
            let mut x = rect.left;
            let mut col = 0usize;
            while x < rect.right {
                let r = D2D_RECT_F {
                    left: x,
                    top: y,
                    right: (x + tile).min(rect.right),
                    bottom: (y + tile).min(rect.bottom),
                };
                rt.FillRectangle(&r, if (row + col) % 2 == 0 { &brush_ca } else { &brush_cb });
                x += tile;
                col += 1;
            }
            y += tile;
            row += 1;
        }

        let bg_brush = rt.CreateSolidColorBrush(&palette.bg, None)?;
        let border_brush = rt.CreateSolidColorBrush(&palette.border, None)?;
        let div_brush = rt.CreateSolidColorBrush(&palette.divider, None)?;
        let accent_brush = rt.CreateSolidColorBrush(&palette.accent, None)?;
        let accent_soft_brush = rt.CreateSolidColorBrush(&palette.accent_soft, None)?;
        let text_brush = rt.CreateSolidColorBrush(&palette.text_primary, None)?;
        let sub_brush = rt.CreateSolidColorBrush(&palette.text_secondary, None)?;
        let on_accent_brush = rt.CreateSolidColorBrush(&palette.text_on_accent, None)?;
        let eng_brush = rt.CreateSolidColorBrush(&palette.eng_badge, None)?;
        let pill_brush = rt.CreateSolidColorBrush(&palette.pill_bg, None)?;

        let card = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx,
                top: cy,
                right: cx + card_w,
                bottom: cy + card_h,
            },
            radiusX: 10.0,
            radiusY: 10.0,
        };
        rt.FillRoundedRectangle(&card, &bg_brush);
        rt.DrawRoundedRectangle(&card, &border_brush, 1.2, None);

        let badge_rect = D2D_RECT_F {
            left: cx + 10.0,
            top: cy + 7.0,
            right: cx + 34.0,
            bottom: cy + 29.0,
        };
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: badge_rect,
                radiusX: 5.0,
                radiusY: 5.0,
            },
            &accent_soft_brush,
        );
        draw_text(rt, "注", &font_center, &badge_rect, &accent_brush);

        let header_rect = D2D_RECT_F {
            left: badge_rect.right + 8.0,
            top: cy + 4.0,
            right: cx + card_w - 44.0,
            bottom: cy + 32.0,
        };
        draw_text(rt, "ㄋㄧˇ ㄏㄠˇ", &font_header, &header_rect, &text_brush);

        let toggle_rect = D2D_RECT_F {
            left: cx + card_w - 34.0,
            top: cy + 6.0,
            right: cx + card_w - 8.0,
            bottom: cy + 30.0,
        };
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: toggle_rect,
                radiusX: 5.0,
                radiusY: 5.0,
            },
            &pill_brush,
        );
        draw_text(rt, "▼", &font_center, &toggle_rect, &sub_brush);

        rt.FillRectangle(
            &D2D_RECT_F {
                left: cx + 10.0,
                top: cy + 35.0,
                right: cx + card_w - 10.0,
                bottom: cy + 36.0,
            },
            &div_brush,
        );

        let sample_cands: &[(&str, bool, bool)] = &[
            ("妳好", true, false),
            ("你好", false, false),
            ("擬好", false, false),
            ("Swift", false, true),
            ("你", false, false),
        ];
        let mut x = cx + 10.0;
        let bar_top = cy + 42.0;
        let bar_bottom = (cy + card_h - 8.0).max(bar_top + 28.0);
        for (idx, &(word, is_sel, is_eng)) in sample_cands.iter().enumerate() {
            let char_cnt = word.chars().count() as f32;
            let item_w = (char_cnt * 16.5 * scale + 30.0 * scale).max(50.0 * scale);
            if x + item_w > cx + card_w - 10.0 {
                break;
            }
            let pill = D2D_RECT_F {
                left: x,
                top: bar_top,
                right: x + item_w,
                bottom: bar_bottom,
            };
            if is_sel {
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: pill,
                        radiusX: 7.0,
                        radiusY: 7.0,
                    },
                    &accent_brush,
                );
            }
            let num_rect = D2D_RECT_F {
                left: pill.left + 6.0,
                top: pill.top,
                right: pill.left + 20.0 * scale.max(1.0),
                bottom: pill.bottom,
            };
            draw_text(
                rt,
                &format!("{}", idx + 1),
                &font_small,
                &num_rect,
                if is_sel { &on_accent_brush } else { &sub_brush },
            );
            let txt_rect = D2D_RECT_F {
                left: pill.left + 20.0 * scale.max(1.0),
                top: pill.top,
                right: pill.right - 4.0,
                bottom: pill.bottom,
            };
            let brush = if is_sel {
                &on_accent_brush
            } else if is_eng {
                &eng_brush
            } else {
                &text_brush
            };
            draw_text(rt, word, &font_cand, &txt_rect, brush);
            x += item_w + 5.0;
        }
    }
    Ok(())
}

pub(crate) unsafe fn draw_text(
    rt: &ID2D1HwndRenderTarget,
    text: &str,
    format: &IDWriteTextFormat,
    rect: &D2D_RECT_F,
    brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
) {
    let wide: Vec<u16> = OsStr::new(text).encode_wide().collect();
    unsafe {
        rt.DrawText(
            &wide,
            format,
            rect,
            brush,
            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamped_pos_keeps_window_on_screen_for_extreme_carets() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        // Normal caret
        assert_eq!(compute_clamped_pos(400, 300, 24, 420, 86, work), (400, 330));
        // Near bottom edge -> flips above caret
        assert_eq!(compute_clamped_pos(400, 1000, 24, 420, 86, work), (400, 908));
        // Extreme negative sentinel (-32000, -32000) -> clamped inside top-left work area
        assert_eq!(
            compute_clamped_pos(-32000, -32000, 24, 420, 86, work),
            (8, 8)
        );
        // Extreme positive off-screen (+5000, +5000) -> clamped inside bottom-right work area
        assert_eq!(
            compute_clamped_pos(5000, 5000, 24, 420, 86, work),
            (1920 - 420 - 8, 1040 - 86 - 8)
        );
    }
}
