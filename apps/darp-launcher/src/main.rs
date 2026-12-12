#![windows_subsystem = "windows"]

mod combo;
mod fonts;
mod hardware;
mod hash;
#[allow(
    dead_code,
    reason = "lays out the hidden GDI controls until Task 11 deletes it"
)]
mod layout;
mod logic;
#[allow(dead_code, reason = "read by the settings file and pages of later tasks")]
mod settings_table;
#[allow(dead_code, reason = "read and written by the settings pages of later tasks")]
mod settings_file;
#[allow(dead_code, reason = "read by the settings pages and the main page of later tasks")]
mod env_rules;
#[allow(dead_code, reason = "called before saving settings, clearing the cache and backing up")]
mod procs;
#[allow(dead_code, reason = "called by the Clear cache button of a later task")]
mod cache_clear;
#[allow(dead_code, reason = "run_and_back_up and the Last session card of later tasks use it")]
mod session;
mod ui;

use std::cell::RefCell;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    IDXGIAdapter1, IDXGIFactory6,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CreateFontW, CreatePen, CreateSolidBrush, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
    DeleteObject, DrawTextW, EndPaint, FW_BOLD, FW_SEMIBOLD, FillRect, HBRUSH, HDC, HFONT,
    HGDIOBJ, InvalidateRect, PAINTSTRUCT, PS_SOLID, RoundRect, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    TRANSPARENT, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
    GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, WM_MOUSELEAVE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_OWNERDRAW, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBS_DROPDOWNLIST, CW_USEDEFAULT,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DispatchMessageW, GetClientRect, GetDlgCtrlID,
    GetDlgItem, GetForegroundWindow, GetMessageW, GetWindowTextW, HICON, ICON_BIG, ICON_SMALL,
    IDC_ARROW, IMAGE_ICON, IsIconic, KillTimer, LR_DEFAULTCOLOR, LoadCursorW, LoadImageW,
    MINMAXINFO, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, SIZE_MINIMIZED, SM_CXICON,
    SM_CXSMICON, SM_CYICON, SM_CYSMICON, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
    SYSTEM_METRICS_INDEX, SendMessageW, SetTimer, SetWindowPos, SetWindowTextW, ShowWindow,
    TranslateMessage, WINDOW_STYLE, WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_COMMAND, WM_CREATE,
    WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_DRAWITEM,
    WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_PAINT, WM_SETFONT, WM_SETICON, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_BORDER, WS_CAPTION,
    WS_CHILD, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_THICKFRAME,
};
use windows::core::{PCWSTR, w};

const ID_GAME_EDIT: isize = 101;
const ID_BROWSE_BTN: isize = 102;
const ID_PRESET_COMBO: isize = 103;
const ID_INPUT_COMBO: isize = 104;
const ID_PLAY_BTN: isize = 105;
const ID_BACKUP_BTN: isize = 106;
const ID_LOGS_BTN: isize = 107;
const ID_FSR_BTN: isize = 108;
const ID_STATUS_LBL: isize = 109;
const ID_FSR_LBL: isize = 110;
const ID_CACHE_LBL: isize = 111;
const ID_ZIP_BTN: isize = 112;
const ID_UPDATE_BTN: isize = 113;
const ID_TITLE_LBL: isize = 114;
const ID_VERSION_LBL: isize = 115;
const ID_GPU_LBL: isize = 116;
const ID_CPU_LBL: isize = 117;
const ID_CPU_VALUE: isize = 118;
const ID_GPU_VALUE: isize = 119;
const ID_GAME_LBL: isize = 120;
const ID_PRESET_LBL: isize = 121;
const ID_INPUT_LBL: isize = 122;
const ID_RAM_LBL: isize = 123;
const ID_RAM_VALUE: isize = 124;

const WM_LAUNCH_DONE: u32 = WM_APP + 1;
const WM_FSR_DONE: u32 = WM_APP + 2;
const WM_UTIL_DONE: u32 = WM_APP + 3;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// The controller poll timer (`ui::gamepad::POLL_MS`).
const PAD_TIMER: usize = 1;
/// Drives the hover fade while one is running.
const HOVER_TIMER: usize = 2;
const WINDOW_FRAME: WINDOW_STYLE = WINDOW_STYLE(
    WS_CAPTION.0 | WS_SYSMENU.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0,
);

// ── Unified Royal Purple Dark-Glass Palette (BGR COLORREF, matching F9 HUD) ─
const BG_DARK: COLORREF = COLORREF(0x0018_090D); // #0D0918
const CARD_BG: COLORREF = COLORREF(0x0028_0E15); // #150E28
const FIELD_DARK: COLORREF = COLORREF(0x0036_131D); // #1D1336
const BORDER_DIM: COLORREF = COLORREF(0x00D9_286D); // #6D28D9
const PLAY_FILL: COLORREF = COLORREF(0x00ED_3A7C); // #7C3AED
const PLAY_PRESSED: COLORREF = COLORREF(0x00EA_3393); // #9333EA
const PLAY_DISABLED: COLORREF = COLORREF(0x004A_2238); // muted violet
const BTN_FILL: COLORREF = COLORREF(0x0036_131D); // #1D1336
const BTN_PRESSED: COLORREF = COLORREF(0x0052_1F2E); // #2E1F52
const TEXT_WHITE: COLORREF = COLORREF(0x00FF_F3F5); // #F5F3FF
const TEXT_ACCENT: COLORREF = COLORREF(0x00FC_84C0); // #C084FC
const TEXT_MUTED: COLORREF = COLORREF(0x00CE_9CAC); // #AC9CCE
const STATUS_GREEN: COLORREF = COLORREF(0x0080_DE4A); // #4ADE80

struct AppState {
    root: PathBuf,
    layout: logic::Layout,
    gpu: Option<logic::GpuInfo>,
    barlow: bool,
    game_dir: Option<PathBuf>,
    running: bool,
    installing_fsr: bool,
    fsr_ready: bool,
    last_status: String,
    hwnd_main: isize,
    hwnd_game: isize,
    hwnd_preset: isize,
    hwnd_input: isize,
    hwnd_play: isize,
    hwnd_fsr_btn: isize,
    hwnd_zip_btn: isize,
    hwnd_update_btn: isize,
    hwnd_status: isize,
    hwnd_fsr_lbl: isize,
    brush_bg: isize,
    brush_card: isize,
    brush_field: isize,
    font_brand: isize,
    font_play: isize,
    font_btn: isize,
    font_ui: isize,
}

static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();

/// The Direct2D side of the window, on the window's thread. Never kept
/// borrowed across a call that can send the window a message.
struct Ui {
    /// `None` when Direct2D could not start: the window is then plain.
    renderer: Option<ui::d2d::Renderer>,
    model: ui::Model,
    /// The DPI the window is drawn for: its monitor's, or `forced_dpi`.
    dpi: u32,
    /// A debug build's `--scale` as a DPI; the monitor's DPI is then ignored.
    forced_dpi: Option<u32>,
    /// The icons last sent with `WM_SETICON` (big, small), destroyed when
    /// replaced.
    icons: [Option<HICON>; 2],
    /// Keyboard, controller and click focus; `model.focus` shows it.
    focus: ui::focus::Focus,
    /// The focus ring shows: the keyboard or the controller moved the focus
    /// last. A click moves it too, but hides the ring.
    focus_visible: bool,
    hover: ui::focus::Hover,
    /// When the hover fade last moved; `None` while nothing fades.
    hover_tick: Option<Instant>,
    /// The widget the left button went down on.
    pressed: Option<ui::widgets::WidgetId>,
    /// `TrackMouseEvent` will send `WM_MOUSELEAVE`.
    tracking_mouse: bool,
    pad: ui::gamepad::Pad,
    /// `PAD_TIMER` runs: the window is in front and no game runs
    /// (`model.running`, the game-running flag the launch sets).
    pad_polling: bool,
    /// The clock the controller's repeat times count from.
    epoch: Instant,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// Runs `f` on the window's `Ui` unless it is missing or already borrowed.
fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

/// The Darp icon (resource 1, `assets/darp.rc`) at the size `metrics` give at `dpi`.
fn load_icon(dpi: u32, metrics: (SYSTEM_METRICS_INDEX, SYSTEM_METRICS_INDEX)) -> Option<HICON> {
    unsafe {
        let inst = GetModuleHandleW(None).ok()?;
        let (cx, cy) = (
            GetSystemMetricsForDpi(metrics.0, dpi),
            GetSystemMetricsForDpi(metrics.1, dpi),
        );
        // MAKEINTRESOURCEW(1).
        let handle = LoadImageW(
            Some(HINSTANCE(inst.0)),
            PCWSTR(1 as _),
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR,
        )
        .ok()?;
        Some(HICON(handle.0))
    }
}

/// Gives the window the Darp icon at its DPI's sizes, for the title bar, the
/// taskbar and Alt-Tab, and destroys the icons it replaces.
fn set_window_icons(hwnd: HWND, dpi: u32) {
    let big = load_icon(dpi, (SM_CXICON, SM_CYICON));
    let small = load_icon(dpi, (SM_CXSMICON, SM_CYSMICON));
    for (kind, icon) in [(ICON_BIG, big), (ICON_SMALL, small)] {
        if let Some(icon) = icon {
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(kind as usize)),
                    Some(LPARAM(icon.0 as isize)),
                );
            }
        }
    }
    let old = with_ui(|ui| std::mem::replace(&mut ui.icons, [big, small])).unwrap_or_default();
    for (old, new) in old.into_iter().zip([big, small]) {
        // A size that failed to load keeps the old icon on the window.
        if let (Some(old), Some(_)) = (old, new) {
            let _ = unsafe { DestroyIcon(old) };
        }
    }
}

/// The page's widgets as they are drawn now: the layout `Renderer::paint`
/// draws, for hit-testing and the focus.
fn page_widgets(hwnd: HWND, ui: &Ui) -> Vec<ui::widgets::Widget> {
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    let client = ui::RectF::new(
        0.0,
        0.0,
        (rc.right - rc.left).max(0) as f32,
        (rc.bottom - rc.top).max(0) as f32,
    );
    ui::pages::layout_page(ui.model.page, client, ui.dpi as f32, &ui.model)
}

/// Puts the focus ring on the focused widget, or takes it away.
fn show_focus(hwnd: HWND, ui: &mut Ui) {
    ui.model.focus = if ui.focus_visible {
        ui.focus.current(&page_widgets(hwnd, ui))
    } else {
        None
    };
}

fn repaint(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// A step from a key or the controller. While the ring is hidden, a key
/// that would move or press only shows where the focus is: nothing is
/// pressed that the user cannot see.
fn navigate(hwnd: HWND, nav: ui::focus::Nav) {
    use ui::focus::{Action, Nav};
    let action = with_ui(|ui| {
        let reveal_only =
            !ui.focus_visible && !matches!(nav, Nav::Back | Nav::NextTab | Nav::PrevTab);
        ui.focus_visible = true;
        let action = if reveal_only {
            Action::None
        } else {
            let widgets = page_widgets(hwnd, ui);
            ui.focus.apply(nav, &widgets)
        };
        show_focus(hwnd, ui);
        action
    });
    if let Some(action) = action {
        perform(hwnd, action);
    }
    repaint(hwnd);
}

/// Does what a key, the controller or a click asked for: a tab shows its
/// page and Back returns to the Play page. Play, the card's buttons and
/// ◀ ▶ rows do nothing yet: Task 13 wires Play, later tasks the rest.
fn perform(hwnd: HWND, action: ui::focus::Action) {
    use ui::focus::Action;
    use ui::widgets::WidgetId;
    match action {
        Action::Activate(WidgetId::Tab(page)) => show_page(hwnd, page),
        Action::Back => {
            if with_ui(|ui| ui.model.page) != Some(ui::PageId::Play) {
                show_page(hwnd, ui::PageId::Play);
            }
        }
        Action::Activate(_) | Action::Step(..) | Action::None => {}
    }
}

/// Shows `page`, with the focus on its tab.
fn show_page(hwnd: HWND, page: ui::PageId) {
    with_ui(|ui| {
        ui.model.page = page;
        ui.focus.set_page(page);
        let widgets = page_widgets(hwnd, ui);
        ui.focus.set(ui::widgets::WidgetId::Tab(page), &widgets);
        show_focus(hwnd, ui);
    });
    repaint(hwnd);
}

/// The interactive widget at client point (`x`, `y`), in device pixels.
fn widget_at(hwnd: HWND, ui: &Ui, x: f32, y: f32) -> Option<ui::widgets::WidgetId> {
    page_widgets(hwnd, ui)
        .iter()
        .rev()
        .find(|w| w.interactive() && w.rect.contains_point(x, y))
        .map(|w| w.id)
}

/// The mouse position of a mouse message.
fn mouse_point(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16;
    (f32::from(x), f32::from(y))
}

/// The mouse is now over `id`: its highlight fades in and the old one out,
/// over `focus::HOVER_MS`; at once while a game runs (nothing animates then).
fn set_hover(hwnd: HWND, id: Option<ui::widgets::WidgetId>) {
    let start = with_ui(|ui| {
        if !ui.hover.set(id) {
            return false;
        }
        let elapsed = if ui.model.running { f32::INFINITY } else { 0.0 };
        let fading = ui.hover.advance(elapsed);
        ui.model.hover = ui.hover.amounts();
        // Already fading: the running timer carries on from its last tick.
        let start = fading && ui.hover_tick.is_none();
        if start {
            ui.hover_tick = Some(Instant::now());
        }
        start
    });
    if start == Some(true) {
        unsafe { SetTimer(Some(hwnd), HOVER_TIMER, ui::gamepad::POLL_MS, None) };
    }
    repaint(hwnd);
}

/// Reads the controller only while `active` (the window is in front and
/// not minimised) and no game runs; otherwise its timer is killed.
fn update_pad_polling(hwnd: HWND, active: bool) {
    let change = with_ui(|ui| {
        let want = active && !ui.model.running;
        if want == ui.pad_polling {
            return None;
        }
        ui.pad_polling = want;
        if want {
            ui.pad.reset();
        }
        Some(want)
    })
    .flatten();
    unsafe {
        match change {
            Some(true) => {
                SetTimer(Some(hwnd), PAD_TIMER, ui::gamepad::POLL_MS, None);
            }
            Some(false) => {
                let _ = KillTimer(Some(hwnd), PAD_TIMER);
            }
            None => {}
        }
    }
}

/// The DPI the window draws for (see `Ui::dpi`).
fn draw_dpi(hwnd: HWND) -> u32 {
    with_ui(|ui| ui.dpi).unwrap_or_else(|| unsafe { GetDpiForWindow(hwnd) }.max(96))
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn darp_root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn probe_gpu() -> Option<logic::GpuInfo> {
    unsafe {
        let factory = CreateDXGIFactory2::<IDXGIFactory6>(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        let mut idx = 0u32;
        while let Ok(adapter) = factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(idx, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) {
            idx += 1;
            if let Ok(desc) = adapter.GetDesc1()
                && (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) == 0
            {
                let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..end]).trim().to_owned();
                return Some(logic::GpuInfo {
                    name,
                    vendor_id: desc.VendorId,
                    vram_mib: (desc.DedicatedVideoMemory as u64) >> 20,
                });
            }
        }
        None
    }
}

fn pick_folder(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
            dialog.SetTitle(w!("Select Unpacked Game Folder (containing game_scarlett_master.exe)")).ok()?;
            dialog.Show(Some(owner)).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path_str = pwstr.to_string().ok()?;
            CoTaskMemFree(Some(pwstr.0 as *const _));
            Some(PathBuf::from(path_str))
        })();
        CoUninitialize();
        result
    }
}

fn open_in_explorer(path: &Path) {
    let _ = fs::create_dir_all(path);
    let wide = to_wide(&path.to_string_lossy());
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, SW_SHOW);
    }
}

fn open_url(url: &str) {
    let wide = to_wide(url);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, SW_SHOW);
    }
}

fn set_text(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

fn set_font(hwnd: HWND, font: HFONT) {
    unsafe {
        SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
    }
}

fn add_combo_item(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    unsafe {
        SendMessageW(hwnd, CB_ADDSTRING, None, Some(LPARAM(wide.as_ptr() as isize)));
    }
}

fn combo_index(hwnd: HWND) -> isize {
    unsafe { SendMessageW(hwnd, CB_GETCURSEL, None, None).0 }
}

fn fsr_button_label(ready: bool) -> &'static str {
    if ready { "FSR folder" } else { "Install FSR 4" }
}

fn client_layout(hwnd: HWND) -> layout::Layout {
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    layout::Layout::for_client(client.right - client.left, client.bottom - client.top)
}

/// The window size for a client area of `width`×`height` DIPs drawn at
/// `draw_dpi`, with the frame of a window on a `frame_dpi` monitor.
fn window_rect(width: i32, height: i32, draw_dpi: u32, frame_dpi: u32) -> RECT {
    let scale = |v: i32| (v as i64 * draw_dpi as i64 / 96) as i32;
    let mut bounds = RECT {
        left: 0,
        top: 0,
        right: scale(width),
        bottom: scale(height),
    };
    let _ = unsafe {
        AdjustWindowRectExForDpi(
            &mut bounds,
            WINDOW_FRAME,
            false,
            Default::default(),
            frame_dpi,
        )
    };
    bounds
}

fn native_control_height(id: isize, bounds: layout::Bounds) -> i32 {
    if matches!(id, ID_PRESET_COMBO | ID_INPUT_COMBO) { 136 } else { bounds.height }
}

unsafe fn draw_button(dis: &DRAWITEMSTRUCT, font_play: HFONT, font_btn: HFONT) {
    unsafe {
        let hdc = dis.hDC;
        let rc = dis.rcItem;
        let id = dis.CtlID as isize;
        let is_play = id == ID_PLAY_BTN;
        let is_pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        let is_disabled = (dis.itemState.0 & ODS_DISABLED.0) != 0;
        let is_focused = (dis.itemState.0 & ODS_FOCUS.0) != 0;

        let is_browse = id == ID_BROWSE_BTN;
        let bg_color = if is_play { CARD_BG } else { BG_DARK };
        let br_clear = CreateSolidBrush(bg_color);
        FillRect(hdc, &rc, br_clear);
        let _ = DeleteObject(HGDIOBJ(br_clear.0));

        let (fill_col, border_col, txt_col) = if is_play {
            if is_disabled {
                (PLAY_DISABLED, BORDER_DIM, TEXT_MUTED)
            } else if is_pressed {
                (PLAY_PRESSED, TEXT_ACCENT, TEXT_WHITE)
            } else {
                (PLAY_FILL, TEXT_ACCENT, TEXT_WHITE)
            }
        } else if is_disabled {
            (bg_color, BTN_PRESSED, TEXT_MUTED)
        } else if is_pressed {
            (BTN_PRESSED, TEXT_ACCENT, TEXT_WHITE)
        } else if is_focused {
            (BTN_FILL, TEXT_ACCENT, TEXT_WHITE)
        } else if is_browse {
            (BTN_FILL, BTN_PRESSED, TEXT_WHITE)
        } else {
            (BG_DARK, BTN_PRESSED, TEXT_MUTED)
        };

        let pen = CreatePen(PS_SOLID, if is_play { 2 } else { 1 }, border_col);
        let br = CreateSolidBrush(fill_col);
        let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
        let old_br = SelectObject(hdc, HGDIOBJ(br.0));
        let r = if is_play { 10 } else { 8 };
        let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, r, r);

        let mut buf = [0u16; 128];
        let len = GetWindowTextW(dis.hwndItem, &mut buf) as usize;
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, txt_col);
        let font = if is_play { font_play } else { font_btn };
        let old_font = SelectObject(hdc, HGDIOBJ(font.0));
        let mut text_rc = rc;
        if is_pressed {
            text_rc.top += 1;
            text_rc.bottom += 1;
        }
        DrawTextW(hdc, &mut buf[..len], &mut text_rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

        let _ = SelectObject(hdc, old_font);
        let _ = SelectObject(hdc, old_pen);
        let _ = SelectObject(hdc, old_br);
        let _ = DeleteObject(HGDIOBJ(pen.0));
        let _ = DeleteObject(HGDIOBJ(br.0));
    }
}

/// Runs the game to its exit and backs the save folder up after a clean one. Returns the status line.
fn run_and_back_up(
    root: &Path,
    layout: &logic::Layout,
    runtime_exe: &Path,
    game_dir: &Path,
    preset: &str,
    input_mode: &str,
) -> String {
    for dir in [&layout.cache_dir, &layout.data_dir, &layout.logs_dir] {
        let _ = fs::create_dir_all(dir);
    }
    logic::prune_logs_and_dumps(&layout.logs_dir);

    let log_path = layout.logs_dir.join(format!("play-{}.log", logic::timestamp_slug()));
    let game_exe = logic::game_exe_path(game_dir);

    let mut cmd = Command::new(runtime_exe);
    cmd.args(["run"])
        .arg(&game_exe)
        .args(["--execute", "--console", preset])
        .current_dir(root)
        .env("LARP_CACHE_DIR", &layout.cache_dir)
        .env("LARP_DATA_DIR", &layout.data_dir)
        .env("LARP_DLSS_PATH", layout.bin_dir.join("dlss"))
        .env("LARP_FSR_PATH", layout.bin_dir.join("fsr"))
        .env("LARP_SHADER_REPLACE", layout.bin_dir.join("shader-replace"))
        .env("LARP_CONTROLS", input_mode)
        .env("LARP_NO_MODS", "1")
        .env("LARP_DISPLAY_MODE", "borderless")
        .env("LARP_PIPELINE_WAIT_MS", "8")
        .env("LARP_LOG", "info")
        .creation_flags(CREATE_NO_WINDOW);

    // An MFG Unlocker DLL in Darp's folder is not loaded unasked (INTAKE-001); a
    // variable the user set, or the F10 menu's option, still decides.
    if let Some(off) =
        logic::mfg_unlocker_env(std::env::var_os("LARP_MFG_UNLOCKER").as_deref(), &layout.data_dir)
    {
        cmd.env("LARP_MFG_UNLOCKER", off);
    }

    let controls_ini = root.join("controls.ini");
    if controls_ini.is_file() {
        cmd.env("LARP_CONTROLS_INI", controls_ini);
    }

    if let Ok(log_file) = File::create(&log_path)
        && let Ok(err_file) = log_file.try_clone()
    {
        cmd.stdout(Stdio::from(log_file)).stderr(Stdio::from(err_file));
    }

    match cmd.status() {
        Ok(status) => {
            let code = status.code().unwrap_or(-1);
            if code == 0 {
                let report = logic::backup_saves(
                    &layout.data_dir,
                    &layout.backups_dir,
                    logic::DEFAULT_KEEP_SNAPSHOTS,
                );
                format!("Exited cleanly (0) — {}", report.summary())
            } else {
                format!("Exited with code {code} — click Open Logs to inspect.")
            }
        }
        Err(e) => format!("Failed to launch Darp runtime: {e}"),
    }
}

#[allow(
    dead_code,
    reason = "Task 13 wires it to the Direct2D Play button; Play is inert until then"
)]
fn launch_game(hwnd: HWND) {
    let setup = {
        let mut s = STATE.get().unwrap().lock().unwrap();
        if s.running {
            return;
        }
        let hwnd_status = HWND(s.hwnd_status as _);
        let Some(gd) = s.game_dir.clone() else {
            drop(s);
            set_text(hwnd_status, "Please select your unpacked game folder first.");
            return;
        };
        let game_exe = logic::game_exe_path(&gd);
        if !game_exe.is_file() {
            drop(s);
            set_text(hwnd_status, "game_scarlett_master.exe not found in selected folder.");
            return;
        }
        let Some(runtime_exe) = logic::runtime_exe_path(&s.layout.bin_dir) else {
            drop(s);
            set_text(hwnd_status, "Darp runtime (darp-core.exe / larp.exe) is missing from this folder.");
            return;
        };
        let hwnd_preset = HWND(s.hwnd_preset as _);
        let hwnd_input = HWND(s.hwnd_input as _);
        let auto_preset = s
            .gpu
            .as_ref()
            .map_or("series-s", |g| logic::recommended_preset(g.vram_mib));
        s.running = true;
        (
            s.root.clone(),
            s.layout.clone(),
            runtime_exe,
            gd,
            hwnd_preset,
            hwnd_input,
            auto_preset,
            HWND(s.hwnd_play as _),
            hwnd_status,
        )
    };
    let (root, layout, runtime_exe, game_dir, hwnd_preset, hwnd_input, auto_preset, hwnd_play, hwnd_status) = setup;
    let preset = match combo_index(hwnd_preset) {
        1 => "series-x",
        2 => "series-s",
        _ => auto_preset,
    }
    .to_owned();
    let input_mode = match combo_index(hwnd_input) {
        1 => "mnk",
        2 => "pad",
        _ => "auto",
    }
    .to_owned();

    unsafe {
        let _ = EnableWindow(hwnd_play, false);
    }
    set_text(hwnd_status, &format!("Running Darp ({preset})..."));

    let main_hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        // The pin is checked before anything is created or pruned for this launch.
        let msg = match logic::check_runtime_pin(&root, &runtime_exe) {
            Err(blocked) => blocked,
            Ok(()) => run_and_back_up(&root, &layout, &runtime_exe, &game_dir, &preset, &input_mode),
        };

        if let Ok(mut s) = STATE.get().unwrap().lock() {
            s.running = false;
            s.last_status = msg;
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(main_hwnd as _)), WM_LAUNCH_DONE, WPARAM(0), LPARAM(0));
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            unsafe {
                // Native title bar in the launcher palette.
                let dark: i32 = 1;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    &dark as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                );
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_CAPTION_COLOR,
                    &ui::theme::CAPTION_COLORREF as *const _ as *const _,
                    std::mem::size_of::<u32>() as u32,
                );
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_BORDER_COLOR,
                    &BORDER_DIM.0 as *const _ as *const _,
                    std::mem::size_of::<u32>() as u32,
                );
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_TEXT_COLOR,
                    &TEXT_ACCENT.0 as *const _ as *const _,
                    std::mem::size_of::<u32>() as u32,
                );

                let make_font = |height: i32, weight: i32, face: PCWSTR| -> HFONT {
                    CreateFontW(
                        height,
                        0,
                        0,
                        0,
                        weight,
                        0,
                        0,
                        0,
                        FONT_CHARSET(0),
                        FONT_OUTPUT_PRECISION(0),
                        FONT_CLIP_PRECISION(0),
                        FONT_QUALITY(CLEARTYPE_QUALITY.0),
                        0,
                        face,
                    )
                };
                let barlow = STATE.get().unwrap().lock().unwrap().barlow;
                let (display_face, button_face, text_face, button_weight) = if barlow {
                    (
                        w!("Barlow Condensed"),
                        w!("Barlow Semi Condensed SemiBold"),
                        w!("Barlow Semi Condensed Medium"),
                        400,
                    )
                } else {
                    (
                        w!("Bahnschrift Condensed"),
                        w!("Bahnschrift SemiCondensed"),
                        w!("Segoe UI"),
                        FW_SEMIBOLD.0 as i32,
                    )
                };
                let font_brand = make_font(-53, FW_BOLD.0 as i32, display_face);
                let font_play = make_font(-36, FW_BOLD.0 as i32, display_face);
                let font_btn = make_font(-20, button_weight, button_face);
                let font_ui = make_font(-20, 400, text_face);

                let inst = GetModuleHandleW(None).unwrap_or_default();
                let hinst = HINSTANCE(inst.0);

                let current_layout = client_layout(hwnd);
                let make = |cls: PCWSTR, text: &str, style: u32, id: isize| -> HWND {
                    let wt = to_wide(text);
                    let bounds = current_layout.control(id);
                    let child = CreateWindowExW(
                        Default::default(),
                        cls,
                        PCWSTR(wt.as_ptr()),
                        windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style),
                        bounds.x, bounds.y, bounds.width, native_control_height(id, bounds),
                        Some(hwnd),
                        Some(windows::Win32::UI::WindowsAndMessaging::HMENU(id as _)),
                        Some(hinst),
                        None,
                    )
                    .unwrap_or_default();
                    set_font(child, font_ui);
                    child
                };

                // The GDI controls are created hidden: Direct2D draws the window.
                // Their jobs move to the new pages in Tasks 11-13.
                let label = WS_CHILD.0 | 0x0080; // SS_NOPREFIX
                let button = (WS_CHILD | WS_TABSTOP).0 | BS_OWNERDRAW as u32;
                let combo = (WS_CHILD | WS_TABSTOP).0 | CBS_DROPDOWNLIST as u32;

                let hwnd_title = make(w!("STATIC"), "DARP", label, ID_TITLE_LBL);
                set_font(hwnd_title, font_brand);
                make(w!("STATIC"), logic::DARP_VERSION, label, ID_VERSION_LBL);

                let (
                    gpu,
                    up,
                    cache,
                    gpu_line,
                    fsr_line,
                    fsr_ready,
                    cache_line,
                    game_text,
                    game_ready,
                    auto_preset,
                ) = {
                    let s = STATE.get().unwrap().lock().unwrap();
                    let gpu_line = match &s.gpu {
                        Some(g) => hardware::gpu_label(&g.name, g.vram_mib),
                        None => "Unavailable".to_owned(),
                    };
                    let up = logic::UpscalerStatus::detect(&s.layout.bin_dir);
                    let fsr_line = up.summary();
                    let cache = logic::CacheStatus::detect(&s.layout.cache_dir);
                    let cache_line = format!("Cache:  {}", cache.summary());
                    let game_text = s
                        .game_dir
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let game_ready = s.game_dir.as_deref().is_some_and(|dir| logic::game_exe_path(dir).is_file());
                    let auto_preset = s
                        .gpu
                        .as_ref()
                        .map_or("series-s", |g| logic::recommended_preset(g.vram_mib))
                        .to_owned();
                    (
                        s.gpu.clone(),
                        up,
                        cache,
                        gpu_line,
                        fsr_line,
                        up.fsr_fg,
                        cache_line,
                        game_text,
                        game_ready,
                        auto_preset,
                    )
                };

                let cpu = hardware::processor_name();
                let cpu_line = cpu.clone().unwrap_or_else(|| "Unavailable".to_owned());
                let ram_line = hardware::memory_label();
                let system = ui::system_rows(cpu, gpu.as_ref(), ram_line.clone(), up, cache);
                for (caption, value, label_id, value_id) in [
                    ("CPU", &cpu_line, ID_CPU_LBL, ID_CPU_VALUE),
                    ("GPU", &gpu_line, ID_GPU_LBL, ID_GPU_VALUE),
                    ("RAM", &ram_line, ID_RAM_LBL, ID_RAM_VALUE),
                ] {
                    make(w!("STATIC"), caption, label, label_id);
                    set_font(make(w!("STATIC"), value, label, value_id), font_btn);
                }

                make(w!("STATIC"), "Game folder", label, ID_GAME_LBL);
                let hwnd_game = make(
                    w!("EDIT"),
                    &game_text,
                    (WS_CHILD | WS_BORDER | WS_TABSTOP).0 | 0x0880, // ES_READONLY | ES_AUTOHSCROLL
                    ID_GAME_EDIT,
                );
                make(w!("BUTTON"), "Browse…", button, ID_BROWSE_BTN);

                make(w!("STATIC"), "Console preset", label, ID_PRESET_LBL);
                let hwnd_preset = make(w!("COMBOBOX"), "", combo, ID_PRESET_COMBO);
                combo::apply(hwnd_preset);
                add_combo_item(hwnd_preset, &format!("Auto ({auto_preset})"));
                add_combo_item(hwnd_preset, "Series X (16 GB+ VRAM)");
                add_combo_item(hwnd_preset, "Series S (8-12 GB VRAM)");
                SendMessageW(hwnd_preset, CB_SETCURSEL, Some(WPARAM(0)), None);

                make(w!("STATIC"), "Controls", label, ID_INPUT_LBL);
                let hwnd_input = make(w!("COMBOBOX"), "", combo, ID_INPUT_COMBO);
                combo::apply(hwnd_input);
                add_combo_item(hwnd_input, "Auto (KBM + Gamepad)");
                add_combo_item(hwnd_input, "Keyboard & Mouse");
                add_combo_item(hwnd_input, "Gamepad Only");
                SendMessageW(hwnd_input, CB_SETCURSEL, Some(WPARAM(0)), None);

                let hwnd_play = make(w!("BUTTON"), "PLAY", button, ID_PLAY_BTN);
                make(w!("BUTTON"), "Back up saves", button, ID_BACKUP_BTN);
                make(w!("BUTTON"), "Open logs", button, ID_LOGS_BTN);
                let hwnd_zip_btn = make(w!("BUTTON"), "Zip logs", button, ID_ZIP_BTN);
                let hwnd_fsr_btn = make(w!("BUTTON"), fsr_button_label(fsr_ready), button, ID_FSR_BTN);
                let hwnd_update_btn = make(w!("BUTTON"), "Check updates", button, ID_UPDATE_BTN);

                let status = if game_ready { "Ready to play" } else { "Choose the folder that contains the game executable." };
                with_ui(|ui| {
                    ui.model.system = system;
                    ui.model.status = status.to_owned();
                });
                let hwnd_status = make(w!("STATIC"), status, label, ID_STATUS_LBL);
                set_font(hwnd_status, font_btn);
                let hwnd_fsr_lbl = make(w!("STATIC"), &fsr_line, label, ID_FSR_LBL);
                make(w!("STATIC"), &cache_line, label, ID_CACHE_LBL);

                let mut s = STATE.get().unwrap().lock().unwrap();
                s.fsr_ready = fsr_ready;
                s.hwnd_main = hwnd.0 as isize;
                s.hwnd_game = hwnd_game.0 as isize;
                s.hwnd_preset = hwnd_preset.0 as isize;
                s.hwnd_input = hwnd_input.0 as isize;
                s.hwnd_play = hwnd_play.0 as isize;
                s.hwnd_fsr_btn = hwnd_fsr_btn.0 as isize;
                s.hwnd_zip_btn = hwnd_zip_btn.0 as isize;
                s.hwnd_update_btn = hwnd_update_btn.0 as isize;
                s.hwnd_status = hwnd_status.0 as isize;
                s.hwnd_fsr_lbl = hwnd_fsr_lbl.0 as isize;
                s.font_brand = font_brand.0 as isize;
                s.font_play = font_play.0 as isize;
                s.font_btn = font_btn.0 as isize;
                s.font_ui = font_ui.0 as isize;
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let frame_dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            let bounds = window_rect(
                ui::theme::MIN_WIDTH,
                ui::theme::MIN_HEIGHT,
                draw_dpi(hwnd),
                frame_dpi,
            );
            let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            info.ptMinTrackSize.x = bounds.right - bounds.left;
            info.ptMinTrackSize.y = bounds.bottom - bounds.top;
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as u32;
            let follow = with_ui(|ui| {
                if ui.forced_dpi.is_none() {
                    ui.dpi = dpi;
                }
                ui.forced_dpi.is_none()
            })
            .unwrap_or(true);
            if follow {
                // Windows' suggested rectangle keeps the window's place and its size in DIPs.
                let r = unsafe { &*(lparam.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            set_window_icons(hwnd, dpi);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE if wparam.0 as u32 != SIZE_MINIMIZED => {
            let (width, height) = (
                (lparam.0 & 0xFFFF) as u32,
                ((lparam.0 >> 16) & 0xFFFF) as u32,
            );
            with_ui(|ui| {
                if let Some(renderer) = ui.renderer.as_mut() {
                    renderer.resize(width, height);
                }
            });
            let layout = client_layout(hwnd);
            unsafe {
                for &(id, bounds) in layout.controls() {
                    if let Ok(child) = GetDlgItem(Some(hwnd), id as i32) {
                        let _ = SetWindowPos(
                            child,
                            None,
                            bounds.x,
                            bounds.y,
                            bounds.width,
                            native_control_height(id, bounds),
                            SWP_NOACTIVATE | SWP_NOZORDER,
                        );
                    }
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let painted = with_ui(|ui| {
                let dpi = ui.dpi as f32;
                ui.renderer.as_mut().map(|r| r.paint(hwnd, &ui.model, dpi))
            })
            .flatten();
            if matches!(painted, None | Some(ui::d2d::Painted::NotDrawn)) {
                // No Direct2D: at least the background colour, not garbage.
                let brush = STATE
                    .get()
                    .and_then(|c| c.lock().ok())
                    .map_or(0, |s| s.brush_bg);
                let mut client = RECT::default();
                unsafe {
                    let _ = GetClientRect(hwnd, &mut client);
                    FillRect(hdc, &client, HBRUSH(brush as _));
                }
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            if painted == Some(ui::d2d::Painted::Again) {
                // The device was lost; the target is made again on the next paint.
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_DRAWITEM => {
            let (font_play, font_btn) = STATE
                .get()
                .and_then(|c| c.lock().ok())
                .map_or((0, 0), |s| (s.font_play, s.font_btn));
            unsafe {
                let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
                draw_button(dis, HFONT(font_play as _), HFONT(font_btn as _));
            }
            LRESULT(1)
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as _);
            let ctrl = unsafe { GetDlgCtrlID(HWND(lparam.0 as _)) } as isize;
            let s = STATE.get().unwrap().lock().unwrap();
            let text_col = match ctrl {
                ID_TITLE_LBL | ID_CPU_VALUE | ID_GPU_VALUE | ID_RAM_VALUE | ID_STATUS_LBL | ID_GAME_EDIT => TEXT_WHITE,
                ID_FSR_LBL if s.fsr_ready => STATUS_GREEN,
                _ => TEXT_MUTED,
            };
            let (bg_col, brush) = match ctrl {
                ID_GAME_EDIT => (FIELD_DARK, s.brush_field),
                ID_STATUS_LBL | ID_FSR_LBL | ID_CACHE_LBL => (CARD_BG, s.brush_card),
                _ => (BG_DARK, s.brush_bg),
            };
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, text_col);
                SetBkColor(hdc, bg_col);
            }
            LRESULT(brush)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let hdc = HDC(wparam.0 as _);
            let s = STATE.get().unwrap().lock().unwrap();
            unsafe {
                SetTextColor(hdc, TEXT_WHITE);
                SetBkColor(hdc, FIELD_DARK);
            }
            LRESULT(s.brush_field)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as isize;
            match id {
                ID_BROWSE_BTN => {
                    if let Some(dir) = pick_folder(hwnd) {
                        let valid = logic::game_exe_path(&dir).is_file();
                        let (hwnd_game, hwnd_status, status_msg) = {
                            let mut s = STATE.get().unwrap().lock().unwrap();
                            let msg = if valid {
                                let _ = logic::write_game_dir(&s.root, &dir);
                                s.game_dir = Some(dir.clone());
                                "Game folder saved."
                            } else {
                                "Selected folder does not contain game_scarlett_master.exe."
                            };
                            (HWND(s.hwnd_game as _), HWND(s.hwnd_status as _), msg)
                        };
                        set_text(hwnd_game, &dir.to_string_lossy());
                        set_text(hwnd_status, status_msg);
                    }
                }
                // Play is inert until Task 13 wires the Direct2D button.
                ID_PLAY_BTN => {}
                ID_BACKUP_BTN => {
                    let (layout, hwnd_status) = {
                        let s = STATE.get().unwrap().lock().unwrap();
                        (s.layout.clone(), HWND(s.hwnd_status as _))
                    };
                    let report = logic::backup_saves(
                        &layout.data_dir,
                        &layout.backups_dir,
                        logic::DEFAULT_KEEP_SNAPSHOTS,
                    );
                    set_text(hwnd_status, &report.summary());
                }
                ID_LOGS_BTN => {
                    let logs_dir = STATE.get().unwrap().lock().unwrap().layout.logs_dir.clone();
                    open_in_explorer(&logs_dir);
                }
                ID_FSR_BTN => {
                    let (root, bin_dir, hwnd_fsr_btn, hwnd_status, already_ready, busy) = {
                        let mut s = STATE.get().unwrap().lock().unwrap();
                        let ready = logic::UpscalerStatus::detect(&s.layout.bin_dir).fsr_fg;
                        let busy = s.installing_fsr;
                        if !ready && !busy {
                            s.installing_fsr = true;
                        }
                        (
                            s.root.clone(),
                            s.layout.bin_dir.clone(),
                            HWND(s.hwnd_fsr_btn as _),
                            HWND(s.hwnd_status as _),
                            ready,
                            busy,
                        )
                    };
                    if busy {
                        return LRESULT(0);
                    }
                    let fsr_dir = bin_dir.join("fsr");
                    let installer = root.join("tools").join("install-fsr.ps1");
                    if already_ready || !installer.is_file() {
                        if !already_ready {
                            if let Ok(mut s) = STATE.get().unwrap().lock() {
                                s.installing_fsr = false;
                            }
                        }
                        open_in_explorer(&fsr_dir);
                        return LRESULT(0);
                    }
                    unsafe {
                        let _ = EnableWindow(hwnd_fsr_btn, false);
                    }
                    set_text(hwnd_status, "Downloading AMD FSR 4.0/3.1 from AMD GPUOpen (~83 MB)...");
                    let main_hwnd = hwnd.0 as isize;
                    std::thread::spawn(move || {
                        let out = Command::new("powershell.exe")
                            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                            .arg(&installer)
                            .args(["-FsrDir"])
                            .arg(&fsr_dir)
                            .creation_flags(CREATE_NO_WINDOW)
                            .output();
                        let msg = match out {
                            Ok(o) if o.status.success() => {
                                "AMD FSR 4.0 / 3.1 installed & SHA-256 verified! Ready to play.".to_owned()
                            }
                            Ok(o) => {
                                let err = String::from_utf8_lossy(&o.stderr);
                                let first = err.lines().next().unwrap_or("download failed").trim();
                                format!("FSR 4 install failed: {first}")
                            }
                            Err(e) => format!("FSR 4 install failed: {e}"),
                        };
                        if let Ok(mut s) = STATE.get().unwrap().lock() {
                            s.installing_fsr = false;
                            s.last_status = msg;
                        }
                        unsafe {
                            let _ = PostMessageW(Some(HWND(main_hwnd as _)), WM_FSR_DONE, WPARAM(0), LPARAM(0));
                        }
                    });
                }
                ID_ZIP_BTN => {
                    let (root, layout, hwnd_zip_btn, hwnd_status) = {
                        let s = STATE.get().unwrap().lock().unwrap();
                        (
                            s.root.clone(),
                            s.layout.clone(),
                            HWND(s.hwnd_zip_btn as _),
                            HWND(s.hwnd_status as _),
                        )
                    };
                    let Some(runtime_exe) = logic::runtime_exe_path(&layout.bin_dir) else {
                        set_text(hwnd_status, "Darp runtime (darp-core.exe / larp.exe) is missing from this folder.");
                        return LRESULT(0);
                    };
                    unsafe {
                        let _ = EnableWindow(hwnd_zip_btn, false);
                    }
                    set_text(hwnd_status, "Creating sanitized log ZIP (username stripped)...");
                    let main_hwnd = hwnd.0 as isize;
                    std::thread::spawn(move || {
                        let out = Command::new(&runtime_exe)
                            .arg("zip-logs")
                            .current_dir(&root)
                            .env("LARP_CACHE_DIR", &layout.cache_dir)
                            .env("LARP_DATA_DIR", &layout.data_dir)
                            .creation_flags(CREATE_NO_WINDOW)
                            .output();
                        let msg = match out {
                            Ok(o) if o.status.success() => {
                                open_in_explorer(&root);
                                "Sanitized log ZIP created! (Never upload .dmp files.)".to_owned()
                            }
                            Ok(o) => {
                                let err = String::from_utf8_lossy(&o.stderr);
                                let first = err.lines().next().unwrap_or("zip-logs failed").trim();
                                format!("Zip Logs failed: {first}")
                            }
                            Err(e) => format!("Zip Logs failed: {e}"),
                        };
                        if let Ok(mut s) = STATE.get().unwrap().lock() {
                            s.last_status = msg;
                        }
                        unsafe {
                            let _ = PostMessageW(Some(HWND(main_hwnd as _)), WM_UTIL_DONE, WPARAM(0), LPARAM(0));
                        }
                    });
                }
                ID_UPDATE_BTN => {
                    let (hwnd_update_btn, hwnd_status) = {
                        let s = STATE.get().unwrap().lock().unwrap();
                        (HWND(s.hwnd_update_btn as _), HWND(s.hwnd_status as _))
                    };
                    unsafe {
                        let _ = EnableWindow(hwnd_update_btn, false);
                    }
                    set_text(hwnd_status, "Checking GitHub Releases for updates...");
                    let main_hwnd = hwnd.0 as isize;
                    std::thread::spawn(move || {
                        let ps_cmd = format!(
                            "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; \
                             (Invoke-RestMethod -Uri '{}' -Headers @{{'User-Agent'='Darp-Launcher'}}).tag_name",
                            logic::RELEASES_API_URL
                        );
                        let out = Command::new("powershell.exe")
                            .args(["-NoProfile", "-Command", &ps_cmd])
                            .creation_flags(CREATE_NO_WINDOW)
                            .output();
                        let msg = match out {
                            Ok(o) if o.status.success() => {
                                let tag = String::from_utf8_lossy(&o.stdout).trim().to_owned();
                                if tag.is_empty() {
                                    "Could not read latest release tag.".to_owned()
                                } else if tag == logic::DARP_VERSION {
                                    format!("Up to date ({})!", logic::DARP_VERSION)
                                } else {
                                    open_url(logic::RELEASES_WEB_URL);
                                    format!("Update available: {tag} (current: {}) — opened Releases.", logic::DARP_VERSION)
                                }
                            }
                            _ => "Update check failed (offline or GitHub unreachable).".to_owned(),
                        };
                        if let Ok(mut s) = STATE.get().unwrap().lock() {
                            s.last_status = msg;
                        }
                        unsafe {
                            let _ = PostMessageW(Some(HWND(main_hwnd as _)), WM_UTIL_DONE, WPARAM(0), LPARAM(0));
                        }
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            // Low word: activated (not WA_INACTIVE); high word: minimised.
            let active = (wparam.0 & 0xFFFF) != 0 && (wparam.0 >> 16) & 0xFFFF == 0;
            update_pad_polling(hwnd, active);
            if (wparam.0 & 0xFFFF) != 0 {
                let info = STATE.get().and_then(|cell| {
                    let s = cell.lock().ok()?;
                    if s.hwnd_fsr_lbl == 0 {
                        return None;
                    }
                    Some((
                        s.layout.bin_dir.clone(),
                        HWND(s.hwnd_fsr_lbl as _),
                        s.hwnd_fsr_btn,
                    ))
                });
                if let Some((bin_dir, hwnd_fsr_lbl, hwnd_fsr_btn)) = info {
                    let status = logic::UpscalerStatus::detect(&bin_dir);
                    if let Some(cell) = STATE.get()
                        && let Ok(mut s) = cell.lock()
                    {
                        s.fsr_ready = status.fsr_fg;
                    }
                    set_text(hwnd_fsr_lbl, &status.summary());
                    if hwnd_fsr_btn != 0 {
                        set_text(
                            HWND(hwnd_fsr_btn as _),
                            fsr_button_label(status.fsr_fg),
                        );
                    }
                }
            }
            // Gives the window the keyboard focus when it is activated.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KEYDOWN => {
            use ui::focus::Nav;
            let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
            match ui::focus::key_to_nav(wparam.0 as u16, shift) {
                Some(nav) => {
                    // Bit 30: the key was already down (auto-repeat). A held
                    // arrow walks on; Enter, Esc and Tab act once.
                    let repeat = lparam.0 & (1 << 30) != 0;
                    if !repeat || matches!(nav, Nav::Up | Nav::Down | Nav::Left | Nav::Right) {
                        navigate(hwnd, nav);
                    }
                    LRESULT(0)
                }
                None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_point(lparam);
            let track = with_ui(|ui| !std::mem::replace(&mut ui.tracking_mouse, true));
            if track == Some(true) {
                let mut leave = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                if unsafe { TrackMouseEvent(&mut leave) }.is_err() {
                    with_ui(|ui| ui.tracking_mouse = false);
                }
            }
            if let Some(hit) = with_ui(|ui| widget_at(hwnd, ui, x, y)) {
                set_hover(hwnd, hit);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_ui(|ui| ui.tracking_mouse = false);
            set_hover(hwnd, None);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_point(lparam);
            let hit = with_ui(|ui| {
                ui.pressed = widget_at(hwnd, ui, x, y);
                ui.pressed
            })
            .flatten();
            if hit.is_some() {
                unsafe { SetCapture(hwnd) };
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_point(lparam);
            let (pressed, hit) = with_ui(|ui| (ui.pressed.take(), widget_at(hwnd, ui, x, y)))
                .unwrap_or((None, None));
            if pressed.is_some() {
                // Sends WM_CAPTURECHANGED, so not inside `with_ui`.
                let _ = unsafe { ReleaseCapture() };
            }
            // A click: pressed and released on the same widget. The focus
            // moves there, without its ring.
            if let Some(id) = pressed
                && hit == Some(id)
            {
                with_ui(|ui| {
                    let widgets = page_widgets(hwnd, ui);
                    ui.focus.set(id, &widgets);
                    ui.focus_visible = false;
                    show_focus(hwnd, ui);
                });
                perform(hwnd, ui::focus::Action::Activate(id));
                repaint(hwnd);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with_ui(|ui| ui.pressed = None);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == PAD_TIMER => {
            let in_front = unsafe { GetForegroundWindow() == hwnd && !IsIconic(hwnd).as_bool() };
            // Not in front any more (or a game started): stop reading.
            update_pad_polling(hwnd, in_front);
            let navs = with_ui(|ui| {
                if !ui.pad_polling {
                    return Vec::new();
                }
                let now = u64::try_from(ui.epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
                ui.pad.poll(now)
            })
            .unwrap_or_default();
            for nav in navs {
                navigate(hwnd, nav);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == HOVER_TIMER => {
            let done = with_ui(|ui| {
                let now = Instant::now();
                let elapsed = ui
                    .hover_tick
                    .map_or(0.0, |t| now.duration_since(t).as_secs_f32() * 1000.0);
                ui.hover_tick = Some(now);
                let elapsed = if ui.model.running {
                    f32::INFINITY
                } else {
                    elapsed
                };
                let fading = ui.hover.advance(elapsed);
                ui.model.hover = ui.hover.amounts();
                if !fading {
                    ui.hover_tick = None;
                }
                !fading
            })
            .unwrap_or(true);
            if done {
                let _ = unsafe { KillTimer(Some(hwnd), HOVER_TIMER) };
            }
            repaint(hwnd);
            LRESULT(0)
        }
        WM_FSR_DONE => {
            let (hwnd_fsr_btn, hwnd_fsr_lbl, hwnd_status, bin_dir, text) = {
                let s = STATE.get().unwrap().lock().unwrap();
                (
                    HWND(s.hwnd_fsr_btn as _),
                    HWND(s.hwnd_fsr_lbl as _),
                    HWND(s.hwnd_status as _),
                    s.layout.bin_dir.clone(),
                    s.last_status.clone(),
                )
            };
            let status = logic::UpscalerStatus::detect(&bin_dir);
            if let Ok(mut s) = STATE.get().unwrap().lock() {
                s.fsr_ready = status.fsr_fg;
            }
            unsafe {
                let _ = EnableWindow(hwnd_fsr_btn, true);
            }
            set_text(hwnd_fsr_btn, fsr_button_label(status.fsr_fg));
            set_text(hwnd_fsr_lbl, &status.summary());
            set_text(hwnd_status, &text);
            LRESULT(0)
        }
        WM_UTIL_DONE => {
            let (hwnd_zip_btn, hwnd_update_btn, hwnd_status, text) = {
                let s = STATE.get().unwrap().lock().unwrap();
                (
                    HWND(s.hwnd_zip_btn as _),
                    HWND(s.hwnd_update_btn as _),
                    HWND(s.hwnd_status as _),
                    s.last_status.clone(),
                )
            };
            unsafe {
                let _ = EnableWindow(hwnd_zip_btn, true);
                let _ = EnableWindow(hwnd_update_btn, true);
            }
            set_text(hwnd_status, &text);
            LRESULT(0)
        }
        WM_LAUNCH_DONE => {
            let (hwnd_play, hwnd_status, text) = {
                let s = STATE.get().unwrap().lock().unwrap();
                (HWND(s.hwnd_play as _), HWND(s.hwnd_status as _), s.last_status.clone())
            };
            unsafe {
                let _ = EnableWindow(hwnd_play, true);
            }
            set_text(hwnd_status, &text);
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn main() {
    // Sharp at any scaling: every size is worked out for the monitor's DPI.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let root = darp_root();
    // The launcher sets LARP_CONTROLS_INI on the game only when this file exists.
    let controls_ini_exists = root.join("controls.ini").is_file();
    let local_fonts = fonts::LocalFonts::load();
    let layout = logic::Layout::detect(&root);
    let gpu = probe_gpu();
    let game_dir = logic::read_game_dir(&root).or_else(|| layout.default_game_dir.clone());
    let brush_bg = unsafe { CreateSolidBrush(BG_DARK) };
    let brush_card = unsafe { CreateSolidBrush(CARD_BG) };
    let brush_field = unsafe { CreateSolidBrush(FIELD_DARK) };

    let _ = STATE.set(Mutex::new(AppState {
        root,
        layout,
        gpu,
        barlow: local_fonts.has_barlow(),
        game_dir,
        running: false,
        installing_fsr: false,
        fsr_ready: false,
        last_status: String::new(),
        hwnd_main: 0,
        hwnd_game: 0,
        hwnd_preset: 0,
        hwnd_input: 0,
        hwnd_play: 0,
        hwnd_fsr_btn: 0,
        hwnd_zip_btn: 0,
        hwnd_update_btn: 0,
        hwnd_status: 0,
        hwnd_fsr_lbl: 0,
        brush_bg: brush_bg.0 as isize,
        brush_card: brush_card.0 as isize,
        brush_field: brush_field.0 as isize,
        font_brand: 0,
        font_play: 0,
        font_btn: 0,
        font_ui: 0,
    }));

    // Debug builds only: `--scale <percent>`, `--demo-session clean|bad` and
    // `--no-picture` (the picture's file cut short, so it fails to decode).
    #[cfg(debug_assertions)]
    let (forced_dpi, demo_session, picture) = {
        let args = ui::parse_debug_args(
            std::env::args_os()
                .skip(1)
                .map(|a| a.to_string_lossy().into_owned()),
        );
        (
            args.scale_percent.map(|p| p * 96 / 100),
            args.demo_session.map(ui::demo_summary),
            if args.no_picture {
                &ui::picture::JPEG[..64]
            } else {
                ui::picture::JPEG
            },
        )
    };
    #[cfg(not(debug_assertions))]
    let (forced_dpi, demo_session, picture): (Option<u32>, Option<session::Summary>, &[u8]) =
        (None, None, ui::picture::JPEG);

    // The user's own LARP_* variables, read without `env::vars` (it panics on
    // a variable that is not Unicode).
    let switches = env_rules::test_switches(std::env::vars_os().map(|(k, v)| {
        (
            k.to_string_lossy().into_owned(),
            v.to_string_lossy().into_owned(),
        )
    }));
    let model = ui::Model {
        version: logic::DARP_VERSION.to_owned(),
        system: Vec::new(),
        notice: ui::notice_text(&switches, controls_ini_exists),
        status: String::new(),
        last_session: demo_session,
        quick: Vec::new(),
        tools: Vec::new(),
        setup: Vec::new(),
        running: false,
        page: ui::PageId::Play,
        focus: None,
        hover: Vec::new(),
    };
    let system_dpi = unsafe { GetDpiForSystem() }.max(96);
    UI.with(|cell| {
        *cell.borrow_mut() = Some(Ui {
            renderer: ui::d2d::Renderer::new(picture).ok(),
            model,
            dpi: forced_dpi.unwrap_or(system_dpi),
            forced_dpi,
            icons: [None, None],
            focus: ui::focus::Focus::new(ui::PageId::Play),
            focus_visible: false,
            hover: ui::focus::Hover::default(),
            hover_tick: None,
            pressed: None,
            tracking_mouse: false,
            pad: ui::gamepad::Pad::default(),
            pad_polling: false,
            epoch: Instant::now(),
        });
    });

    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let hinst = HINSTANCE(inst.0);
        let cls = w!("DarpLauncherWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: cls,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // No background brush: Direct2D paints every pixel (WM_ERASEBKGND).
            hIcon: load_icon(system_dpi, (SM_CXICON, SM_CYICON)).unwrap_or_default(),
            hIconSm: load_icon(system_dpi, (SM_CXSMICON, SM_CYSMICON)).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        // Created hidden, then sized for its own monitor's DPI and shown.
        let first = window_rect(
            ui::theme::CLIENT_WIDTH,
            ui::theme::CLIENT_HEIGHT,
            system_dpi,
            system_dpi,
        );
        let hwnd = CreateWindowExW(
            Default::default(),
            cls,
            w!("Darp Launcher"),
            WINDOW_FRAME,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            first.right - first.left,
            first.bottom - first.top,
            None,
            None,
            Some(hinst),
            None,
        )
        .expect("create launcher window");

        let window_dpi = GetDpiForWindow(hwnd).max(96);
        let dpi = forced_dpi.unwrap_or(window_dpi);
        with_ui(|ui| ui.dpi = dpi);
        let size = window_rect(
            ui::theme::CLIENT_WIDTH,
            ui::theme::CLIENT_HEIGHT,
            dpi,
            window_dpi,
        );
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            size.right - size.left,
            size.bottom - size.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        set_window_icons(hwnd, window_dpi);

        let _ = ShowWindow(hwnd, SW_SHOW);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
