use crate::{ThemePalette, create_text_format, draw_candidate_preview, draw_text, is_system_dark_mode, rgb_f};
use anyhow::{Context, Result};
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::{
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1CreateFactory,
    ID2D1Factory, ID2D1HwndRenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, EndPaint, FONT_CHARSET,
    FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, FW_NORMAL, GetMonitorInfoW, HBRUSH,
    HDC, HFONT, HGDIOBJ, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    PAINTSTRUCT, SetBkColor, SetTextColor, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{
    CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW, GetOpenFileNameW, GetSaveFileNameW,
    OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE, VK_RETURN, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EN_CHANGE, EN_KILLFOCUS, ES_AUTOHSCROLL,
    GWLP_USERDATA, GetClientRect, GetCursorPos, GetWindowLongPtrW, GetWindowTextW, HMENU,
    IDC_ARROW, IDYES, IsWindowVisible, LoadCursorW, MB_ICONWARNING, MB_YESNO, MSG, MessageBoxW,
    MoveWindow, RegisterClassW, SW_HIDE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER,
    SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_DPICHANGED,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETFONT,
    WNDCLASSW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
    WS_TABSTOP,
};
use windows::core::{PCWSTR, PWSTR, w};
use zhuyin_core::{
    AppearanceConfig, CustomWordEntry, EngineConfig, InputMode, PresetTheme, RgbColor, Syllable,
    ThemeMode, parse_reading_input,
};

const SETTINGS_CLASS: PCWSTR = w!("SwiftBopoSettingsWindow");
const EM_SETSEL: u32 = 0x00B1;
const WIN_W: f32 = 800.0;
const WIN_H: f32 = 640.0;

const ID_EDIT_WORD: usize = 201;
const ID_EDIT_READING: usize = 202;
const ID_EDIT_SEARCH: usize = 203;
const ID_EDIT_HEX: usize = 204;
const ID_EDIT_PROFILE_NAME: usize = 205;

#[derive(Debug, Clone)]
pub struct SettingsSnapshot {
    pub config: EngineConfig,
    pub custom_profiles: Vec<String>,
    pub active_custom_profile: usize,
    pub custom_words: Vec<CustomWordEntry>,
    pub learned_word_count: usize,
    pub autostart_enabled: bool,
}

#[derive(Debug, Clone)]
pub enum SettingsAction {
    UpdateConfig(EngineConfig),
    SaveUserDict,
    ClearUserDict,
    SetAutostart(bool),
    SwitchCustomProfile {
        index: usize,
    },
    CreateCustomProfile {
        name: String,
    },
    RenameCustomProfile {
        index: usize,
        name: String,
    },
    DuplicateCustomProfile {
        index: usize,
    },
    DeleteCustomProfile {
        index: usize,
    },
    UpsertCustomWord {
        word: String,
        syllables: Vec<Syllable>,
        priority: u8,
    },
    UpdateCustomWord {
        index: usize,
        word: String,
        syllables: Vec<Syllable>,
        priority: u8,
    },
    SetCustomWordPriority {
        index: usize,
        priority: u8,
    },
    RemoveCustomWord {
        index: usize,
    },
    ImportCustomWords {
        path: PathBuf,
    },
    ExportCustomWords {
        path: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProfileEditMode {
    Create,
    Rename(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    CustomWords,
    Appearance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColorSlot {
    Bg,
    Border,
    Accent,
    TextPrimary,
    TextSecondary,
    TextOnAccent,
}

impl ColorSlot {
    const ALL: &'static [(ColorSlot, &'static str)] = &[
        (ColorSlot::Bg, "視窗背景"),
        (ColorSlot::Border, "視窗邊框"),
        (ColorSlot::Accent, "強調選中色"),
        (ColorSlot::TextPrimary, "主要文字"),
        (ColorSlot::TextSecondary, "次要／序號文字"),
        (ColorSlot::TextOnAccent, "選中文字"),
    ];

    fn get(self, cfg: &AppearanceConfig) -> RgbColor {
        let colors = cfg.resolved_colors(is_system_dark_mode());
        match self {
            Self::Bg => colors.bg,
            Self::Border => colors.border,
            Self::Accent => colors.accent,
            Self::TextPrimary => colors.text_primary,
            Self::TextSecondary => colors.text_secondary,
            Self::TextOnAccent => colors.text_on_accent,
        }
    }

    fn set(self, cfg: &mut AppearanceConfig, color: RgbColor) {
        if cfg.theme_mode != ThemeMode::Custom {
            cfg.custom_colors = cfg.resolved_colors(is_system_dark_mode());
            cfg.theme_mode = ThemeMode::Custom;
        }
        match self {
            Self::Bg => cfg.custom_colors.bg = color,
            Self::Border => cfg.custom_colors.border = color,
            Self::Accent => cfg.custom_colors.accent = color,
            Self::TextPrimary => cfg.custom_colors.text_primary = color,
            Self::TextSecondary => cfg.custom_colors.text_secondary = color,
            Self::TextOnAccent => cfg.custom_colors.text_on_accent = color,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragSlider {
    FontScale,
    Opacity,
}

#[derive(Debug, Clone)]
enum HitAction {
    SwitchTab(SettingsTab),
    ToggleSpaceMode,
    ToggleAutoPair,
    SetDefaultMode(InputMode),
    SetPageSize(usize),
    ToggleAdjacentTypo,
    ToggleFuzzy(usize),
    ToggleUserLearning,
    SaveUserDict,
    ClearUserDict,
    ToggleAutostart,
    // Custom words tab — profiles
    SwitchCustomProfile(usize),
    ScrollProfiles(isize),
    BeginCreateProfile,
    BeginRenameProfile,
    SubmitProfileEdit,
    CancelProfileEdit,
    DuplicateProfile,
    DeleteProfile,
    // Custom words tab — words
    SelectEditorPriority(u8),
    SubmitCustomWord,
    CancelEditCustomWord,
    ImportCustomWords,
    ExportCustomWords,
    StepWordPriority { index: usize, delta: i8 },
    EditCustomWord { index: usize },
    RemoveCustomWord { index: usize },
    // Appearance tab
    SetThemeMode(ThemeMode),
    PickColorDialog(ColorSlot),
    BeginEditHex(ColorSlot),
    SetFontScaleDrag,
    SetOpacityDrag,
    ResetAppearance,
}

#[derive(Debug, Clone)]
struct HitRegion {
    rect: D2D_RECT_F,
    action: HitAction,
}

struct SettingsInner {
    hwnd: Cell<HWND>,
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    render_target: RefCell<Option<ID2D1HwndRenderTarget>>,
    font_title: IDWriteTextFormat,
    font_section: IDWriteTextFormat,
    font_body: IDWriteTextFormat,
    font_small: IDWriteTextFormat,
    font_center: IDWriteTextFormat,
    font_center_small: IDWriteTextFormat,
    // Child Win32 EDIT controls for native IME input & hex typing
    edit_word: Cell<HWND>,
    edit_reading: Cell<HWND>,
    edit_search: Cell<HWND>,
    edit_hex: Cell<HWND>,
    edit_profile_name: Cell<HWND>,
    edit_font: Cell<HFONT>,
    edit_bg_brush: Cell<HBRUSH>,
    edit_bg_rgb: Cell<RgbColor>,
    suppress_edit_events: Cell<bool>,
    // State
    tab: Cell<SettingsTab>,
    snapshot: RefCell<SettingsSnapshot>,
    hit_regions: RefCell<Vec<HitRegion>>,
    hover_index: Cell<Option<usize>>,
    // General tab status message
    general_status: RefCell<String>,
    // Custom words tab profile & editor state
    profile_edit_mode: Cell<Option<ProfileEditMode>>,
    profile_scroll_start: Cell<usize>,
    editor_priority: Cell<u8>,
    editing_index: Cell<Option<usize>>,
    reading_manual: Cell<bool>,
    search_query: RefCell<String>,
    list_scroll: Cell<f32>,
    custom_status: RefCell<String>,
    // Appearance tab state
    editing_hex_slot: Cell<Option<ColorSlot>>,
    dragging_slider: Cell<Option<DragSlider>>,
    custom_dialog_colors: RefCell<[COLORREF; 16]>,
    // Callbacks
    on_action: RefCell<Option<Box<dyn FnMut(SettingsAction)>>>,
    on_lookup_reading: RefCell<Option<Box<dyn Fn(&str) -> Option<String>>>>,
}

pub struct SettingsWindow {
    hwnd: HWND,
    inner_ptr: *mut SettingsInner,
}

impl SettingsWindow {
    pub fn create(initial: SettingsSnapshot) -> Result<Self> {
        let d2d_factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .context("D2D1CreateFactory (settings) failed")?;
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .context("DWriteCreateFactory (settings) failed")?;

        let font_title = create_text_format(&dwrite_factory, 18.0, true, false)?;
        let font_section = create_text_format(&dwrite_factory, 13.5, true, false)?;
        let font_body = create_text_format(&dwrite_factory, 13.0, false, false)?;
        let font_small = create_text_format(&dwrite_factory, 11.5, false, false)?;
        let font_center = create_text_format(&dwrite_factory, 12.5, true, true)?;
        let font_center_small = create_text_format(&dwrite_factory, 11.5, false, true)?;

        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinstance,
            lpszClassName: SETTINGS_CLASS,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW)? },
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }

        let init_palette = ThemePalette::from_appearance(&initial.config.appearance);
        let init_brush = unsafe { CreateSolidBrush(COLORREF(init_palette.raw_pill_bg.to_colorref())) };

        let inner = Box::new(SettingsInner {
            hwnd: Cell::new(HWND::default()),
            d2d_factory,
            dwrite_factory,
            render_target: RefCell::new(None),
            font_title,
            font_section,
            font_body,
            font_small,
            font_center,
            font_center_small,
            edit_word: Cell::new(HWND::default()),
            edit_reading: Cell::new(HWND::default()),
            edit_search: Cell::new(HWND::default()),
            edit_hex: Cell::new(HWND::default()),
            edit_profile_name: Cell::new(HWND::default()),
            edit_font: Cell::new(HFONT::default()),
            edit_bg_brush: Cell::new(init_brush),
            edit_bg_rgb: Cell::new(init_palette.raw_pill_bg),
            suppress_edit_events: Cell::new(false),
            tab: Cell::new(SettingsTab::General),
            snapshot: RefCell::new(initial),
            hit_regions: RefCell::new(Vec::new()),
            hover_index: Cell::new(None),
            general_status: RefCell::new(String::new()),
            profile_edit_mode: Cell::new(None),
            profile_scroll_start: Cell::new(0),
            editor_priority: Cell::new(1),
            editing_index: Cell::new(None),
            reading_manual: Cell::new(false),
            search_query: RefCell::new(String::new()),
            list_scroll: Cell::new(0.0),
            custom_status: RefCell::new(
                "輸入字詞後會自動帶出注音，可手動修改讀音或輸入大千鍵盤碼。".into(),
            ),
            editing_hex_slot: Cell::new(None),
            dragging_slider: Cell::new(None),
            custom_dialog_colors: RefCell::new([COLORREF(0x00FFFFFF); 16]),
            on_action: RefCell::new(None),
            on_lookup_reading: RefCell::new(None),
        });
        let inner_ptr = Box::into_raw(inner);

        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                SETTINGS_CLASS,
                w!("SwiftBopo 輸入法設定"),
                style,
                160,
                120,
                820,
                680,
                None,
                Some(HMENU::default()),
                Some(hinstance),
                None,
            )
        }
        .context("CreateWindowExW (settings) failed")?;

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, inner_ptr as isize);
            let inner_ref = &*inner_ptr;
            inner_ref.hwnd.set(hwnd);

            let dpi = GetDpiForWindow(hwnd).max(96);
            resize_window_to_dip(hwnd, WIN_W, WIN_H, dpi);
            let font = create_gdi_font(dpi);
            inner_ref.edit_font.set(font);

            let edit_style =
                WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
            let edit_word = create_edit(hwnd, hinstance, ID_EDIT_WORD, edit_style, font)?;
            let edit_reading = create_edit(hwnd, hinstance, ID_EDIT_READING, edit_style, font)?;
            let edit_search = create_edit(hwnd, hinstance, ID_EDIT_SEARCH, edit_style, font)?;
            let edit_hex = create_edit(hwnd, hinstance, ID_EDIT_HEX, edit_style, font)?;
            let edit_profile_name =
                create_edit(hwnd, hinstance, ID_EDIT_PROFILE_NAME, edit_style, font)?;

            inner_ref.edit_word.set(edit_word);
            inner_ref.edit_reading.set(edit_reading);
            inner_ref.edit_search.set(edit_search);
            inner_ref.edit_hex.set(edit_hex);
            inner_ref.edit_profile_name.set(edit_profile_name);

            sync_dwm_dark_titlebar(hwnd, inner_ref);
            layout_child_edits(hwnd, inner_ref);
        }

        Ok(Self { hwnd, inner_ptr })
    }

    pub fn set_action_callback(&self, cb: impl FnMut(SettingsAction) + 'static) {
        let inner = unsafe { &*self.inner_ptr };
        *inner.on_action.borrow_mut() = Some(Box::new(cb));
    }

    pub fn set_lookup_reading_callback(&self, cb: impl Fn(&str) -> Option<String> + 'static) {
        let inner = unsafe { &*self.inner_ptr };
        *inner.on_lookup_reading.borrow_mut() = Some(Box::new(cb));
    }

    pub fn sync_snapshot(&self, snapshot: SettingsSnapshot) {
        let inner = unsafe { &*self.inner_ptr };
        let prev_active = inner.snapshot.borrow().active_custom_profile;
        let next_active = snapshot.active_custom_profile;
        let max_start = snapshot.custom_profiles.len().saturating_sub(1);
        let cur_start = inner.profile_scroll_start.get().min(max_start);
        if next_active < cur_start {
            inner.profile_scroll_start.set(next_active);
        } else {
            inner.profile_scroll_start.set(cur_start);
        }
        if prev_active != next_active {
            inner.editing_index.set(None);
            inner.list_scroll.set(0.0);
        }
        *inner.snapshot.borrow_mut() = snapshot;
        sync_dwm_dark_titlebar(self.hwnd, inner);
        refresh_edit_brush(inner);
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn set_custom_status(&self, msg: impl Into<String>) {
        let inner = unsafe { &*self.inner_ptr };
        *inner.custom_status.borrow_mut() = msg.into();
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn show(&self) {
        let inner = unsafe { &*self.inner_ptr };
        unsafe {
            let already_visible = IsWindowVisible(self.hwnd).as_bool();
            if !already_visible {
                center_on_cursor_monitor(self.hwnd);
            }
            sync_dwm_dark_titlebar(self.hwnd, inner);
            layout_child_edits(self.hwnd, inner);
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = ShowWindow(self.hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = InvalidateRect(Some(self.hwnd), None, false);
            let _ = UpdateWindow(self.hwnd);
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// Intercept Enter / Escape / Tab keys for embedded EDIT controls in the main Win32 message loop.
    /// Returns `true` if the message was handled and should not be dispatched further.
    pub fn intercept_message(&self, msg: &MSG) -> bool {
        if msg.message != WM_KEYDOWN {
            return false;
        }
        let inner = unsafe { &*self.inner_ptr };
        let vk = (msg.wParam.0 & 0xFFFF) as u16;
        let target = msg.hwnd;
        let edit_word = inner.edit_word.get();
        let edit_reading = inner.edit_reading.get();
        let edit_search = inner.edit_search.get();
        let edit_hex = inner.edit_hex.get();
        let edit_profile_name = inner.edit_profile_name.get();

        if target == edit_profile_name {
            if vk == VK_RETURN.0 {
                submit_profile_name_edit(self.hwnd, inner);
                return true;
            }
            if vk == VK_ESCAPE.0 {
                cancel_profile_name_edit(self.hwnd, inner);
                return true;
            }
        } else if target == edit_word || target == edit_reading {
            if vk == VK_RETURN.0 {
                submit_custom_word_form(self.hwnd, inner);
                return true;
            }
            if vk == VK_TAB.0 {
                let next = if target == edit_word {
                    edit_reading
                } else {
                    edit_word
                };
                unsafe {
                    let _ = SetFocus(Some(next));
                }
                return true;
            }
            if vk == VK_ESCAPE.0 && inner.editing_index.get().is_some() {
                handle_click_action(self.hwnd, inner, HitAction::CancelEditCustomWord);
                return true;
            }
        } else if target == edit_search && vk == VK_ESCAPE.0 {
            set_edit_text(inner, edit_search, "");
            *inner.search_query.borrow_mut() = String::new();
            inner.list_scroll.set(0.0);
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
            return true;
        } else if target == edit_hex {
            if vk == VK_RETURN.0 {
                commit_hex_edit(self.hwnd, inner);
                return true;
            }
            if vk == VK_ESCAPE.0 {
                inner.editing_hex_slot.set(None);
                layout_child_edits(self.hwnd, inner);
                unsafe {
                    let _ = InvalidateRect(Some(self.hwnd), None, false);
                }
                return true;
            }
        }
        false
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        unsafe {
            let inner = &*self.inner_ptr;
            let brush = inner.edit_bg_brush.get();
            if !brush.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }
            let font = inner.edit_font.get();
            if !font.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(font.0));
            }
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            drop(Box::from_raw(self.inner_ptr));
        }
    }
}

unsafe fn create_edit(
    parent: HWND,
    hinst: HINSTANCE,
    id: usize,
    style: WINDOW_STYLE,
    font: HFONT,
) -> Result<HWND> {
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            w!(""),
            style,
            0,
            0,
            100,
            24,
            Some(parent),
            Some(HMENU(id as *mut _)),
            Some(hinst),
            None,
        )
    }
    .context("CreateWindowExW (EDIT) failed")?;
    unsafe {
        SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
    }
    Ok(hwnd)
}

unsafe fn create_gdi_font(dpi: u32) -> HFONT {
    let px = -((14.5 * (dpi as f32 / 96.0)).round() as i32);
    unsafe {
        CreateFontW(
            px,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            FONT_CHARSET(0),
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            FONT_QUALITY(5),
            0,
            w!("Microsoft JhengHei UI"),
        )
    }
}

fn resize_window_to_dip(hwnd: HWND, w_dip: f32, h_dip: f32, dpi: u32) {
    let scale = dpi as f32 / 96.0;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: (w_dip * scale).round() as i32,
        bottom: (h_dip * scale).round() as i32,
    };
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, WINDOW_EX_STYLE(0), dpi);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            rc.right - rc.left,
            rc.bottom - rc.top,
            SWP_NOZORDER | SWP_NOACTIVATE | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE,
        );
    }
}

fn center_on_cursor_monitor(hwnd: HWND) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let dpi = GetDpiForWindow(hwnd).max(96);
        resize_window_to_dip(hwnd, WIN_W, WIN_H, dpi);
        let mut wrc = RECT::default();
        if GetMonitorInfoW(mon, &mut mi).as_bool()
            && windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut wrc).is_ok()
        {
            let ww = wrc.right - wrc.left;
            let wh = wrc.bottom - wrc.top;
            let work = mi.rcWork;
            let x = work.left + ((work.right - work.left) - ww) / 2;
            let y = work.top + ((work.bottom - work.top) - wh) / 2;
            let _ = SetWindowPos(hwnd, None, x, y, ww, wh, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

fn sync_dwm_dark_titlebar(hwnd: HWND, inner: &SettingsInner) {
    let dark = inner
        .snapshot
        .borrow()
        .config
        .appearance
        .resolved_colors(is_system_dark_mode())
        .bg
        .is_dark();
    let val: i32 = i32::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

fn refresh_edit_brush(inner: &SettingsInner) {
    let palette = ThemePalette::from_appearance(&inner.snapshot.borrow().config.appearance);
    if inner.edit_bg_rgb.get() != palette.raw_pill_bg {
        let old = inner.edit_bg_brush.get();
        let new_brush = unsafe { CreateSolidBrush(COLORREF(palette.raw_pill_bg.to_colorref())) };
        inner.edit_bg_brush.set(new_brush);
        inner.edit_bg_rgb.set(palette.raw_pill_bg);
        if !old.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
        }
        for h in [
            inner.edit_word.get(),
            inner.edit_reading.get(),
            inner.edit_search.get(),
            inner.edit_hex.get(),
            inner.edit_profile_name.get(),
        ] {
            if !h.is_invalid() {
                unsafe {
                    let _ = InvalidateRect(Some(h), None, true);
                }
            }
        }
    }
}

fn layout_child_edits(hwnd: HWND, inner: &SettingsInner) {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
    let s = dpi / 96.0;
    let place = |edit: HWND, x: f32, y: f32, w: f32, h: f32, show: bool| unsafe {
        if show {
            let _ = MoveWindow(
                edit,
                (x * s).round() as i32,
                (y * s).round() as i32,
                (w * s).round() as i32,
                (h * s).round() as i32,
                true,
            );
            let _ = ShowWindow(edit, SW_SHOW);
        } else {
            let _ = ShowWindow(edit, SW_HIDE);
        }
    };

    let tab = inner.tab.get();
    let show_custom = tab == SettingsTab::CustomWords;
    let show_profile_edit = show_custom && inner.profile_edit_mode.get().is_some();
    place(inner.edit_profile_name.get(), 162.0, 89.0, 392.0, 22.0, show_profile_edit);
    place(inner.edit_word.get(), 46.0, 169.0, 180.0, 22.0, show_custom);
    place(inner.edit_reading.get(), 254.0, 169.0, 360.0, 22.0, show_custom);
    place(inner.edit_search.get(), 52.0, 290.0, 282.0, 22.0, show_custom);

    if tab == SettingsTab::Appearance
        && let Some(slot) = inner.editing_hex_slot.get()
    {
        let r = color_hex_pill_rect(slot);
        place(
            inner.edit_hex.get(),
            r.left + 6.0,
            r.top + 3.0,
            (r.right - r.left - 12.0).max(50.0),
            (r.bottom - r.top - 6.0).max(18.0),
            true,
        );
    } else {
        place(inner.edit_hex.get(), 0.0, 0.0, 10.0, 10.0, false);
    }
}

fn get_edit_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        std::ffi::OsString::from_wide(&buf[..len as usize])
            .to_string_lossy()
            .into_owned()
    }
}

fn set_edit_text(inner: &SettingsInner, hwnd: HWND, text: &str) {
    inner.suppress_edit_events.set(true);
    let wide: Vec<u16> = OsStr::new(text).encode_wide().chain(Some(0)).collect();
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
    inner.suppress_edit_events.set(false);
}

fn color_card_rect(slot: ColorSlot) -> D2D_RECT_F {
    let idx = ColorSlot::ALL
        .iter()
        .position(|(s, _)| *s == slot)
        .unwrap_or(0);
    let row = idx / 3;
    let col = idx % 3;
    let x0 = 40.0 + col as f32 * 244.0;
    let y0 = 378.0 + row as f32 * 56.0;
    D2D_RECT_F {
        left: x0,
        top: y0,
        right: x0 + 232.0,
        bottom: y0 + 46.0,
    }
}

fn color_swatch_rect(slot: ColorSlot) -> D2D_RECT_F {
    let card = color_card_rect(slot);
    D2D_RECT_F {
        left: card.left + 10.0,
        top: card.top + 9.0,
        right: card.left + 38.0,
        bottom: card.bottom - 9.0,
    }
}

fn color_hex_pill_rect(slot: ColorSlot) -> D2D_RECT_F {
    let card = color_card_rect(slot);
    D2D_RECT_F {
        left: card.right - 84.0,
        top: card.top + 10.0,
        right: card.right - 8.0,
        bottom: card.bottom - 10.0,
    }
}

fn font_slider_rect() -> D2D_RECT_F {
    D2D_RECT_F {
        left: 40.0,
        top: 568.0,
        right: 320.0,
        bottom: 594.0,
    }
}

fn opacity_slider_rect() -> D2D_RECT_F {
    D2D_RECT_F {
        left: 368.0,
        top: 568.0,
        right: 620.0,
        bottom: 594.0,
    }
}

fn emit_action(inner: &SettingsInner, action: SettingsAction) {
    if let Some(cb) = inner.on_action.borrow_mut().as_mut() {
        cb(action);
    }
}

fn update_config_and_emit(inner: &SettingsInner, f: impl FnOnce(&mut EngineConfig)) {
    let updated = {
        let mut snap = inner.snapshot.borrow_mut();
        f(&mut snap.config);
        snap.config.clone()
    };
    sync_dwm_dark_titlebar(inner.hwnd.get(), inner);
    refresh_edit_brush(inner);
    emit_action(inner, SettingsAction::UpdateConfig(updated));
    unsafe {
        let _ = InvalidateRect(Some(inner.hwnd.get()), None, false);
    }
}

fn filtered_custom_indices(inner: &SettingsInner) -> Vec<usize> {
    let snap = inner.snapshot.borrow();
    let q = inner.search_query.borrow().trim().to_lowercase();
    if q.is_empty() {
        return (0..snap.custom_words.len()).collect();
    }
    snap.custom_words
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            e.word.to_lowercase().contains(&q)
                || e.zhuyin_display().to_lowercase().contains(&q)
                || format!("p{}", e.priority) == q
                || e.priority.to_string() == q
        })
        .map(|(i, _)| i)
        .collect()
}

fn handle_click_action(hwnd: HWND, inner: &SettingsInner, action: HitAction) {
    // Commit any active hex edit when clicking elsewhere
    if !matches!(action, HitAction::BeginEditHex(_)) && inner.editing_hex_slot.get().is_some() {
        commit_hex_edit(hwnd, inner);
    }

    match action {
        HitAction::SwitchTab(t) => {
            if inner.tab.get() != t {
                inner.tab.set(t);
                inner.hover_index.set(None);
                inner.profile_edit_mode.set(None);
                layout_child_edits(hwnd, inner);
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
        }
        HitAction::ToggleSpaceMode => {
            update_config_and_emit(inner, |c| c.space_as_first_tone = !c.space_as_first_tone);
        }
        HitAction::ToggleAutoPair => {
            update_config_and_emit(inner, |c| c.auto_pair_brackets = !c.auto_pair_brackets);
        }
        HitAction::SetDefaultMode(mode) => {
            update_config_and_emit(inner, |c| c.default_mode = mode);
        }
        HitAction::SetPageSize(ps) => {
            update_config_and_emit(inner, |c| c.page_size = ps.clamp(5, 9));
        }
        HitAction::ToggleAdjacentTypo => {
            update_config_and_emit(inner, |c| {
                c.fuzzy.adjacent_key_typo = !c.fuzzy.adjacent_key_typo;
            });
        }
        HitAction::ToggleFuzzy(idx) => {
            update_config_and_emit(inner, |c| match idx {
                0 => c.fuzzy.an_ang = !c.fuzzy.an_ang,
                1 => c.fuzzy.en_eng = !c.fuzzy.en_eng,
                2 => c.fuzzy.zh_z = !c.fuzzy.zh_z,
                3 => c.fuzzy.ch_c = !c.fuzzy.ch_c,
                4 => c.fuzzy.sh_s = !c.fuzzy.sh_s,
                5 => c.fuzzy.n_l = !c.fuzzy.n_l,
                6 => c.fuzzy.f_h = !c.fuzzy.f_h,
                7 => c.fuzzy.r_l = !c.fuzzy.r_l,
                _ => {}
            });
        }
        HitAction::ToggleUserLearning => {
            update_config_and_emit(inner, |c| {
                c.enable_user_learning = !c.enable_user_learning;
            });
        }
        HitAction::SaveUserDict => {
            emit_action(inner, SettingsAction::SaveUserDict);
            *inner.general_status.borrow_mut() = "✓ 已儲存個人自學習詞庫".into();
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        HitAction::ClearUserDict => {
            let res = unsafe {
                MessageBoxW(
                    Some(hwnd),
                    w!("確定要清除所有個人動態詞頻與自造詞學習記錄嗎？（不會影響「自訂優先字詞」）"),
                    w!("清除自學習詞庫"),
                    MB_YESNO | MB_ICONWARNING,
                )
            };
            if res == IDYES {
                emit_action(inner, SettingsAction::ClearUserDict);
                *inner.general_status.borrow_mut() = "✓ 已清除所有自學習記錄".into();
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
        }
        HitAction::ToggleAutostart => {
            let next = !inner.snapshot.borrow().autostart_enabled;
            inner.snapshot.borrow_mut().autostart_enabled = next;
            emit_action(inner, SettingsAction::SetAutostart(next));
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        HitAction::SwitchCustomProfile(index) => {
            inner.profile_edit_mode.set(None);
            inner.editing_index.set(None);
            inner.reading_manual.set(false);
            inner.editor_priority.set(1);
            inner.list_scroll.set(0.0);
            set_edit_text(inner, inner.edit_word.get(), "");
            set_edit_text(inner, inner.edit_reading.get(), "");
            layout_child_edits(hwnd, inner);
            emit_action(inner, SettingsAction::SwitchCustomProfile { index });
        }
        HitAction::ScrollProfiles(delta) => {
            let count = inner.snapshot.borrow().custom_profiles.len();
            let cur = inner.profile_scroll_start.get() as isize;
            let next = (cur + delta).clamp(0, count.saturating_sub(1) as isize) as usize;
            inner.profile_scroll_start.set(next);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        HitAction::BeginCreateProfile => {
            inner.profile_edit_mode.set(Some(ProfileEditMode::Create));
            set_edit_text(inner, inner.edit_profile_name.get(), "");
            layout_child_edits(hwnd, inner);
            *inner.custom_status.borrow_mut() =
                "請輸入新設定檔名稱（例如「工作用」、「聊天用」），按 Enter 或點擊確認建立。".into();
            unsafe {
                let _ = SetFocus(Some(inner.edit_profile_name.get()));
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        HitAction::BeginRenameProfile => {
            let (idx, cur_name) = {
                let snap = inner.snapshot.borrow();
                let idx = snap.active_custom_profile;
                let name = snap.custom_profiles.get(idx).cloned().unwrap_or_default();
                (idx, name)
            };
            inner.profile_edit_mode.set(Some(ProfileEditMode::Rename(idx)));
            set_edit_text(inner, inner.edit_profile_name.get(), &cur_name);
            layout_child_edits(hwnd, inner);
            *inner.custom_status.borrow_mut() =
                format!("正在重新命名設定檔「{}」，修改後按 Enter 或點擊確認。", cur_name);
            unsafe {
                let _ = SetFocus(Some(inner.edit_profile_name.get()));
                SendMessageW(
                    inner.edit_profile_name.get(),
                    EM_SETSEL,
                    Some(WPARAM(0)),
                    Some(LPARAM(-1)),
                );
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        HitAction::SubmitProfileEdit => {
            submit_profile_name_edit(hwnd, inner);
        }
        HitAction::CancelProfileEdit => {
            cancel_profile_name_edit(hwnd, inner);
        }
        HitAction::DuplicateProfile => {
            let idx = inner.snapshot.borrow().active_custom_profile;
            emit_action(inner, SettingsAction::DuplicateCustomProfile { index: idx });
        }
        HitAction::DeleteProfile => {
            let (can_delete, idx, name, word_count) = {
                let snap = inner.snapshot.borrow();
                let idx = snap.active_custom_profile;
                let name = snap.custom_profiles.get(idx).cloned().unwrap_or_default();
                (snap.custom_profiles.len() > 1, idx, name, snap.custom_words.len())
            };
            if !can_delete {
                *inner.custom_status.borrow_mut() = "⚠ 至少須保留一個設定檔，無法刪除。".into();
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                return;
            }
            let prompt = format!(
                "確定要刪除優先字詞設定檔「{}」嗎？（內含 {} 筆優先字詞，刪除後無法復原）",
                name, word_count
            );
            let wide_prompt: Vec<u16> = prompt.encode_utf16().chain(Some(0)).collect();
            let res = unsafe {
                MessageBoxW(
                    Some(hwnd),
                    PCWSTR(wide_prompt.as_ptr()),
                    w!("刪除優先字詞設定檔"),
                    MB_YESNO | MB_ICONWARNING,
                )
            };
            if res == IDYES {
                inner.editing_index.set(None);
                inner.list_scroll.set(0.0);
                emit_action(inner, SettingsAction::DeleteCustomProfile { index: idx });
            }
        }
        HitAction::SelectEditorPriority(p) => {
            inner.editor_priority.set(p.clamp(1, 9));
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        HitAction::SubmitCustomWord => {
            submit_custom_word_form(hwnd, inner);
        }
        HitAction::CancelEditCustomWord => {
            inner.editing_index.set(None);
            inner.reading_manual.set(false);
            inner.editor_priority.set(1);
            set_edit_text(inner, inner.edit_word.get(), "");
            set_edit_text(inner, inner.edit_reading.get(), "");
            *inner.custom_status.borrow_mut() = "已取消編輯。".into();
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        HitAction::ImportCustomWords => {
            if let Some(path) = open_file_dialog(hwnd, false, None) {
                emit_action(inner, SettingsAction::ImportCustomWords { path });
            }
        }
        HitAction::ExportCustomWords => {
            let active_name = {
                let snap = inner.snapshot.borrow();
                snap.custom_profiles
                    .get(snap.active_custom_profile)
                    .cloned()
            };
            if let Some(path) = open_file_dialog(hwnd, true, active_name.as_deref()) {
                emit_action(inner, SettingsAction::ExportCustomWords { path });
            }
        }
        HitAction::StepWordPriority { index, delta } => {
            let cur_prio = inner
                .snapshot
                .borrow()
                .custom_words
                .get(index)
                .map(|e| e.priority);
            if let Some(cur) = cur_prio {
                let next = (cur as i8 + delta).clamp(1, 9) as u8;
                if next != cur {
                    emit_action(
                        inner,
                        SettingsAction::SetCustomWordPriority {
                            index,
                            priority: next,
                        },
                    );
                }
            }
        }
        HitAction::EditCustomWord { index } => {
            let entry_opt = inner.snapshot.borrow().custom_words.get(index).cloned();
            if let Some(entry) = entry_opt {
                inner.editing_index.set(Some(index));
                inner.editor_priority.set(entry.priority);
                inner.reading_manual.set(true);
                set_edit_text(inner, inner.edit_word.get(), &entry.word);
                set_edit_text(inner, inner.edit_reading.get(), &entry.zhuyin_display());
                *inner.custom_status.borrow_mut() = format!(
                    "正在編輯「{}」（優先度 {}），修改完成後請點擊「更新字詞」。",
                    entry.word, entry.priority
                );
                unsafe {
                    let _ = SetFocus(Some(inner.edit_word.get()));
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
        }
        HitAction::RemoveCustomWord { index } => {
            if inner.editing_index.get() == Some(index) {
                inner.editing_index.set(None);
            }
            emit_action(inner, SettingsAction::RemoveCustomWord { index });
        }
        HitAction::SetThemeMode(mode) => {
            update_config_and_emit(inner, |c| {
                if mode == ThemeMode::Custom && c.appearance.theme_mode != ThemeMode::Custom {
                    c.appearance.custom_colors =
                        c.appearance.resolved_colors(is_system_dark_mode());
                }
                c.appearance.theme_mode = mode;
            });
        }
        HitAction::PickColorDialog(slot) => {
            let initial = slot.get(&inner.snapshot.borrow().config.appearance);
            if let Some(picked) = open_color_picker(hwnd, inner, initial) {
                update_config_and_emit(inner, |c| {
                    slot.set(&mut c.appearance, picked);
                });
            }
        }
        HitAction::BeginEditHex(slot) => {
            let cur_hex = slot.get(&inner.snapshot.borrow().config.appearance).to_hex();
            inner.editing_hex_slot.set(Some(slot));
            set_edit_text(inner, inner.edit_hex.get(), &cur_hex);
            layout_child_edits(hwnd, inner);
            unsafe {
                let _ = SetFocus(Some(inner.edit_hex.get()));
                SendMessageW(
                    inner.edit_hex.get(),
                    EM_SETSEL,
                    Some(WPARAM(0)),
                    Some(LPARAM(-1)),
                );
            }
        }
        HitAction::SetFontScaleDrag => {
            inner.dragging_slider.set(Some(DragSlider::FontScale));
            unsafe {
                SetCapture(hwnd);
            }
        }
        HitAction::SetOpacityDrag => {
            inner.dragging_slider.set(Some(DragSlider::Opacity));
            unsafe {
                SetCapture(hwnd);
            }
        }
        HitAction::ResetAppearance => {
            update_config_and_emit(inner, |c| {
                c.appearance = AppearanceConfig::default();
            });
        }
    }
}

fn submit_profile_name_edit(hwnd: HWND, inner: &SettingsInner) {
    let Some(mode) = inner.profile_edit_mode.get() else {
        return;
    };
    let name = get_edit_text(inner.edit_profile_name.get()).trim().to_string();
    if name.is_empty() {
        *inner.custom_status.borrow_mut() = "⚠ 設定檔名稱不能為空。".into();
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        return;
    }
    inner.profile_edit_mode.set(None);
    layout_child_edits(hwnd, inner);
    match mode {
        ProfileEditMode::Create => {
            inner.editing_index.set(None);
            inner.list_scroll.set(0.0);
            emit_action(inner, SettingsAction::CreateCustomProfile { name });
        }
        ProfileEditMode::Rename(index) => {
            emit_action(inner, SettingsAction::RenameCustomProfile { index, name });
        }
    }
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn cancel_profile_name_edit(hwnd: HWND, inner: &SettingsInner) {
    inner.profile_edit_mode.set(None);
    layout_child_edits(hwnd, inner);
    *inner.custom_status.borrow_mut() = "已取消設定檔名稱編輯。".into();
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn submit_custom_word_form(hwnd: HWND, inner: &SettingsInner) {
    let word = get_edit_text(inner.edit_word.get()).trim().to_string();
    let mut reading_str = get_edit_text(inner.edit_reading.get()).trim().to_string();
    if word.is_empty() {
        *inner.custom_status.borrow_mut() = "⚠ 請先輸入要加入的字詞。".into();
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        return;
    }

    if reading_str.is_empty()
        && let Some(lookup) = inner.on_lookup_reading.borrow().as_ref()
        && let Some(auto) = lookup(&word)
    {
        reading_str = auto;
        set_edit_text(inner, inner.edit_reading.get(), &reading_str);
    }

    let Some(syllables) = parse_reading_input(&reading_str) else {
        *inner.custom_status.borrow_mut() =
            "⚠ 無法辨識注音讀音，請輸入注音符號（例如 ㄋㄧˇ ㄏㄠˇ）或大千鍵盤碼（例如 su3 cl3）。"
                .into();
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        return;
    };

    let priority = inner.editor_priority.get().clamp(1, 9);
    if let Some(idx) = inner.editing_index.get() {
        emit_action(
            inner,
            SettingsAction::UpdateCustomWord {
                index: idx,
                word: word.clone(),
                syllables,
                priority,
            },
        );
        inner.editing_index.set(None);
        *inner.custom_status.borrow_mut() = format!("✓ 已更新優先字詞「{}」（優先度 {}）", word, priority);
    } else {
        emit_action(
            inner,
            SettingsAction::UpsertCustomWord {
                word: word.clone(),
                syllables,
                priority,
            },
        );
        *inner.custom_status.borrow_mut() = format!("✓ 已新增優先字詞「{}」（優先度 {}）", word, priority);
    }

    inner.reading_manual.set(false);
    set_edit_text(inner, inner.edit_word.get(), "");
    set_edit_text(inner, inner.edit_reading.get(), "");
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn commit_hex_edit(hwnd: HWND, inner: &SettingsInner) {
    let Some(slot) = inner.editing_hex_slot.take() else {
        return;
    };
    let text = get_edit_text(inner.edit_hex.get());
    if let Some(color) = RgbColor::from_hex(&text) {
        update_config_and_emit(inner, |c| {
            slot.set(&mut c.appearance, color);
        });
    }
    layout_child_edits(hwnd, inner);
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn update_slider_from_x(inner: &SettingsInner, slider: DragSlider, x_dip: f32) {
    match slider {
        DragSlider::FontScale => {
            let r = font_slider_rect();
            let t = ((x_dip - r.left) / (r.right - r.left)).clamp(0.0, 1.0);
            let val = (85.0 + t * 50.0).round() as u16;
            if inner.snapshot.borrow().config.appearance.font_scale != val {
                update_config_and_emit(inner, |c| c.appearance.font_scale = val);
            }
        }
        DragSlider::Opacity => {
            let r = opacity_slider_rect();
            let t = ((x_dip - r.left) / (r.right - r.left)).clamp(0.0, 1.0);
            let val = (70.0 + t * 30.0).round() as u8;
            if inner.snapshot.borrow().config.appearance.opacity != val {
                update_config_and_emit(inner, |c| c.appearance.opacity = val);
            }
        }
    }
}

fn open_color_picker(hwnd: HWND, inner: &SettingsInner, initial: RgbColor) -> Option<RgbColor> {
    let mut cust = *inner.custom_dialog_colors.borrow();
    let mut cc = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: hwnd,
        rgbResult: COLORREF(initial.to_colorref()),
        lpCustColors: cust.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    let ok = unsafe { ChooseColorW(&mut cc).as_bool() };
    *inner.custom_dialog_colors.borrow_mut() = cust;
    if ok {
        Some(RgbColor::from_colorref(cc.rgbResult.0))
    } else {
        None
    }
}

fn open_file_dialog(hwnd: HWND, save: bool, profile_hint: Option<&str>) -> Option<PathBuf> {
    let mut file_buf = [0u16; 1024];
    if save {
        let default_filename = match profile_hint.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            Some(p) => {
                let safe: String = p
                    .chars()
                    .map(|c| {
                        if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                            '_'
                        } else {
                            c
                        }
                    })
                    .collect();
                format!("swiftbopo_custom_words_{}.json", safe)
            }
            None => "swiftbopo_custom_words.json".to_string(),
        };
        let default_name: Vec<u16> = OsStr::new(&default_filename).encode_wide().collect();
        let n = default_name.len().min(file_buf.len() - 1);
        file_buf[..n].copy_from_slice(&default_name[..n]);
    }
    let filter: Vec<u16> =
        "詞庫檔案 (*.json;*.tsv;*.txt)\0*.json;*.tsv;*.txt\0JSON 檔案 (*.json)\0*.json\0TSV 文字檔 (*.tsv)\0*.tsv\0\0"
            .encode_utf16()
            .collect();
    let def_ext: Vec<u16> = "json\0".encode_utf16().collect();

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrDefExt: PCWSTR(def_ext.as_ptr()),
        Flags: if save {
            OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR
        } else {
            OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR
        },
        ..Default::default()
    };
    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut ofn).as_bool()
        } else {
            GetOpenFileNameW(&mut ofn).as_bool()
        }
    };
    if !ok {
        return None;
    }
    let nul_pos = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    if nul_pos == 0 {
        return None;
    }
    Some(PathBuf::from(std::ffi::OsString::from_wide(&file_buf[..nul_pos])))
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SettingsInner;
    match msg {
        WM_CLOSE => {
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                if inner.editing_hex_slot.get().is_some() {
                    commit_hex_edit(hwnd, inner);
                }
            }
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                *inner.render_target.borrow_mut() = None;
                let dpi = (wparam.0 & 0xFFFF) as u32;
                let dpi = dpi.max(96);
                let old_font = inner.edit_font.get();
                let new_font = unsafe { create_gdi_font(dpi) };
                inner.edit_font.set(new_font);
                for h in [
                    inner.edit_word.get(),
                    inner.edit_reading.get(),
                    inner.edit_search.get(),
                    inner.edit_hex.get(),
                    inner.edit_profile_name.get(),
                ] {
                    unsafe {
                        SendMessageW(
                            h,
                            WM_SETFONT,
                            Some(WPARAM(new_font.0 as usize)),
                            Some(LPARAM(1)),
                        );
                    }
                }
                if !old_font.is_invalid() {
                    unsafe {
                        let _ = DeleteObject(HGDIOBJ(old_font.0));
                    }
                }
                resize_window_to_dip(hwnd, WIN_W, WIN_H, dpi);
                layout_child_edits(hwnd, inner);
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                refresh_edit_brush(inner);
                let palette = ThemePalette::from_appearance(&inner.snapshot.borrow().config.appearance);
                let hdc = HDC(wparam.0 as *mut _);
                unsafe {
                    SetTextColor(hdc, COLORREF(palette.raw_text_primary.to_colorref()));
                    SetBkColor(hdc, COLORREF(palette.raw_pill_bg.to_colorref()));
                }
                return LRESULT(inner.edit_bg_brush.get().0 as isize);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_COMMAND => {
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                if !inner.suppress_edit_events.get() {
                    let id = wparam.0 & 0xFFFF;
                    let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                    match (id, code) {
                        (ID_EDIT_WORD, EN_CHANGE) => {
                            let word = get_edit_text(inner.edit_word.get());
                            let trimmed = word.trim();
                            if trimmed.is_empty() {
                                inner.reading_manual.set(false);
                                set_edit_text(inner, inner.edit_reading.get(), "");
                                *inner.custom_status.borrow_mut() =
                                    "輸入字詞後會自動帶出注音，可手動修改讀音或輸入大千鍵盤碼。"
                                        .into();
                            } else if !inner.reading_manual.get()
                                || get_edit_text(inner.edit_reading.get()).trim().is_empty()
                            {
                                let found = inner
                                    .on_lookup_reading
                                    .borrow()
                                    .as_ref()
                                    .and_then(|f| f(trimmed));
                                if let Some(zhuyin) = found {
                                    set_edit_text(inner, inner.edit_reading.get(), &zhuyin);
                                    *inner.custom_status.borrow_mut() =
                                        format!("✓ 已自動帶出讀音：{}", zhuyin);
                                } else {
                                    *inner.custom_status.borrow_mut() =
                                        "詞庫未收錄此詞，請於右側手動輸入注音或大千碼。".into();
                                }
                            }
                            unsafe {
                                let _ = InvalidateRect(Some(hwnd), None, false);
                            }
                        }
                        (ID_EDIT_READING, EN_CHANGE) => {
                            let reading = get_edit_text(inner.edit_reading.get());
                            inner.reading_manual.set(!reading.trim().is_empty());
                        }
                        (ID_EDIT_SEARCH, EN_CHANGE) => {
                            *inner.search_query.borrow_mut() = get_edit_text(inner.edit_search.get());
                            inner.list_scroll.set(0.0);
                            unsafe {
                                let _ = InvalidateRect(Some(hwnd), None, false);
                            }
                        }
                        (ID_EDIT_HEX, EN_CHANGE) => {
                            if let Some(slot) = inner.editing_hex_slot.get() {
                                let txt = get_edit_text(inner.edit_hex.get());
                                if let Some(color) = RgbColor::from_hex(&txt) {
                                    update_config_and_emit(inner, |c| {
                                        slot.set(&mut c.appearance, color);
                                    });
                                }
                            }
                        }
                        (ID_EDIT_HEX, EN_KILLFOCUS) => {
                            commit_hex_edit(hwnd, inner);
                        }
                        _ => {}
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                if inner.tab.get() == SettingsTab::CustomWords {
                    let delta = ((wparam.0 >> 16) as u16) as i16 as f32;
                    let total_rows = filtered_custom_indices(inner).len();
                    let content_h = total_rows as f32 * 36.0;
                    let view_h = 252.0_f32;
                    let max_scroll = (content_h - view_h).max(0.0);
                    let next = (inner.list_scroll.get() - (delta / 120.0) * 54.0).clamp(0.0, max_scroll);
                    inner.list_scroll.set(next);
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                let (x_dip, y_dip) = lparam_to_dip(hwnd, lparam);
                if let Some(slider) = inner.dragging_slider.get() {
                    update_slider_from_x(inner, slider, x_dip);
                    return LRESULT(0);
                }
                let hit = inner.hit_regions.borrow().iter().position(|r| {
                    x_dip >= r.rect.left
                        && x_dip <= r.rect.right
                        && y_dip >= r.rect.top
                        && y_dip <= r.rect.bottom
                });
                if hit != inner.hover_index.get() {
                    inner.hover_index.set(hit);
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                let (x_dip, y_dip) = lparam_to_dip(hwnd, lparam);
                let action = inner.hit_regions.borrow().iter().find_map(|r| {
                    if x_dip >= r.rect.left
                        && x_dip <= r.rect.right
                        && y_dip >= r.rect.top
                        && y_dip <= r.rect.bottom
                    {
                        Some(r.action.clone())
                    } else {
                        None
                    }
                });
                if let Some(act) = action {
                    let slider_after = match &act {
                        HitAction::SetFontScaleDrag => Some(DragSlider::FontScale),
                        HitAction::SetOpacityDrag => Some(DragSlider::Opacity),
                        _ => None,
                    };
                    handle_click_action(hwnd, inner, act);
                    if let Some(sl) = slider_after {
                        update_slider_from_x(inner, sl, x_dip);
                    }
                } else if inner.editing_hex_slot.get().is_some() {
                    commit_hex_edit(hwnd, inner);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                if inner.dragging_slider.take().is_some() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
            }
            if !ptr.is_null() {
                let inner = unsafe { &*ptr };
                paint_settings_with_recovery(hwnd, inner);
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn lparam_to_dip(hwnd: HWND, lparam: LPARAM) -> (f32, f32) {
    let x_px = (lparam.0 & 0xFFFF) as i16 as f32;
    let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
    let scale = dpi / 96.0;
    (x_px / scale, y_px / scale)
}

fn ensure_settings_rt(hwnd: HWND, inner: &SettingsInner) -> Result<ID2D1HwndRenderTarget> {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let w_px = (rc.right - rc.left).max(1) as u32;
    let h_px = (rc.bottom - rc.top).max(1) as u32;
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;

    if let Some(rt) = inner.render_target.borrow().as_ref() {
        unsafe {
            rt.SetDpi(dpi, dpi);
            let _ = rt.Resize(&D2D_SIZE_U {
                width: w_px,
                height: h_px,
            });
        }
        return Ok(rt.clone());
    }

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

fn paint_settings_with_recovery(hwnd: HWND, inner: &SettingsInner) {
    if paint_settings(hwnd, inner).is_err() {
        *inner.render_target.borrow_mut() = None;
        let _ = paint_settings(hwnd, inner);
    }
}

fn paint_settings(hwnd: HWND, inner: &SettingsInner) -> Result<()> {
    let rt = ensure_settings_rt(hwnd, inner)?;
    let snap = inner.snapshot.borrow().clone();
    let palette = ThemePalette::from_appearance(&snap.config.appearance);
    let mut hits = Vec::new();
    let hover = inner.hover_index.get();

    unsafe {
        rt.BeginDraw();
    }
    let draw_res = draw_settings_contents(&rt, inner, &snap, &palette, hover, &mut hits);
    let end_res = unsafe { rt.EndDraw(None, None) };
    if draw_res.is_err() || end_res.is_err() {
        *inner.render_target.borrow_mut() = None;
        draw_res?;
        end_res?;
    }
    *inner.hit_regions.borrow_mut() = hits;
    Ok(())
}

struct Brushes {
    card_bg: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    border: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    divider: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    accent: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    accent_soft: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    text: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    sub: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    on_accent: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    pill: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    pill_hover: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    danger: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
}

impl Brushes {
    unsafe fn new(rt: &ID2D1HwndRenderTarget, palette: &ThemePalette) -> Result<Self> {
        let dark = palette.raw_bg.is_dark();
        let card_rgb = if dark {
            palette.raw_bg.blend(RgbColor::new(0xFF, 0xFF, 0xFF), 0.035)
        } else {
            palette.raw_bg.blend(RgbColor::new(0x00, 0x00, 0x00), 0.025)
        };
        let hover_rgb = palette
            .raw_pill_bg
            .blend(palette.raw_text_primary, if dark { 0.12 } else { 0.08 });
        let danger_rgb = if dark {
            RgbColor::new(0xF2, 0x6D, 0x6D)
        } else {
            RgbColor::new(0xC6, 0x28, 0x28)
        };
        unsafe {
            Ok(Self {
                card_bg: rt.CreateSolidColorBrush(&rgb_f(card_rgb, 1.0), None)?,
                border: rt.CreateSolidColorBrush(&palette.border, None)?,
                divider: rt.CreateSolidColorBrush(&palette.divider, None)?,
                accent: rt.CreateSolidColorBrush(&palette.accent, None)?,
                accent_soft: rt.CreateSolidColorBrush(&palette.accent_soft, None)?,
                text: rt.CreateSolidColorBrush(&palette.text_primary, None)?,
                sub: rt.CreateSolidColorBrush(&palette.text_secondary, None)?,
                on_accent: rt.CreateSolidColorBrush(&palette.text_on_accent, None)?,
                pill: rt.CreateSolidColorBrush(&palette.pill_bg, None)?,
                pill_hover: rt.CreateSolidColorBrush(&rgb_f(hover_rgb, 1.0), None)?,
                danger: rt.CreateSolidColorBrush(&rgb_f(danger_rgb, 1.0), None)?,
            })
        }
    }
}

fn draw_settings_contents(
    rt: &ID2D1HwndRenderTarget,
    inner: &SettingsInner,
    snap: &SettingsSnapshot,
    palette: &ThemePalette,
    hover: Option<usize>,
    hits: &mut Vec<HitRegion>,
) -> Result<()> {
    unsafe {
        rt.Clear(Some(&palette.bg));
        let b = Brushes::new(rt, palette)?;

        // Top header
        draw_text(
            rt,
            "SwiftBopo 輸入法設定",
            &inner.font_title,
            &D2D_RECT_F {
                left: 24.0,
                top: 10.0,
                right: 360.0,
                bottom: 38.0,
            },
            &b.text,
        );
        draw_text(
            rt,
            "變更會即時生效並自動儲存",
            &inner.font_small,
            &D2D_RECT_F {
                left: 24.0,
                top: 38.0,
                right: 360.0,
                bottom: 58.0,
            },
            &b.sub,
        );

        // Top tab bar pills
        let tabs = [
            (SettingsTab::General, "一般設定", 418.0_f32, 530.0_f32),
            (SettingsTab::CustomWords, "自訂優先字詞", 538.0_f32, 674.0_f32),
            (SettingsTab::Appearance, "外觀", 682.0_f32, 776.0_f32),
        ];
        let active_tab = inner.tab.get();
        for (tab, label, left, right) in tabs {
            let rect = D2D_RECT_F {
                left,
                top: 18.0,
                right,
                bottom: 52.0,
            };
            draw_pill_button(
                rt,
                &b,
                &inner.font_center,
                rect,
                label,
                active_tab == tab,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect,
                action: HitAction::SwitchTab(tab),
            });
        }

        rt.FillRectangle(
            &D2D_RECT_F {
                left: 24.0,
                top: 66.0,
                right: WIN_W - 24.0,
                bottom: 67.0,
            },
            &b.divider,
        );

        match active_tab {
            SettingsTab::General => draw_tab_general(rt, inner, snap, &b, hover, hits),
            SettingsTab::CustomWords => draw_tab_custom_words(rt, inner, snap, &b, hover, hits),
            SettingsTab::Appearance => draw_tab_appearance(rt, inner, snap, &b, hover, hits)?,
        }
    }
    Ok(())
}

unsafe fn draw_card(
    rt: &ID2D1HwndRenderTarget,
    b: &Brushes,
    title_fmt: &IDWriteTextFormat,
    rect: D2D_RECT_F,
    title: &str,
) {
    let rr = D2D1_ROUNDED_RECT {
        rect,
        radiusX: 10.0,
        radiusY: 10.0,
    };
    unsafe {
        rt.FillRoundedRectangle(&rr, &b.card_bg);
        rt.DrawRoundedRectangle(&rr, &b.border, 1.0, None);
        if !title.is_empty() {
            draw_text(
                rt,
                title,
                title_fmt,
                &D2D_RECT_F {
                    left: rect.left + 16.0,
                    top: rect.top + 8.0,
                    right: rect.right - 16.0,
                    bottom: rect.top + 32.0,
                },
                &b.accent,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_pill_button(
    rt: &ID2D1HwndRenderTarget,
    b: &Brushes,
    fmt: &IDWriteTextFormat,
    rect: D2D_RECT_F,
    label: &str,
    active: bool,
    hovered: bool,
    danger: bool,
) {
    let rr = D2D1_ROUNDED_RECT {
        rect,
        radiusX: 7.0,
        radiusY: 7.0,
    };
    unsafe {
        if active {
            rt.FillRoundedRectangle(&rr, &b.accent);
            draw_text(rt, label, fmt, &rect, &b.on_accent);
        } else {
            rt.FillRoundedRectangle(&rr, if hovered { &b.pill_hover } else { &b.pill });
            rt.DrawRoundedRectangle(&rr, &b.border, 0.8, None);
            draw_text(rt, label, fmt, &rect, if danger { &b.danger } else { &b.text });
        }
    }
}

unsafe fn draw_toggle_row(
    rt: &ID2D1HwndRenderTarget,
    b: &Brushes,
    fmt: &IDWriteTextFormat,
    x_left: f32,
    x_right: f32,
    y: f32,
    label: &str,
    checked: bool,
    action: HitAction,
    hits: &mut Vec<HitRegion>,
) {
    let row_rect = D2D_RECT_F {
        left: x_left,
        top: y,
        right: x_right,
        bottom: y + 30.0,
    };
    unsafe {
        draw_text(
            rt,
            label,
            fmt,
            &D2D_RECT_F {
                left: x_left,
                top: y,
                right: x_right - 56.0,
                bottom: y + 30.0,
            },
            &b.text,
        );
        let sw = D2D_RECT_F {
            left: x_right - 44.0,
            top: y + 4.0,
            right: x_right,
            bottom: y + 26.0,
        };
        let rr = D2D1_ROUNDED_RECT {
            rect: sw,
            radiusX: 11.0,
            radiusY: 11.0,
        };
        rt.FillRoundedRectangle(&rr, if checked { &b.accent } else { &b.pill });
        if !checked {
            rt.DrawRoundedRectangle(&rr, &b.border, 1.0, None);
        }
        let knob_x = if checked { sw.right - 19.0 } else { sw.left + 3.0 };
        let knob = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: knob_x,
                top: sw.top + 3.0,
                right: knob_x + 16.0,
                bottom: sw.bottom - 3.0,
            },
            radiusX: 8.0,
            radiusY: 8.0,
        };
        rt.FillRoundedRectangle(&knob, if checked { &b.on_accent } else { &b.sub });
    }
    hits.push(HitRegion {
        rect: row_rect,
        action,
    });
}

unsafe fn draw_tab_general(
    rt: &ID2D1HwndRenderTarget,
    inner: &SettingsInner,
    snap: &SettingsSnapshot,
    b: &Brushes,
    hover: Option<usize>,
    hits: &mut Vec<HitRegion>,
) {
    let cfg = &snap.config;
    unsafe {
        // Card 1: Input & Candidate behavior
        draw_card(
            rt,
            b,
            &inner.font_section,
            D2D_RECT_F {
                left: 24.0,
                top: 78.0,
                right: WIN_W - 24.0,
                bottom: 256.0,
            },
            "輸入與選字行為",
        );
        draw_toggle_row(
            rt,
            b,
            &inner.font_body,
            40.0,
            WIN_W - 40.0,
            112.0,
            "智慧空白鍵（空白鍵確認首選／一聲免按；關閉為傳統大千一聲）",
            !cfg.space_as_first_tone,
            HitAction::ToggleSpaceMode,
            hits,
        );
        draw_toggle_row(
            rt,
            b,
            &inner.font_body,
            40.0,
            WIN_W - 40.0,
            146.0,
            "括號自動成對（「」『』（）自動配對並將游標移入括號內）",
            cfg.auto_pair_brackets,
            HitAction::ToggleAutoPair,
            hits,
        );

        // Default startup mode
        draw_text(
            rt,
            "啟動時預設輸入模式",
            &inner.font_body,
            &D2D_RECT_F {
                left: 40.0,
                top: 180.0,
                right: 360.0,
                bottom: 210.0,
            },
            &b.text,
        );
        for (idx, (mode, label)) in [
            (InputMode::Zhuyin, "注音模式"),
            (InputMode::English, "英文模式"),
        ]
        .iter()
        .enumerate()
        {
            let rect = D2D_RECT_F {
                left: 568.0 + idx as f32 * 98.0,
                top: 182.0,
                right: 658.0 + idx as f32 * 98.0,
                bottom: 208.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                rect,
                label,
                cfg.default_mode == *mode,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect,
                action: HitAction::SetDefaultMode(*mode),
            });
        }

        // Page size (5..=9)
        draw_text(
            rt,
            "水平選字列每頁候選字數",
            &inner.font_body,
            &D2D_RECT_F {
                left: 40.0,
                top: 216.0,
                right: 360.0,
                bottom: 246.0,
            },
            &b.text,
        );
        for (idx, ps) in (5usize..=9).enumerate() {
            let rect = D2D_RECT_F {
                left: 568.0 + idx as f32 * 39.0,
                top: 218.0,
                right: 602.0 + idx as f32 * 39.0,
                bottom: 244.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                rect,
                &ps.to_string(),
                cfg.page_size == ps,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect,
                action: HitAction::SetPageSize(ps),
            });
        }

        // Card 2: Fuzzy & Typo tolerance
        draw_card(
            rt,
            b,
            &inner.font_section,
            D2D_RECT_F {
                left: 24.0,
                top: 268.0,
                right: WIN_W - 24.0,
                bottom: 438.0,
            },
            "模糊音與智慧容錯",
        );
        draw_toggle_row(
            rt,
            b,
            &inner.font_body,
            40.0,
            WIN_W - 40.0,
            302.0,
            "鄰近鍵智慧容錯（自動修正實體鍵盤誤觸相鄰按鍵）",
            cfg.fuzzy.adjacent_key_typo,
            HitAction::ToggleAdjacentTypo,
            hits,
        );
        draw_text(
            rt,
            "各組模糊音獨立開關（點擊切換）：",
            &inner.font_small,
            &D2D_RECT_F {
                left: 40.0,
                top: 336.0,
                right: 400.0,
                bottom: 356.0,
            },
            &b.sub,
        );

        let fuzzy_items = [
            ("ㄢ ↔ ㄤ", cfg.fuzzy.an_ang),
            ("ㄣ ↔ ㄥ", cfg.fuzzy.en_eng),
            ("ㄓ ↔ ㄗ", cfg.fuzzy.zh_z),
            ("ㄔ ↔ ㄘ", cfg.fuzzy.ch_c),
            ("ㄕ ↔ ㄙ", cfg.fuzzy.sh_s),
            ("ㄋ ↔ ㄌ", cfg.fuzzy.n_l),
            ("ㄈ ↔ ㄏ", cfg.fuzzy.f_h),
            ("ㄖ ↔ ㄌ", cfg.fuzzy.r_l),
        ];
        for (i, &(label, enabled)) in fuzzy_items.iter().enumerate() {
            let row = i / 4;
            let col = i % 4;
            let x = 40.0 + col as f32 * 182.0;
            let y = 362.0 + row as f32 * 34.0;
            let rect = D2D_RECT_F {
                left: x,
                top: y,
                right: x + 172.0,
                bottom: y + 28.0,
            };
            let display = if enabled {
                format!("✓  {}", label)
            } else {
                label.to_string()
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                rect,
                &display,
                enabled,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect,
                action: HitAction::ToggleFuzzy(i),
            });
        }

        // Card 3: User Learning & System
        draw_card(
            rt,
            b,
            &inner.font_section,
            D2D_RECT_F {
                left: 24.0,
                top: 450.0,
                right: WIN_W - 24.0,
                bottom: 618.0,
            },
            "個人自學習詞庫與系統",
        );
        draw_toggle_row(
            rt,
            b,
            &inner.font_body,
            40.0,
            WIN_W - 40.0,
            484.0,
            &format!(
                "啟用動態詞頻與新詞自學習（目前已學習 {} 筆詞條）",
                snap.learned_word_count
            ),
            cfg.enable_user_learning,
            HitAction::ToggleUserLearning,
            hits,
        );

        let save_rect = D2D_RECT_F {
            left: 40.0,
            top: 522.0,
            right: 176.0,
            bottom: 550.0,
        };
        draw_pill_button(
            rt,
            b,
            &inner.font_center_small,
            save_rect,
            "立即儲存自學習詞庫",
            false,
            hover == Some(hits.len()),
            false,
        );
        hits.push(HitRegion {
            rect: save_rect,
            action: HitAction::SaveUserDict,
        });

        let clear_rect = D2D_RECT_F {
            left: 186.0,
            top: 522.0,
            right: 322.0,
            bottom: 550.0,
        };
        draw_pill_button(
            rt,
            b,
            &inner.font_center_small,
            clear_rect,
            "清除自學習記錄",
            false,
            hover == Some(hits.len()),
            true,
        );
        hits.push(HitRegion {
            rect: clear_rect,
            action: HitAction::ClearUserDict,
        });

        let gstatus = inner.general_status.borrow();
        if !gstatus.is_empty() {
            draw_text(
                rt,
                &gstatus,
                &inner.font_small,
                &D2D_RECT_F {
                    left: 338.0,
                    top: 522.0,
                    right: WIN_W - 40.0,
                    bottom: 550.0,
                },
                &b.accent,
            );
        }

        draw_toggle_row(
            rt,
            b,
            &inner.font_body,
            40.0,
            WIN_W - 40.0,
            568.0,
            "登入 Windows 時自動啟動 SwiftBopo 背景服務",
            snap.autostart_enabled,
            HitAction::ToggleAutostart,
            hits,
        );
    }
}

unsafe fn draw_tab_custom_words(
    rt: &ID2D1HwndRenderTarget,
    inner: &SettingsInner,
    snap: &SettingsSnapshot,
    b: &Brushes,
    hover: Option<usize>,
    hits: &mut Vec<HitRegion>,
) {
    unsafe {
        // Card 0: Profile Switcher & Management Bar
        draw_card(
            rt,
            b,
            &inner.font_section,
            D2D_RECT_F {
                left: 24.0,
                top: 76.0,
                right: WIN_W - 24.0,
                bottom: 124.0,
            },
            "",
        );

        if let Some(edit_mode) = inner.profile_edit_mode.get() {
            let prompt_label = match edit_mode {
                ProfileEditMode::Create => "新設定檔名稱",
                ProfileEditMode::Rename(_) => "重新命名設定檔",
            };
            draw_text(
                rt,
                prompt_label,
                &inner.font_body,
                &D2D_RECT_F {
                    left: 38.0,
                    top: 86.0,
                    right: 152.0,
                    bottom: 114.0,
                },
                &b.text,
            );
            let name_frame = D2D_RECT_F {
                left: 156.0,
                top: 84.0,
                right: 560.0,
                bottom: 116.0,
            };
            let nrr = D2D1_ROUNDED_RECT {
                rect: name_frame,
                radiusX: 7.0,
                radiusY: 7.0,
            };
            rt.FillRoundedRectangle(&nrr, &b.pill);
            rt.DrawRoundedRectangle(&nrr, &b.accent, 1.4, None);

            let ok_rect = D2D_RECT_F {
                left: 570.0,
                top: 85.0,
                right: 660.0,
                bottom: 115.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                ok_rect,
                "確認",
                true,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect: ok_rect,
                action: HitAction::SubmitProfileEdit,
            });

            let cancel_rect = D2D_RECT_F {
                left: 668.0,
                top: 85.0,
                right: WIN_W - 36.0,
                bottom: 115.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                cancel_rect,
                "取消",
                false,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect: cancel_rect,
                action: HitAction::CancelProfileEdit,
            });
        } else {
            draw_text(
                rt,
                "設定檔",
                &inner.font_body,
                &D2D_RECT_F {
                    left: 38.0,
                    top: 86.0,
                    right: 90.0,
                    bottom: 114.0,
                },
                &b.sub,
            );

            let profiles = &snap.custom_profiles;
            let count = profiles.len();
            let mut start = inner.profile_scroll_start.get().min(count.saturating_sub(1));
            inner.profile_scroll_start.set(start);

            let strip_left = 92.0_f32;
            let strip_right = 548.0_f32;
            let mut x = strip_left;

            if start > 0 {
                let prev_rect = D2D_RECT_F {
                    left: x,
                    top: 86.0,
                    right: x + 22.0,
                    bottom: 114.0,
                };
                draw_pill_button(
                    rt,
                    b,
                    &inner.font_center_small,
                    prev_rect,
                    "‹",
                    false,
                    hover == Some(hits.len()),
                    false,
                );
                hits.push(HitRegion {
                    rect: prev_rect,
                    action: HitAction::ScrollProfiles(-1),
                });
                x += 26.0;
            }

            let mut overflow_right = false;
            let reserve_next = 26.0_f32;
            for (idx, name) in profiles.iter().enumerate().skip(start) {
                let est_w: f32 = name
                    .chars()
                    .map(|c| if c.is_ascii() { 7.5 } else { 13.0 })
                    .sum::<f32>()
                    + 22.0;
                let pill_w = est_w.clamp(52.0, 148.0);
                let has_more_after = idx + 1 < count;
                let max_x = if has_more_after {
                    strip_right - reserve_next
                } else {
                    strip_right
                };
                if x + pill_w > max_x && idx > start {
                    overflow_right = true;
                    break;
                }
                let rect = D2D_RECT_F {
                    left: x,
                    top: 86.0,
                    right: (x + pill_w).min(max_x),
                    bottom: 114.0,
                };
                draw_pill_button(
                    rt,
                    b,
                    &inner.font_center_small,
                    rect,
                    name,
                    snap.active_custom_profile == idx,
                    hover == Some(hits.len()),
                    false,
                );
                hits.push(HitRegion {
                    rect,
                    action: HitAction::SwitchCustomProfile(idx),
                });
                x = rect.right + 6.0;
            }

            if overflow_right {
                let next_rect = D2D_RECT_F {
                    left: strip_right - 22.0,
                    top: 86.0,
                    right: strip_right,
                    bottom: 114.0,
                };
                draw_pill_button(
                    rt,
                    b,
                    &inner.font_center_small,
                    next_rect,
                    "›",
                    false,
                    hover == Some(hits.len()),
                    false,
                );
                hits.push(HitRegion {
                    rect: next_rect,
                    action: HitAction::ScrollProfiles(1),
                });
            }

            // Management buttons on the right
            let add_rect = D2D_RECT_F {
                left: 556.0,
                top: 86.0,
                right: 608.0,
                bottom: 114.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                add_rect,
                "+ 新增",
                false,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect: add_rect,
                action: HitAction::BeginCreateProfile,
            });

            let rename_rect = D2D_RECT_F {
                left: 614.0,
                top: 86.0,
                right: 660.0,
                bottom: 114.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                rename_rect,
                "改名",
                false,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect: rename_rect,
                action: HitAction::BeginRenameProfile,
            });

            let dup_rect = D2D_RECT_F {
                left: 666.0,
                top: 86.0,
                right: 712.0,
                bottom: 114.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                dup_rect,
                "複製",
                false,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect: dup_rect,
                action: HitAction::DuplicateProfile,
            });

            let del_rect = D2D_RECT_F {
                left: 718.0,
                top: 86.0,
                right: WIN_W - 36.0,
                bottom: 114.0,
            };
            let can_delete = count > 1;
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                del_rect,
                "刪除",
                false,
                can_delete && hover == Some(hits.len()),
                can_delete,
            );
            if can_delete {
                hits.push(HitRegion {
                    rect: del_rect,
                    action: HitAction::DeleteProfile,
                });
            }
            let _ = &mut start;
        }

        // Card 1: Add / Edit Priority Word
        draw_card(
            rt,
            b,
            &inner.font_section,
            D2D_RECT_F {
                left: 24.0,
                top: 132.0,
                right: WIN_W - 24.0,
                bottom: 274.0,
            },
            "",
        );

        draw_text(
            rt,
            "字詞（支援中文字詞／專有名詞）",
            &inner.font_small,
            &D2D_RECT_F {
                left: 40.0,
                top: 140.0,
                right: 236.0,
                bottom: 160.0,
            },
            &b.sub,
        );
        draw_text(
            rt,
            "注音讀音（自動帶出，可手動修改或打大千碼）",
            &inner.font_small,
            &D2D_RECT_F {
                left: 248.0,
                top: 140.0,
                right: 622.0,
                bottom: 160.0,
            },
            &b.sub,
        );

        // Rounded input frames behind native EDIT controls
        for frame in [
            D2D_RECT_F {
                left: 40.0,
                top: 163.0,
                right: 234.0,
                bottom: 197.0,
            },
            D2D_RECT_F {
                left: 248.0,
                top: 163.0,
                right: 622.0,
                bottom: 197.0,
            },
        ] {
            let rr = D2D1_ROUNDED_RECT {
                rect: frame,
                radiusX: 7.0,
                radiusY: 7.0,
            };
            rt.FillRoundedRectangle(&rr, &b.pill);
            rt.DrawRoundedRectangle(&rr, &b.border, 1.0, None);
        }

        let is_editing = inner.editing_index.get().is_some();
        let submit_rect = D2D_RECT_F {
            left: 634.0,
            top: 163.0,
            right: WIN_W - 40.0,
            bottom: 197.0,
        };
        draw_pill_button(
            rt,
            b,
            &inner.font_center,
            submit_rect,
            if is_editing { "更新字詞" } else { "+ 新增字詞" },
            true,
            hover == Some(hits.len()),
            false,
        );
        hits.push(HitRegion {
            rect: submit_rect,
            action: HitAction::SubmitCustomWord,
        });

        // Priority selector 1..=9
        draw_text(
            rt,
            "優先順位（選字欄 1～9）",
            &inner.font_body,
            &D2D_RECT_F {
                left: 40.0,
                top: 206.0,
                right: 204.0,
                bottom: 236.0,
            },
            &b.text,
        );
        let cur_prio = inner.editor_priority.get();
        for p in 1u8..=9 {
            let x = 206.0 + (p - 1) as f32 * 36.0;
            let rect = D2D_RECT_F {
                left: x,
                top: 207.0,
                right: x + 31.0,
                bottom: 235.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                rect,
                &p.to_string(),
                cur_prio == p,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect,
                action: HitAction::SelectEditorPriority(p),
            });
        }

        if is_editing {
            let cancel_rect = D2D_RECT_F {
                left: 634.0,
                top: 207.0,
                right: WIN_W - 40.0,
                bottom: 235.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                cancel_rect,
                "取消編輯",
                false,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect: cancel_rect,
                action: HitAction::CancelEditCustomWord,
            });
        }

        let status = inner.custom_status.borrow();
        draw_text(
            rt,
            &status,
            &inner.font_small,
            &D2D_RECT_F {
                left: 40.0,
                top: 244.0,
                right: WIN_W - 40.0,
                bottom: 266.0,
            },
            &b.sub,
        );

        // Search & Import/Export toolbar
        let search_frame = D2D_RECT_F {
            left: 24.0,
            top: 284.0,
            right: 342.0,
            bottom: 318.0,
        };
        let srr = D2D1_ROUNDED_RECT {
            rect: search_frame,
            radiusX: 7.0,
            radiusY: 7.0,
        };
        rt.FillRoundedRectangle(&srr, &b.pill);
        rt.DrawRoundedRectangle(&srr, &b.border, 1.0, None);
        draw_text(
            rt,
            "搜",
            &inner.font_center_small,
            &D2D_RECT_F {
                left: 28.0,
                top: 286.0,
                right: 50.0,
                bottom: 316.0,
            },
            &b.sub,
        );

        let filtered = filtered_custom_indices(inner);
        let count_label = if inner.search_query.borrow().trim().is_empty() {
            format!("共 {} 筆優先字詞", snap.custom_words.len())
        } else {
            format!("符合 {} / 共 {} 筆", filtered.len(), snap.custom_words.len())
        };
        draw_text(
            rt,
            &count_label,
            &inner.font_small,
            &D2D_RECT_F {
                left: 354.0,
                top: 286.0,
                right: 536.0,
                bottom: 316.0,
            },
            &b.sub,
        );

        let import_rect = D2D_RECT_F {
            left: 540.0,
            top: 286.0,
            right: 654.0,
            bottom: 316.0,
        };
        draw_pill_button(
            rt,
            b,
            &inner.font_center_small,
            import_rect,
            "匯入 (JSON/TSV)",
            false,
            hover == Some(hits.len()),
            false,
        );
        hits.push(HitRegion {
            rect: import_rect,
            action: HitAction::ImportCustomWords,
        });

        let export_rect = D2D_RECT_F {
            left: 662.0,
            top: 286.0,
            right: WIN_W - 24.0,
            bottom: 316.0,
        };
        draw_pill_button(
            rt,
            b,
            &inner.font_center_small,
            export_rect,
            "匯出 (JSON/TSV)",
            false,
            hover == Some(hits.len()),
            false,
        );
        hits.push(HitRegion {
            rect: export_rect,
            action: HitAction::ExportCustomWords,
        });

        // List Card
        let list_card = D2D_RECT_F {
            left: 24.0,
            top: 326.0,
            right: WIN_W - 24.0,
            bottom: 620.0,
        };
        draw_card(rt, b, &inner.font_section, list_card, "");

        // Table Header
        draw_text(
            rt,
            "優先順位",
            &inner.font_small,
            &D2D_RECT_F {
                left: 40.0,
                top: 332.0,
                right: 150.0,
                bottom: 356.0,
            },
            &b.sub,
        );
        draw_text(
            rt,
            "字詞",
            &inner.font_small,
            &D2D_RECT_F {
                left: 164.0,
                top: 332.0,
                right: 340.0,
                bottom: 356.0,
            },
            &b.sub,
        );
        draw_text(
            rt,
            "注音讀音",
            &inner.font_small,
            &D2D_RECT_F {
                left: 348.0,
                top: 332.0,
                right: 604.0,
                bottom: 356.0,
            },
            &b.sub,
        );
        draw_text(
            rt,
            "操作",
            &inner.font_small,
            &D2D_RECT_F {
                left: 620.0,
                top: 332.0,
                right: 760.0,
                bottom: 356.0,
            },
            &b.sub,
        );
        rt.FillRectangle(
            &D2D_RECT_F {
                left: 32.0,
                top: 359.0,
                right: WIN_W - 32.0,
                bottom: 360.0,
            },
            &b.divider,
        );

        let view_top = 362.0_f32;
        let view_bottom = 614.0_f32;
        let view_h = view_bottom - view_top;
        let row_h = 36.0_f32;

        if filtered.is_empty() {
            draw_text(
                rt,
                if snap.custom_words.is_empty() {
                    "此設定檔尚未新增自訂優先字詞。請在上方輸入字詞並選擇優先度 1～9 加入清單。"
                } else {
                    "找不到符合搜尋條件的自訂優先字詞。"
                },
                &inner.font_center_small,
                &D2D_RECT_F {
                    left: 40.0,
                    top: 462.0,
                    right: WIN_W - 40.0,
                    bottom: 502.0,
                },
                &b.sub,
            );
            return;
        }

        let content_h = filtered.len() as f32 * row_h;
        let max_scroll = (content_h - view_h).max(0.0);
        let scroll = inner.list_scroll.get().clamp(0.0, max_scroll);
        inner.list_scroll.set(scroll);

        rt.PushAxisAlignedClip(
            &D2D_RECT_F {
                left: list_card.left + 2.0,
                top: view_top,
                right: list_card.right - 2.0,
                bottom: view_bottom,
            },
            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );

        for (visual_idx, &entry_idx) in filtered.iter().enumerate() {
            let y = view_top + visual_idx as f32 * row_h - scroll;
            if y + row_h < view_top || y > view_bottom {
                continue;
            }
            let Some(entry) = snap.custom_words.get(entry_idx) else {
                continue;
            };

            if inner.editing_index.get() == Some(entry_idx) {
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 32.0,
                            top: y + 2.0,
                            right: WIN_W - 40.0,
                            bottom: y + row_h - 2.0,
                        },
                        radiusX: 6.0,
                        radiusY: 6.0,
                    },
                    &b.accent_soft,
                );
            }

            // Priority pill + up/down steppers (▲ = higher priority toward 1, ▼ = lower priority toward 9)
            let p_badge = D2D_RECT_F {
                left: 40.0,
                top: y + 6.0,
                right: 78.0,
                bottom: y + 30.0,
            };
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: p_badge,
                    radiusX: 6.0,
                    radiusY: 6.0,
                },
                &b.accent_soft,
            );
            draw_text(
                rt,
                &format!("P{}", entry.priority),
                &inner.font_center_small,
                &p_badge,
                &b.accent,
            );

            let up_rect = D2D_RECT_F {
                left: 84.0,
                top: y + 6.0,
                right: 108.0,
                bottom: y + 30.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                up_rect,
                "▲",
                false,
                hover == Some(hits.len()),
                false,
            );
            if y + 6.0 >= view_top && y + 30.0 <= view_bottom {
                hits.push(HitRegion {
                    rect: up_rect,
                    action: HitAction::StepWordPriority {
                        index: entry_idx,
                        delta: -1,
                    },
                });
            }

            let dn_rect = D2D_RECT_F {
                left: 112.0,
                top: y + 6.0,
                right: 136.0,
                bottom: y + 30.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                dn_rect,
                "▼",
                false,
                hover == Some(hits.len()),
                false,
            );
            if y + 6.0 >= view_top && y + 30.0 <= view_bottom {
                hits.push(HitRegion {
                    rect: dn_rect,
                    action: HitAction::StepWordPriority {
                        index: entry_idx,
                        delta: 1,
                    },
                });
            }

            // Word & Reading
            draw_text(
                rt,
                &entry.word,
                &inner.font_body,
                &D2D_RECT_F {
                    left: 164.0,
                    top: y + 2.0,
                    right: 340.0,
                    bottom: y + row_h - 2.0,
                },
                &b.text,
            );
            draw_text(
                rt,
                &entry.zhuyin_display(),
                &inner.font_body,
                &D2D_RECT_F {
                    left: 348.0,
                    top: y + 2.0,
                    right: 608.0,
                    bottom: y + row_h - 2.0,
                },
                &b.sub,
            );

            // Edit / Delete buttons
            let edit_btn = D2D_RECT_F {
                left: 618.0,
                top: y + 6.0,
                right: 680.0,
                bottom: y + 30.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                edit_btn,
                "編輯",
                false,
                hover == Some(hits.len()),
                false,
            );
            if y + 6.0 >= view_top && y + 30.0 <= view_bottom {
                hits.push(HitRegion {
                    rect: edit_btn,
                    action: HitAction::EditCustomWord { index: entry_idx },
                });
            }

            let del_btn = D2D_RECT_F {
                left: 688.0,
                top: y + 6.0,
                right: 750.0,
                bottom: y + 30.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                del_btn,
                "刪除",
                false,
                hover == Some(hits.len()),
                true,
            );
            if y + 6.0 >= view_top && y + 30.0 <= view_bottom {
                hits.push(HitRegion {
                    rect: del_btn,
                    action: HitAction::RemoveCustomWord { index: entry_idx },
                });
            }

            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 36.0,
                    top: y + row_h - 1.0,
                    right: WIN_W - 44.0,
                    bottom: y + row_h,
                },
                &b.divider,
            );
        }

        rt.PopAxisAlignedClip();

        // Scrollbar thumb if overflowing
        if max_scroll > 0.0 {
            let track_h = view_h - 8.0;
            let thumb_h = (track_h * (view_h / content_h)).max(28.0);
            let thumb_y = view_top + 4.0 + (scroll / max_scroll) * (track_h - thumb_h);
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: WIN_W - 35.0,
                        top: thumb_y,
                        right: WIN_W - 29.0,
                        bottom: thumb_y + thumb_h,
                    },
                    radiusX: 3.0,
                    radiusY: 3.0,
                },
                &b.border,
            );
        }
    }
}

unsafe fn draw_tab_appearance(
    rt: &ID2D1HwndRenderTarget,
    inner: &SettingsInner,
    snap: &SettingsSnapshot,
    b: &Brushes,
    hover: Option<usize>,
    hits: &mut Vec<HitRegion>,
) -> Result<()> {
    let app = &snap.config.appearance;
    unsafe {
        // Card 1: Live Preview
        draw_card(
            rt,
            b,
            &inner.font_section,
            D2D_RECT_F {
                left: 24.0,
                top: 78.0,
                right: WIN_W - 24.0,
                bottom: 212.0,
            },
            "選字視窗即時預覽",
        );
        let preview_box = D2D_RECT_F {
            left: 38.0,
            top: 108.0,
            right: WIN_W - 38.0,
            bottom: 202.0,
        };
        draw_candidate_preview(rt, &inner.dwrite_factory, app, preview_box)?;
        rt.DrawRectangle(&preview_box, &b.border, 1.0, None);

        // Card 2: Theme Mode & Presets
        draw_card(
            rt,
            b,
            &inner.font_section,
            D2D_RECT_F {
                left: 24.0,
                top: 222.0,
                right: WIN_W - 24.0,
                bottom: 332.0,
            },
            "主題模式與精選配色範本",
        );

        let modes = [
            (ThemeMode::System, "跟隨系統"),
            (ThemeMode::Dark, "深色主題"),
            (ThemeMode::Light, "淺色主題"),
            (ThemeMode::Custom, "自訂配色"),
        ];
        for (i, &(mode, label)) in modes.iter().enumerate() {
            let x = 40.0 + i as f32 * 116.0;
            let rect = D2D_RECT_F {
                left: x,
                top: 254.0,
                right: x + 108.0,
                bottom: 282.0,
            };
            draw_pill_button(
                rt,
                b,
                &inner.font_center_small,
                rect,
                label,
                app.theme_mode == mode,
                hover == Some(hits.len()),
                false,
            );
            hits.push(HitRegion {
                rect,
                action: HitAction::SetThemeMode(mode),
            });
        }

        // 6 preset theme buttons with mini color dot
        for (i, &preset) in PresetTheme::ALL.iter().enumerate() {
            let x = 40.0 + i as f32 * 121.0;
            let rect = D2D_RECT_F {
                left: x,
                top: 292.0,
                right: x + 114.0,
                bottom: 322.0,
            };
            let active = app.theme_mode == ThemeMode::Preset(preset);
            let rr = D2D1_ROUNDED_RECT {
                rect,
                radiusX: 7.0,
                radiusY: 7.0,
            };
            if active {
                rt.FillRoundedRectangle(&rr, &b.accent);
            } else {
                rt.FillRoundedRectangle(
                    &rr,
                    if hover == Some(hits.len()) {
                        &b.pill_hover
                    } else {
                        &b.pill
                    },
                );
                rt.DrawRoundedRectangle(&rr, &b.border, 0.8, None);
            }
            let p_colors = preset.colors();
            let dot_bg = rt.CreateSolidColorBrush(&rgb_f(p_colors.bg, 1.0), None)?;
            let dot_ac = rt.CreateSolidColorBrush(&rgb_f(p_colors.accent, 1.0), None)?;
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: rect.left + 8.0,
                        top: rect.top + 8.0,
                        right: rect.left + 20.0,
                        bottom: rect.bottom - 8.0,
                    },
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                &dot_bg,
            );
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: rect.left + 16.0,
                        top: rect.top + 10.0,
                        right: rect.left + 26.0,
                        bottom: rect.bottom - 10.0,
                    },
                    radiusX: 3.0,
                    radiusY: 3.0,
                },
                &dot_ac,
            );
            draw_text(
                rt,
                preset.display_name(),
                &inner.font_small,
                &D2D_RECT_F {
                    left: rect.left + 32.0,
                    top: rect.top,
                    right: rect.right - 4.0,
                    bottom: rect.bottom,
                },
                if active { &b.on_accent } else { &b.text },
            );
            hits.push(HitRegion {
                rect,
                action: HitAction::SetThemeMode(ThemeMode::Preset(preset)),
            });
        }

        // Card 3: Core 6 Color Pickers
        draw_card(
            rt,
            b,
            &inner.font_section,
            D2D_RECT_F {
                left: 24.0,
                top: 342.0,
                right: WIN_W - 24.0,
                bottom: 496.0,
            },
            "核心 6 色自訂（點擊色塊開啟調色盤，點擊色碼輸入 #RRGGBB）",
        );

        for &(slot, label) in ColorSlot::ALL {
            let card = color_card_rect(slot);
            let swatch = color_swatch_rect(slot);
            let hex_pill = color_hex_pill_rect(slot);
            let rgb = slot.get(app);

            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: card,
                    radiusX: 8.0,
                    radiusY: 8.0,
                },
                &b.pill,
            );
            rt.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: card,
                    radiusX: 8.0,
                    radiusY: 8.0,
                },
                &b.border,
                0.8,
                None,
            );

            let sw_brush = rt.CreateSolidColorBrush(&rgb_f(rgb, 1.0), None)?;
            let sw_rr = D2D1_ROUNDED_RECT {
                rect: swatch,
                radiusX: 6.0,
                radiusY: 6.0,
            };
            rt.FillRoundedRectangle(&sw_rr, &sw_brush);
            rt.DrawRoundedRectangle(&sw_rr, &b.border, 1.2, None);
            hits.push(HitRegion {
                rect: swatch,
                action: HitAction::PickColorDialog(slot),
            });

            draw_text(
                rt,
                label,
                &inner.font_small,
                &D2D_RECT_F {
                    left: swatch.right + 8.0,
                    top: card.top,
                    right: hex_pill.left - 4.0,
                    bottom: card.bottom,
                },
                &b.text,
            );

            let hex_rr = D2D1_ROUNDED_RECT {
                rect: hex_pill,
                radiusX: 6.0,
                radiusY: 6.0,
            };
            rt.FillRoundedRectangle(&hex_rr, &b.card_bg);
            rt.DrawRoundedRectangle(
                &hex_rr,
                if inner.editing_hex_slot.get() == Some(slot) {
                    &b.accent
                } else {
                    &b.border
                },
                1.0,
                None,
            );
            if inner.editing_hex_slot.get() != Some(slot) {
                draw_text(
                    rt,
                    &rgb.to_hex(),
                    &inner.font_center_small,
                    &hex_pill,
                    &b.sub,
                );
            }
            hits.push(HitRegion {
                rect: hex_pill,
                action: HitAction::BeginEditHex(slot),
            });
        }

        // Card 4: Font Scale, Opacity, Reset
        draw_card(
            rt,
            b,
            &inner.font_section,
            D2D_RECT_F {
                left: 24.0,
                top: 508.0,
                right: WIN_W - 24.0,
                bottom: 620.0,
            },
            "字體大小與視窗不透明度",
        );

        let font_pct = app.font_scale.clamp(85, 135);
        draw_text(
            rt,
            &format!("候選字體大小：{}%", font_pct),
            &inner.font_body,
            &D2D_RECT_F {
                left: 40.0,
                top: 540.0,
                right: 320.0,
                bottom: 564.0,
            },
            &b.text,
        );
        let f_rect = font_slider_rect();
        draw_slider(
            rt,
            b,
            f_rect,
            (font_pct as f32 - 85.0) / 50.0,
        );
        hits.push(HitRegion {
            rect: f_rect,
            action: HitAction::SetFontScaleDrag,
        });

        let op_pct = app.opacity.clamp(70, 100);
        draw_text(
            rt,
            &format!("選字窗不透明度：{}%", op_pct),
            &inner.font_body,
            &D2D_RECT_F {
                left: 368.0,
                top: 540.0,
                right: 620.0,
                bottom: 564.0,
            },
            &b.text,
        );
        let o_rect = opacity_slider_rect();
        draw_slider(rt, b, o_rect, (op_pct as f32 - 70.0) / 30.0);
        hits.push(HitRegion {
            rect: o_rect,
            action: HitAction::SetOpacityDrag,
        });

        let reset_rect = D2D_RECT_F {
            left: 644.0,
            top: 554.0,
            right: WIN_W - 40.0,
            bottom: 590.0,
        };
        draw_pill_button(
            rt,
            b,
            &inner.font_center_small,
            reset_rect,
            "還原預設外觀",
            false,
            hover == Some(hits.len()),
            false,
        );
        hits.push(HitRegion {
            rect: reset_rect,
            action: HitAction::ResetAppearance,
        });
    }
    Ok(())
}

unsafe fn draw_slider(rt: &ID2D1HwndRenderTarget, b: &Brushes, rect: D2D_RECT_F, t: f32) {
    let t = t.clamp(0.0, 1.0);
    let cy = (rect.top + rect.bottom) * 0.5;
    let track = D2D_RECT_F {
        left: rect.left,
        top: cy - 3.0,
        right: rect.right,
        bottom: cy + 3.0,
    };
    let knob_x = rect.left + (rect.right - rect.left) * t;
    let fill = D2D_RECT_F {
        left: rect.left,
        top: cy - 3.0,
        right: knob_x,
        bottom: cy + 3.0,
    };
    unsafe {
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: track,
                radiusX: 3.0,
                radiusY: 3.0,
            },
            &b.pill,
        );
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: fill,
                radiusX: 3.0,
                radiusY: 3.0,
            },
            &b.accent,
        );
        let knob = D2D_RECT_F {
            left: knob_x - 8.0,
            top: cy - 8.0,
            right: knob_x + 8.0,
            bottom: cy + 8.0,
        };
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: knob,
                radiusX: 8.0,
                radiusY: 8.0,
            },
            &b.accent,
        );
        rt.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: knob,
                radiusX: 8.0,
                radiusY: 8.0,
            },
            &b.on_accent,
            1.5,
            None,
        );
    }
}
