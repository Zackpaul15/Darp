#![windows_subsystem = "windows"]

mod actions;
mod cache_clear;
mod custom_background;
mod env_rules;
mod fonts;
mod hardware;
mod hash;
mod instance;
mod logic;
mod procs;
mod session;
mod settings_file;
mod settings_table;
mod ui;

use std::cell::RefCell;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS,
    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory6,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, EndPaint, FillRect, HBRUSH, InvalidateRect, PAINTSTRUCT,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
    GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_SHIFT,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW,
    GetClientRect, GetForegroundWindow, GetMessageW, HICON, ICON_BIG, ICON_SMALL, IDC_ARROW,
    IMAGE_ICON, IsIconic, KillTimer, LR_DEFAULTCOLOR, LoadCursorW, LoadImageW, MINMAXINFO, MSG,
    PostMessageW, PostQuitMessage, RegisterClassExW, SIZE_MINIMIZED, SM_CXICON, SM_CXSMICON,
    SM_CYICON, SM_CYSMICON, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SYSTEM_METRICS_INDEX, SendMessageW, SetForegroundWindow, SetTimer, SetWindowPos,
    ShowWindow, TranslateMessage, WINDOW_STYLE, WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CLOSE,
    WM_CREATE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETICON, WM_SIZE, WM_TIMER,
    WNDCLASSEXW, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
};
use windows::core::{PCWSTR, w};

use settings_file::SettingsFile;
use ui::content::{self, Busy, ToolId};
use ui::widgets::{ButtonId, SetupChoice, WidgetId, WidgetKind};
use ui::{Message, PageId, Tone};

/// The launch thread is done: its result waits in `AppState::finished`.
const WM_LAUNCH_DONE: u32 = WM_APP + 1;
/// A worker of a Tools row is done: its result waits in `AppState::done`.
const WM_JOB_DONE: u32 = WM_APP + 2;
// WM_APP + 3 and + 4: `ui::gfx_window::WM_SETTINGS_SAVED` and `_CLOSED`.
/// The game's process started: the window goes down.
const WM_GAME_STARTED: u32 = WM_APP + 5;
/// The game's process ended: the window comes back.
const WM_GAME_EXITED: u32 = WM_APP + 6;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// The controller poll timer (`ui::gamepad::POLL_MS`).
const PAD_TIMER: usize = 1;
/// Drives the hover and press fades while one is running.
const FADE_TIMER: usize = 2;
const WINDOW_FRAME: WINDOW_STYLE = WINDOW_STYLE(
    WS_CAPTION.0 | WS_SYSMENU.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0,
);
/// The window's class: a second launcher finds the first by it (R10).
const WINDOW_CLASS: &str = "DarpLauncherWindow";

/// The line under Play while the build is checked and the game starts.
const CHECKING: &str = "Checking build…";
/// The line under Play while the game runs.
const PLAYING: &str = "Playing — Darp will come back when the game closes";
/// The line under Play while the saves are backed up after the game.
const BACKING_UP: &str = "Backing up saves…";
/// The line under Play when Play was refused; the card shows why.
const BLOCKED: &str = "Play was blocked — see below";
/// Play refused while the saves are backed up.
const WAIT_BACKUP: &str = "Wait for the backup to finish";
/// Play refused while Clear cache works.
const WAIT_CLEAR: &str = "Wait for Clear cache to finish";
/// Closing the window while a game runs only minimises it.
const CLOSE_WHILE_PLAYING: &str = "Darp will back up your saves when the game closes.";

/// Where the game started from this launcher is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    /// No game from this launcher.
    #[default]
    Idle,
    /// Play was pressed: the build is checked, then the game started.
    Checking,
    /// The game's process runs (`AppState::running`).
    Playing,
    /// The game's process ended: the session is summed up and, after a clean
    /// exit, the saves are backed up (`Busy::backup`).
    Ending,
}

/// What closing the window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseAction {
    Exit,
    /// A game is starting or running: the window is minimised, and Darp
    /// stays to back up the saves when it closes.
    Minimise,
    /// Work that must not be cut off runs: this is said, and the window
    /// closes when it is done.
    Wait(&'static str),
}

/// What closing the window does while the launch is at `phase` and `busy`
/// work runs. Darp exits only when no game from it is starting or running,
/// and no backup or Clear cache is under way.
fn on_close(phase: Phase, busy: Busy) -> CloseAction {
    match phase {
        Phase::Checking | Phase::Playing => CloseAction::Minimise,
        _ if busy.backup => CloseAction::Wait(
            "Darp is still working (backing up your saves); it will close when that finishes.",
        ),
        _ if busy.clear => CloseAction::Wait(
            "Darp is still working (clearing the shader cache); it will close when that finishes.",
        ),
        Phase::Idle | Phase::Ending => CloseAction::Exit,
    }
}

/// Why Play does nothing now, if it does not: one game at a time, and not
/// while a backup or Clear cache runs.
fn play_refusal(phase: Phase, busy: Busy) -> Option<&'static str> {
    match phase {
        Phase::Checking => Some(CHECKING),
        Phase::Playing => Some(PLAYING),
        _ if busy.backup => Some(WAIT_BACKUP),
        _ if busy.clear => Some(WAIT_CLEAR),
        Phase::Ending => Some("The last session is still being summed up"),
        Phase::Idle => None,
    }
}

/// What the launch thread tells the window about the game's process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GameEvent {
    Started,
    Exited { clean: bool },
}

/// How a launch ended, for `WM_LAUNCH_DONE`.
enum Finished {
    /// Nothing was started: the line for under Play.
    Refused(String),
    /// The game ran (or failed to start): the Last session card.
    Played(session::Summary),
}

/// Painted when Direct2D cannot draw.
const BG_DARK: COLORREF = COLORREF(0x0018_090D); // #0D0918

/// What the window and its worker threads share. Never kept locked across a
/// call that can send the window a message.
struct AppState {
    root: PathBuf,
    layout: logic::Layout,
    gpu: Option<logic::GpuInfo>,
    game_dir: Option<PathBuf>,
    /// The game's process runs; `set_running` keeps `Model::running` the same.
    running: bool,
    /// Where the launch is.
    phase: Phase,
    /// The launch thread's result, for `WM_LAUNCH_DONE`.
    finished: Option<Finished>,
    /// The shader cache as a worker last counted it, for the System rows.
    cache: Option<logic::CacheStatus>,
    /// The Tools rows whose work runs; `backup` also while the saves are
    /// backed up after a game.
    busy: Busy,
    /// Results of finished work, for `WM_JOB_DONE`.
    done: Vec<Done>,
    brush_bg: isize,
}

static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();

/// A worker's result.
enum Done {
    /// A line for a page.
    Message(Message),
    /// The Clear cache plan to confirm.
    ClearPlan(cache_clear::ClearPlan),
}

/// Work a Tools row runs off the window's thread; one of each at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Job {
    Backup,
    Zip,
    Fsr,
    Clear,
    Update,
}

impl Job {
    fn flag(self, busy: &mut Busy) -> &mut bool {
        match self {
            Job::Backup => &mut busy.backup,
            Job::Zip => &mut busy.zip,
            Job::Fsr => &mut busy.fsr,
            Job::Clear => &mut busy.clear,
            Job::Update => &mut busy.update,
        }
    }
}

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
    /// The pressed look, faded as `hover` is.
    press: ui::focus::Hover,
    /// When the fades last moved; `None` while nothing fades.
    fade_tick: Option<Instant>,
    /// The widget the left button went down on.
    pressed: Option<WidgetId>,
    /// `TrackMouseEvent` will send `WM_MOUSELEAVE`.
    tracking_mouse: bool,
    pad: ui::gamepad::Pad,
    /// `PAD_TIMER` runs: the window is in front and no game runs
    /// (`model.running`, the game-running flag the launch sets).
    pad_polling: bool,
    /// The clock the controller's repeat times count from.
    epoch: Instant,
    /// Darp's folder and its layout, as `AppState` has them.
    root: PathBuf,
    layout: logic::Layout,
    /// `<data>\7952987A\settings.ini`, and the file as last read.
    settings_path: PathBuf,
    settings: Option<SettingsFile>,
    /// The Clear cache plan the confirmation shows.
    clear_plan: Option<cache_clear::ClearPlan>,
    /// FSR 4 is installed (`bin\fsr`).
    fsr_ready: bool,
    /// The shader cache as last counted (at start, after Clear cache and
    /// after a game; never when the window is activated).
    cache: logic::CacheStatus,
    /// The window was closed while a backup or Clear cache ran: it closes
    /// when that is done.
    close_pending: bool,
    /// What the System rows show that does not change while Darp runs.
    cpu: Option<String>,
    gpu: Option<logic::GpuInfo>,
    ram: String,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// Runs `f` on the window's `Ui` unless it is missing or already borrowed.
fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Runs `f` on the shared state, if it can be had.
fn with_state<R>(f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
    let mut state = STATE.get()?.lock().ok()?;
    Some(f(&mut state))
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
    let client = client_rect(hwnd);
    ui::pages::layout_page(ui.model.page, client, ui.dpi as f32, &ui.model)
}

/// The client area in device pixels.
fn client_rect(hwnd: HWND) -> ui::RectF {
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    ui::RectF::new(
        0.0,
        0.0,
        (rc.right - rc.left).max(0) as f32,
        (rc.bottom - rc.top).max(0) as f32,
    )
}

/// Puts the focus ring on the focused widget, or takes it away. Called
/// after anything that changes the widgets, so the ring and
/// `Focus::index` name the same one.
fn show_focus(hwnd: HWND, ui: &mut Ui) {
    let widgets = page_widgets(hwnd, ui);
    let current = ui.focus.current(&widgets);
    ui.model.focus = if ui.focus_visible { current } else { None };
}

/// Moves the focus to `id` on the page shown, and shows the ring if it
/// shows already.
fn focus_on(hwnd: HWND, ui: &mut Ui, id: WidgetId) {
    let widgets = page_widgets(hwnd, ui);
    ui.focus.set(id, &widgets);
    show_focus(hwnd, ui);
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

/// Does what a key, the controller or a click asked for.
fn perform(hwnd: HWND, action: ui::focus::Action) {
    use ui::focus::Action;
    match action {
        Action::Activate(WidgetId::Play) => launch_game(hwnd),
        Action::Activate(WidgetId::Tab(page)) => show_page(hwnd, page),
        Action::Back => {
            let (page, confirming) = with_ui(|ui| (ui.model.page, ui.model.confirm.is_some()))
                .unwrap_or((PageId::Play, false));
            if confirming && page == PageId::Tools {
                close_confirm(hwnd);
            } else if page != PageId::Play {
                show_page(hwnd, PageId::Play);
            }
        }
        Action::Activate(WidgetId::Setting(key)) => step_quick(hwnd, key, 1),
        Action::Step(WidgetId::Setting(key), step) => step_quick(hwnd, key, step),
        Action::Activate(WidgetId::Choice(choice)) => step_choice(hwnd, choice, 1),
        Action::Step(WidgetId::Choice(choice), step) => step_choice(hwnd, choice, step),
        Action::Activate(WidgetId::Tool(tool)) => run_tool(hwnd, tool),
        Action::Activate(WidgetId::Button(button)) => press_button(hwnd, button),
        Action::Activate(_) | Action::Step(..) | Action::None => {}
    }
    repaint(hwnd);
}

/// Shows `page`, with the focus on its tab. Game settings reads
/// `settings.ini` again: the F10 menu may have changed it.
fn show_page(hwnd: HWND, page: PageId) {
    with_ui(|ui| {
        ui.model.page = page;
        if page == PageId::GameSettings {
            read_settings(ui);
        }
        ui.focus.set_page(page);
        focus_on(hwnd, ui, WidgetId::Tab(page));
    });
    repaint(hwnd);
}

/// Shows `message` on its page; the Play page's is the line under Play.
fn say(hwnd: HWND, message: Option<Message>) {
    with_ui(|ui| {
        match message {
            Some(m) if m.page == PageId::Play => ui.model.status = m.text,
            other => ui.model.message = other,
        }
        show_focus(hwnd, ui);
    });
    repaint(hwnd);
}

/// Shows `text` under Play, and on the page shown when that is another.
fn tell(hwnd: HWND, text: &str, tone: Tone) {
    let page = with_ui(|ui| ui.model.page).unwrap_or(PageId::Play);
    if page != PageId::Play {
        say(hwnd, Some(Message::new(page, text, tone)));
    }
    say(hwnd, Some(Message::new(PageId::Play, text, tone)));
}

/// Reads `settings.ini` again and shows what is in it (R12). A file that is
/// there but cannot be read is said so on the page.
fn read_settings(ui: &mut Ui) {
    match SettingsFile::read(&ui.settings_path) {
        Ok(file) => {
            ui.settings = Some(file);
            ui.model.settings_missing = false;
        }
        Err(e) => {
            ui.settings = None;
            ui.model.settings_missing = e.kind() == std::io::ErrorKind::NotFound;
            if !ui.model.settings_missing {
                ui.model.message = Some(Message::new(
                    PageId::GameSettings,
                    format!("Could not read settings.ini: {e}"),
                    Tone::Bad,
                ));
            }
        }
    }
    ui.model.quick = content::quick_rows(ui.settings.as_ref(), |name| std::env::var(name).ok());
}

/// Steps a Game settings row and saves the file at once, unless a game runs
/// (`procs::guard`, asked before and right before the write); then reads
/// the file again (R12).
fn step_quick(hwnd: HWND, key: &'static str, step: i32) {
    let Some((path, held)) = with_ui(|ui| {
        let editable =
            !ui.model.settings_missing && ui.model.quick.iter().any(|r| r.key == key && r.editable);
        editable.then(|| (ui.settings_path.clone(), ui.settings.clone()))
    })
    .flatten() else {
        return;
    };
    let result = actions::step_setting(&path, held.as_ref(), key, step, procs::guard);
    with_ui(|ui| {
        ui.model.message = None;
        read_settings(ui);
        if let Some((text, tone)) = result {
            ui.model.message = Some(Message::new(PageId::GameSettings, text, tone));
        }
        show_focus(hwnd, ui);
    });
}

/// Steps a Setup ◀ ▶ row; the choice is kept for this run only.
fn step_choice(hwnd: HWND, choice: SetupChoice, step: i32) {
    with_ui(|ui| {
        let setup = &mut ui.model.setup;
        match choice {
            SetupChoice::Preset => {
                setup.preset = content::step_in(&content::Preset::ALL, setup.preset, step);
            }
            SetupChoice::Controls => {
                setup.controls = content::step_in(&content::Controls::ALL, setup.controls, step);
            }
        }
        show_focus(hwnd, ui);
    });
}

/// Runs `work` on a worker thread as `job`, unless that job runs already;
/// its result comes back with `WM_JOB_DONE`. `false`: it runs already.
fn start_job(hwnd: HWND, job: Job, work: impl FnOnce() -> Done + Send + 'static) -> bool {
    let started = with_state(|s| !std::mem::replace(job.flag(&mut s.busy), true));
    if started != Some(true) {
        return false;
    }
    refresh_tools(hwnd);
    let window = hwnd.0 as isize;
    std::thread::spawn(move || {
        let done = catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| {
            Done::Message(Message::new(
                PageId::Tools,
                "That stopped unexpectedly; nothing more was done.",
                Tone::Bad,
            ))
        });
        with_state(|s| {
            *job.flag(&mut s.busy) = false;
            s.done.push(done);
        });
        unsafe {
            let _ = PostMessageW(Some(HWND(window as _)), WM_JOB_DONE, WPARAM(0), LPARAM(0));
        }
    });
    true
}

/// The Tools rows as the busy work and FSR 4 now are.
fn refresh_tools(hwnd: HWND) {
    let busy = with_state(|s| Busy {
        game: matches!(s.phase, Phase::Checking | Phase::Playing),
        ..s.busy
    })
    .unwrap_or_default();
    with_ui(|ui| {
        ui.model.tools = content::tool_rows(ui.fsr_ready, busy);
        show_focus(hwnd, ui);
    });
}

/// Counts the shader cache and looks at `bin` again: FSR 4 and the System
/// rows. The count lists every pipeline file: at start only; later a worker
/// counts (`take_cache`).
fn refresh_status(ui: &mut Ui) {
    ui.cache = logic::CacheStatus::detect(&ui.layout.cache_dir);
    refresh_upscaler(ui);
}

/// Looks at `bin` again (FSR 4 may have been installed) and shows the
/// System rows with the cache as last counted.
fn refresh_upscaler(ui: &mut Ui) {
    let upscaler = logic::UpscalerStatus::detect(&ui.layout.bin_dir);
    ui.fsr_ready = upscaler.fsr_fg;
    ui.model.system = ui::system_rows(
        ui.cpu.clone(),
        ui.gpu.as_ref(),
        ui.ram.clone(),
        upscaler,
        ui.cache,
    );
}

/// The cache count a worker left, if any, for the System rows.
fn take_cache(ui: &mut Ui) {
    if let Some(cache) = with_state(|s| s.cache.take()).flatten() {
        ui.cache = cache;
    }
}

/// Whether a game from this launcher is starting or running.
fn game_on() -> bool {
    with_state(|s| matches!(s.phase, Phase::Checking | Phase::Playing)).unwrap_or(false)
}

/// The line under Play for the chosen game folder.
fn play_status(game_dir: Option<&Path>) -> &'static str {
    if game_dir.is_some_and(|dir| logic::game_exe_path(dir).is_file()) {
        "Ready to play"
    } else {
        "Choose the folder that contains the game executable."
    }
}

/// A Tools row was pressed.
fn run_tool(hwnd: HWND, tool: ToolId) {
    let Some((root, layout, settings_path)) =
        with_ui(|ui| (ui.root.clone(), ui.layout.clone(), ui.settings_path.clone()))
    else {
        return;
    };
    let tools = |text: &str, tone| Some(Message::new(PageId::Tools, text, tone));
    match tool {
        ToolId::BackUp => {
            // Also while the game's session ends: its own backup comes then.
            if with_state(|s| s.phase != Phase::Idle).unwrap_or(false) {
                say(
                    hwnd,
                    tools(
                        "A Darp game is running: its saves are backed up when it closes.",
                        Tone::Warn,
                    ),
                );
                return;
            }
            let (data, backups) = (layout.data_dir.clone(), layout.backups_dir.clone());
            start_job(hwnd, Job::Backup, move || {
                let (text, tone) = actions::run_backup(&data, &backups, procs::guard);
                Done::Message(Message::new(PageId::Tools, text, tone))
            });
        }
        ToolId::ViewSaves => open_in_explorer(&layout.backups_dir),
        ToolId::OpenLogs => open_in_explorer(&layout.logs_dir),
        ToolId::F11Pictures => open_in_explorer(&layout.logs_dir.join("marks")),
        ToolId::ZipLogs => start_zip(hwnd, PageId::Tools),
        ToolId::Fsr => {
            let ready = logic::UpscalerStatus::detect(&layout.bin_dir).fsr_fg;
            let fsr_dir = layout.bin_dir.join("fsr");
            let installer = root.join("tools").join("install-fsr.ps1");
            if ready || !installer.is_file() {
                open_in_explorer(&fsr_dir);
                return;
            }
            if start_job(hwnd, Job::Fsr, move || install_fsr(&installer, &fsr_dir)) {
                say(
                    hwnd,
                    tools(
                        "Downloading AMD FSR 4.0/3.1 from AMD GPUOpen (~83 MB)...",
                        Tone::Muted,
                    ),
                );
            }
        }
        ToolId::ClearCache => {
            if game_on() {
                say(hwnd, tools(CLEAR_WHILE_PLAYING, Tone::Warn));
                return;
            }
            // R21: the same root and cache folder the launch gives the game
            // (`.current_dir(root)`, `LARP_CACHE_DIR`), as they are.
            let env = std::env::var_os("LARP_PIPELINE_CACHE_DIR");
            let now = minute_now();
            let cache_dir = layout.cache_dir.clone();
            if start_job(hwnd, Job::Clear, move || {
                match actions::plan_clear(
                    &root,
                    &cache_dir,
                    &settings_path,
                    env.as_deref(),
                    &now,
                    procs::guard,
                ) {
                    Ok(plan) => Done::ClearPlan(plan),
                    Err((text, tone)) => Done::Message(Message::new(PageId::Tools, text, tone)),
                }
            }) {
                say(hwnd, tools("Measuring the shader cache...", Tone::Muted));
            }
        }
        ToolId::CheckUpdates => {
            if start_job(hwnd, Job::Update, check_updates) {
                say(
                    hwnd,
                    tools("Checking GitHub Releases for updates...", Tone::Muted),
                );
            }
        }
    }
}

/// Clear cache refused while a game from this launcher starts or runs.
const CLEAR_WHILE_PLAYING: &str = "A Darp game is running: clear the cache after it closes.";

/// Zip logs, from the Tools row or the Last session card: its lines go to
/// `page`.
fn start_zip(hwnd: HWND, page: PageId) {
    let Some((root, layout)) = with_ui(|ui| (ui.root.clone(), ui.layout.clone())) else {
        return;
    };
    let Some(runtime_exe) = logic::runtime_exe_path(&layout.bin_dir) else {
        say(
            hwnd,
            Some(Message::new(
                page,
                "Darp runtime (darp-core.exe / larp.exe) is missing from this folder.",
                Tone::Bad,
            )),
        );
        return;
    };
    if start_job(hwnd, Job::Zip, move || {
        zip_logs(&root, &layout, &runtime_exe, page)
    }) {
        say(
            hwnd,
            Some(Message::new(
                page,
                "Creating sanitized log ZIP (username stripped)...",
                Tone::Muted,
            )),
        );
    }
}

/// The local time as `plan_clear` takes it (R21).
fn minute_now() -> String {
    let t = unsafe { GetLocalTime() };
    content::minute_stamp(t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
}

/// `runtime zip-logs`, as the old Zip logs button ran it; its line goes to
/// `page`.
fn zip_logs(root: &Path, layout: &logic::Layout, runtime_exe: &Path, page: PageId) -> Done {
    let out = Command::new(runtime_exe)
        .arg("zip-logs")
        .current_dir(root)
        .env("LARP_CACHE_DIR", &layout.cache_dir)
        .env("LARP_DATA_DIR", &layout.data_dir)
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let (text, tone) = match out {
        Ok(o) if o.status.success() => {
            open_in_explorer(root);
            (
                "Sanitized log ZIP created! (Never upload .dmp files.)".to_owned(),
                Tone::Good,
            )
        }
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr);
            let first = err.lines().next().unwrap_or("zip-logs failed").trim();
            (format!("Zip Logs failed: {first}"), Tone::Bad)
        }
        Err(e) => (format!("Zip Logs failed: {e}"), Tone::Bad),
    };
    Done::Message(Message::new(page, text, tone))
}

/// `tools\install-fsr.ps1`, as the old Install FSR 4 button ran it.
fn install_fsr(installer: &Path, fsr_dir: &Path) -> Done {
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(installer)
        .args(["-FsrDir"])
        .arg(fsr_dir)
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let (text, tone) = match out {
        Ok(o) if o.status.success() => (
            "AMD FSR 4.0 / 3.1 installed & SHA-256 verified! Ready to play.".to_owned(),
            Tone::Good,
        ),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr);
            let first = err.lines().next().unwrap_or("download failed").trim();
            (format!("FSR 4 install failed: {first}"), Tone::Bad)
        }
        Err(e) => (format!("FSR 4 install failed: {e}"), Tone::Bad),
    };
    Done::Message(Message::new(PageId::Tools, text, tone))
}

/// Reads the latest release's name from GitHub, as the old Check updates
/// button did; a newer one opens the Releases page in the browser.
fn check_updates() -> Done {
    let ps_cmd = format!(
        "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; \
         (Invoke-RestMethod -Uri '{}' -Headers @{{'User-Agent'='Darp-Launcher'}}).tag_name",
        logic::RELEASES_API_URL
    );
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &ps_cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let (text, tone) = match out {
        Ok(o) if o.status.success() => {
            let tag = String::from_utf8_lossy(&o.stdout).trim().to_owned();
            if tag.is_empty() {
                ("Could not read latest release tag.".to_owned(), Tone::Warn)
            } else if tag == logic::DARP_VERSION {
                (format!("Up to date ({})!", logic::DARP_VERSION), Tone::Good)
            } else {
                open_url(logic::RELEASES_WEB_URL);
                (
                    format!(
                        "Update available: {tag} (current: {}) — opened Releases.",
                        logic::DARP_VERSION
                    ),
                    Tone::Warn,
                )
            }
        }
        _ => (
            "Update check failed (offline or GitHub unreachable).".to_owned(),
            Tone::Bad,
        ),
    };
    Done::Message(Message::new(PageId::Tools, text, tone))
}

/// A button of the Setup page or of the Clear cache confirmation.
fn press_button(hwnd: HWND, button: ButtonId) {
    match button {
        ButtonId::Browse => browse(hwnd),
        ButtonId::ChooseBackground => choose_background(hwnd),
        ButtonId::DefaultBackground => default_background(hwnd),
        ButtonId::ClearConfirm => confirm_clear(hwnd),
        ButtonId::ClearCancel => close_confirm(hwnd),
        // The Last session card's.
        ButtonId::OpenLog => open_session_log(),
        ButtonId::ZipLogs => start_zip(hwnd, PageId::Play),
        ButtonId::OpenDumpFolder => {
            if let Some(logs) = with_ui(|ui| ui.layout.logs_dir.clone()) {
                open_in_explorer(&logs);
            }
        }
        ButtonId::AllSettings => open_all_settings(hwnd),
        // The All graphics settings window's own.
        ButtonId::ResetGame | ButtonId::ResetDarp | ButtonId::GfxCancel | ButtonId::GfxSave => {}
    }
}

/// The Last session card's Open log: that session's play log, in the app
/// that opens `.log` files.
fn open_session_log() {
    let log = with_ui(|ui| ui.model.last_session.as_ref().and_then(|s| s.log.clone())).flatten();
    if let Some(log) = log.filter(|l| l.is_file()) {
        open_file(&log);
    }
}

/// Game settings' All graphics settings…: the window over this one, which
/// is disabled until it closes. It runs on this thread's message loop.
fn open_all_settings(hwnd: HWND) {
    let Some(data_dir) = with_ui(|ui| ui.layout.data_dir.clone()) else {
        return;
    };
    // Makes and shows a window, which sends this one messages: nothing is
    // borrowed here.
    if let Err(text) = ui::gfx_window::open(hwnd, &data_dir) {
        say(
            hwnd,
            Some(Message::new(PageId::GameSettings, text, Tone::Bad)),
        );
    }
}

/// The All graphics settings window saved: the Game settings rows show the
/// file again (R12).
fn settings_saved(hwnd: HWND) {
    with_ui(|ui| {
        read_settings(ui);
        show_focus(hwnd, ui);
    });
    repaint(hwnd);
}

/// The All graphics settings window closed: the focus goes back to its
/// button, with the ring when a key or the controller closed it.
fn settings_closed(hwnd: HWND, by_keys: bool) {
    with_ui(|ui| {
        if by_keys {
            ui.focus_visible = true;
        }
        focus_on(hwnd, ui, WidgetId::Button(ButtonId::AllSettings));
    });
    repaint(hwnd);
}

/// Shows the Clear cache plan for confirmation, with the focus on Cancel.
fn open_confirm(hwnd: HWND, plan: cache_clear::ClearPlan) {
    with_ui(|ui| {
        ui.model.confirm = Some(content::clear_confirm(&plan));
        ui.clear_plan = Some(plan);
        ui.model.message = None;
        if ui.model.page == PageId::Tools {
            focus_on(hwnd, ui, WidgetId::Button(ButtonId::ClearCancel));
        }
    });
}

/// Takes the confirmation away; the focus goes back to Clear cache.
fn close_confirm(hwnd: HWND) {
    with_ui(|ui| {
        ui.model.confirm = None;
        ui.clear_plan = None;
        if ui.model.page == PageId::Tools {
            focus_on(hwnd, ui, WidgetId::Tool(ToolId::ClearCache));
        }
    });
}

/// Clears as the confirmed plan says, unless a game started meanwhile
/// (`procs::guard`, asked again right before the move).
fn confirm_clear(hwnd: HWND) {
    let Some((plan, cache_dir)) =
        with_ui(|ui| Some((ui.clear_plan.clone()?, ui.layout.cache_dir.clone()))).flatten()
    else {
        return;
    };
    close_confirm(hwnd);
    if game_on() {
        say(
            hwnd,
            Some(Message::new(PageId::Tools, CLEAR_WHILE_PLAYING, Tone::Warn)),
        );
        return;
    }
    if start_job(hwnd, Job::Clear, move || {
        let (text, tone) = actions::run_clear(&plan, procs::guard);
        // Counted here, not on the window's thread (R43).
        let cache = logic::CacheStatus::detect(&cache_dir);
        with_state(|s| s.cache = Some(cache));
        Done::Message(Message::new(PageId::Tools, text, tone))
    }) {
        say(
            hwnd,
            Some(Message::new(
                PageId::Tools,
                "Clearing the shader cache...",
                Tone::Muted,
            )),
        );
    }
}

/// Setup's Browse: the game folder, written to `game-dir.txt` when it holds
/// the game.
fn browse(hwnd: HWND) {
    // The dialog runs its own message loop: nothing is borrowed or locked.
    let Some(dir) = pick_folder(hwnd) else {
        return;
    };
    let message = if logic::game_exe_path(&dir).is_file() {
        let root = with_state(|s| s.root.clone()).unwrap_or_default();
        match logic::write_game_dir(&root, &dir) {
            Ok(()) => {
                with_state(|s| s.game_dir = Some(dir.clone()));
                with_ui(|ui| {
                    ui.model.setup.game_dir = Some(dir.to_string_lossy().into_owned());
                    ui.model.status = play_status(Some(&dir)).to_owned();
                });
                Message::new(PageId::Setup, "Game folder saved.", Tone::Good)
            }
            Err(e) => Message::new(
                PageId::Setup,
                format!("Could not save the game folder: {e}"),
                Tone::Bad,
            ),
        }
    } else {
        Message::new(
            PageId::Setup,
            "Selected folder does not contain game_scarlett_master.exe.",
            Tone::Bad,
        )
    };
    say(hwnd, Some(message));
}

/// Setup's Choose…: the owner's picture, checked and copied beside
/// `game-dir.txt` (R40); their file is only read.
fn choose_background(hwnd: HWND) {
    let Some(file) = pick_picture(hwnd) else {
        return;
    };
    let Some(root) = with_ui(|ui| ui.root.clone()) else {
        return;
    };
    let message = match custom_background::install(&root, &file, custom_background::LIMITS) {
        Ok((_, image)) => {
            with_ui(|ui| {
                if let Some(renderer) = ui.renderer.as_mut() {
                    renderer.set_picture(Some(image));
                }
                ui.model.setup.background = content::BackgroundState::Custom;
            });
            Message::new(PageId::Setup, "Background picture set.", Tone::Good)
        }
        Err(text) => Message::new(PageId::Setup, text, Tone::Bad),
    };
    // The Use default button may have come or gone.
    with_ui(|ui| focus_on(hwnd, ui, WidgetId::Button(ButtonId::ChooseBackground)));
    say(hwnd, Some(message));
}

/// Setup's Use default: deletes the copy and draws the built-in picture.
fn default_background(hwnd: HWND) {
    let Some(root) = with_ui(|ui| ui.root.clone()) else {
        return;
    };
    let message = match custom_background::remove(&root) {
        Ok(()) => {
            let built_in = ui::picture::decode(ui::picture::JPEG).ok();
            with_ui(|ui| {
                if let Some(renderer) = ui.renderer.as_mut() {
                    renderer.set_picture(built_in);
                }
                ui.model.setup.background = content::BackgroundState::Default;
            });
            Message::new(PageId::Setup, "The built-in picture is back.", Tone::Good)
        }
        Err(e) => Message::new(
            PageId::Setup,
            format!("Could not delete the copied picture: {e}"),
            Tone::Bad,
        ),
    };
    // Use default is gone: the focus goes to Choose….
    with_ui(|ui| focus_on(hwnd, ui, WidgetId::Button(ButtonId::ChooseBackground)));
    say(hwnd, Some(message));
}

/// The results of finished work: shown on their page, and what they
/// changed looked at again.
fn take_done(hwnd: HWND) {
    let done = with_state(|s| std::mem::take(&mut s.done)).unwrap_or_default();
    for item in done {
        match item {
            Done::Message(message) => say(hwnd, Some(message)),
            Done::ClearPlan(plan) => open_confirm(hwnd, plan),
        }
    }
    // A refusal of Play that no longer holds gives way to the usual line.
    let ready = with_state(|s| {
        (s.phase == Phase::Idle && play_refusal(s.phase, s.busy).is_none())
            .then(|| play_status(s.game_dir.as_deref()))
    })
    .flatten();
    with_ui(|ui| {
        take_cache(ui);
        refresh_upscaler(ui);
        if let Some(ready) = ready
            && (ui.model.status == WAIT_BACKUP || ui.model.status == WAIT_CLEAR)
        {
            ui.model.status = ready.to_owned();
        }
    });
    refresh_tools(hwnd);
    repaint(hwnd);
    close_if_pending(hwnd);
}

/// Closes the window if it was asked to while work ran and nothing holds
/// it now.
fn close_if_pending(hwnd: HWND) {
    if !with_ui(|ui| ui.close_pending).unwrap_or(false) {
        return;
    }
    let action = with_state(|s| on_close(s.phase, s.busy)).unwrap_or(CloseAction::Exit);
    if action == CloseAction::Exit {
        // Sends WM_DESTROY: nothing is borrowed.
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

/// The window was closed (title bar, Alt+F4): see `on_close`.
fn close_window(hwnd: HWND) {
    let action = with_state(|s| on_close(s.phase, s.busy)).unwrap_or(CloseAction::Exit);
    match action {
        CloseAction::Exit => {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        CloseAction::Minimise => {
            tell(hwnd, CLOSE_WHILE_PLAYING, Tone::Muted);
            unsafe {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            }
        }
        CloseAction::Wait(text) => {
            with_ui(|ui| ui.close_pending = true);
            tell(hwnd, text, Tone::Warn);
        }
    }
}

/// Sets whether the game's process runs, in `AppState` and the model
/// together (R38); the controller is not read while it does, and the Tools
/// rows say so.
fn set_running(hwnd: HWND, on: bool) {
    with_state(|s| s.running = on);
    with_ui(|ui| ui.model.running = on);
    let in_front = unsafe { GetForegroundWindow() == hwnd && !IsIconic(hwnd).as_bool() };
    update_pad_polling(hwnd, in_front);
    refresh_tools(hwnd);
}

/// Brings the window back from the taskbar and to the front.
fn come_back(hwnd: HWND) {
    // Both send the window messages: nothing is borrowed.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

/// The game started: the window goes down to the taskbar.
fn game_started(hwnd: HWND) {
    with_state(|s| s.phase = Phase::Playing);
    set_running(hwnd, true);
    with_ui(|ui| ui.model.status = PLAYING.to_owned());
    repaint(hwnd);
    unsafe {
        let _ = ShowWindow(hwnd, SW_MINIMIZE);
    }
}

/// The game's process ended: the window comes back, shows settings.ini as
/// the F10 menu left it, and says when the saves are being backed up.
fn game_exited(hwnd: HWND) {
    let backing_up = with_state(|s| {
        s.phase = Phase::Ending;
        s.busy.backup
    })
    .unwrap_or(false);
    set_running(hwnd, false);
    with_ui(|ui| {
        if backing_up {
            ui.model.status = BACKING_UP.to_owned();
        }
        read_settings(ui);
        refresh_upscaler(ui);
        show_focus(hwnd, ui);
    });
    repaint(hwnd);
    come_back(hwnd);
}

/// Play started nothing: the whole reason on the card, a short line under
/// Play.
fn refuse(ui: &mut Ui, text: String) {
    ui.model.refusal = Some(text);
    ui.model.status = BLOCKED.to_owned();
}

/// The launch thread is done: the Last session card, or why nothing was
/// started; the cache as the game left it.
fn launch_done(hwnd: HWND) {
    let (finished, game_dir) = with_state(|s| {
        s.phase = Phase::Idle;
        (s.finished.take(), s.game_dir.clone())
    })
    .unwrap_or_default();
    // Normally set when the game exited; also after a launch that stopped
    // before it could say so.
    set_running(hwnd, false);
    let refused = matches!(finished, Some(Finished::Refused(_)));
    with_ui(|ui| {
        match finished {
            Some(Finished::Refused(text)) => refuse(ui, text),
            Some(Finished::Played(summary)) => {
                ui.model.last_session = Some(summary);
                ui.model.status = play_status(game_dir.as_deref()).to_owned();
            }
            None => {}
        }
        take_cache(ui);
        refresh_upscaler(ui);
        show_focus(hwnd, ui);
    });
    refresh_tools(hwnd);
    repaint(hwnd);
    if refused {
        // Closed while the build was checked: the refusal is shown.
        come_back(hwnd);
    }
    close_if_pending(hwnd);
}

/// The interactive widget at client point (`x`, `y`), in device pixels.
fn widget_at(hwnd: HWND, ui: &Ui, x: f32, y: f32) -> Option<ui::widgets::Widget> {
    page_widgets(hwnd, ui)
        .into_iter()
        .rev()
        .find(|w| w.interactive() && w.rect.contains_point(x, y))
}

/// The mouse position of a mouse message.
fn mouse_point(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16;
    (f32::from(x), f32::from(y))
}

/// Moves the hover and press fades on by the time since the last tick (at
/// once while a game runs: nothing animates then). `true` while one fades.
fn advance_fades(ui: &mut Ui) -> bool {
    let now = Instant::now();
    let elapsed = if ui.model.running {
        f32::INFINITY
    } else {
        ui.fade_tick
            .map_or(0.0, |t| now.duration_since(t).as_secs_f32() * 1000.0)
    };
    let hover = ui.hover.advance(elapsed);
    let press = ui.press.advance(elapsed);
    ui.model.hover = ui.hover.amounts();
    ui.model.pressed = ui.press.amounts();
    let fading = hover || press;
    ui.fade_tick = fading.then_some(now);
    fading
}

/// A fade started: runs `FADE_TIMER` until it ends (never while a game
/// runs: `advance_fades` ends every fade at once then).
fn start_fade(ui: &mut Ui) -> bool {
    let running = ui.fade_tick.is_some();
    let fading = advance_fades(ui);
    fading && !running
}

/// The mouse is now over `id`: its highlight fades in and the old one out,
/// over `focus::HOVER_MS`. Repaints only when that changed.
fn set_hover(hwnd: HWND, id: Option<WidgetId>) {
    let changed = with_ui(|ui| {
        if !ui.hover.set(id) {
            return None;
        }
        Some(start_fade(ui))
    })
    .flatten();
    if let Some(start) = changed {
        if start {
            unsafe { SetTimer(Some(hwnd), FADE_TIMER, ui::gamepad::POLL_MS, None) };
        }
        repaint(hwnd);
    }
}

/// The left button is down on `id` (`None`: let go): its pressed look
/// fades in, as hover does.
fn set_press(hwnd: HWND, id: Option<WidgetId>) {
    let changed = with_ui(|ui| {
        if !ui.press.set(id) {
            return None;
        }
        Some(start_fade(ui))
    })
    .flatten();
    if let Some(start) = changed {
        if start {
            unsafe { SetTimer(Some(hwnd), FADE_TIMER, ui::gamepad::POLL_MS, None) };
        }
        repaint(hwnd);
    }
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
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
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
        while let Ok(adapter) = factory
            .EnumAdapterByGpuPreference::<IDXGIAdapter1>(idx, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
        {
            idx += 1;
            if let Ok(desc) = adapter.GetDesc1()
                && (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) == 0
            {
                let end = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..end])
                    .trim()
                    .to_owned();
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
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
                .ok()?;
            dialog
                .SetTitle(w!(
                    "Select Unpacked Game Folder (containing game_scarlett_master.exe)"
                ))
                .ok()?;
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

/// The background picture to copy (R40): a PNG, JPEG or BMP file.
fn pick_picture(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)
                .ok()?;
            dialog.SetTitle(w!("Choose a background picture")).ok()?;
            let filters = [COMDLG_FILTERSPEC {
                pszName: w!("Pictures (PNG, JPEG, BMP)"),
                pszSpec: w!("*.png;*.jpg;*.jpeg;*.bmp"),
            }];
            dialog.SetFileTypes(&filters).ok()?;
            dialog.Show(Some(owner)).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            path.map(PathBuf::from)
        })();
        if com {
            CoUninitialize();
        }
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

/// Opens `file` in the app Windows has for its kind.
fn open_file(file: &Path) {
    let wide = to_wide(&file.to_string_lossy());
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

/// The runtime's command for one launch: `run <game> --execute --console
/// <preset>` from Darp's folder, with every `LARP_*` value the launcher has
/// always given the game. The child inherits the launcher's environment
/// (nothing is removed or cleared). `inherited_mfg` is the launcher's own
/// `LARP_MFG_UNLOCKER`.
fn launch_command(
    root: &Path,
    layout: &logic::Layout,
    runtime_exe: &Path,
    game_dir: &Path,
    preset: &str,
    input_mode: &str,
    inherited_mfg: Option<&OsStr>,
) -> Command {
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
    if let Some(off) = logic::mfg_unlocker_env(inherited_mfg, &layout.data_dir) {
        cmd.env("LARP_MFG_UNLOCKER", off);
    }

    let controls_ini = root.join("controls.ini");
    if controls_ini.is_file() {
        cmd.env("LARP_CONTROLS_INI", controls_ini);
    }
    cmd
}

/// Runs the game to its exit and backs the save folder up after a clean one.
/// `events` hears when its process started and when it ended (before the
/// backup). Returns the Last session card's summary.
fn run_and_back_up(
    root: &Path,
    layout: &logic::Layout,
    runtime_exe: &Path,
    game_dir: &Path,
    preset: &str,
    input_mode: &str,
    events: &dyn Fn(GameEvent),
) -> session::Summary {
    for dir in [&layout.cache_dir, &layout.data_dir, &layout.logs_dir] {
        let _ = fs::create_dir_all(dir);
    }
    logic::prune_logs_and_dumps(&layout.logs_dir);

    let log_path = layout.logs_dir.join(format!("play-{}.log", logic::timestamp_slug()));

    let mut cmd = launch_command(
        root,
        layout,
        runtime_exe,
        game_dir,
        preset,
        input_mode,
        std::env::var_os("LARP_MFG_UNLOCKER").as_deref(),
    );

    // The log is read for the summary only when the game's output went there.
    let mut logged = false;
    if let Ok(log_file) = File::create(&log_path)
        && let Ok(err_file) = log_file.try_clone()
    {
        cmd.stdout(Stdio::from(log_file)).stderr(Stdio::from(err_file));
        logged = true;
    }

    let (pid, exit, played) = session::run_child_then(&mut cmd, |_| events(GameEvent::Started));
    finish_session(
        layout,
        logged.then_some(log_path.as_path()),
        pid,
        exit,
        played,
        events,
    )
}

/// After the game's process ended: the summary at once (R23: a dump counts
/// from `played` before now), then `events` hears of the end, then the saves
/// are backed up after a clean exit (`Exit::Clean`, exit code 0).
fn finish_session(
    layout: &logic::Layout,
    log: Option<&Path>,
    pid: Option<u32>,
    exit: session::Exit,
    played: Duration,
    events: &dyn Fn(GameEvent),
) -> session::Summary {
    let clean = exit == session::Exit::Clean;
    // Nothing ran: the log is empty, and "0 errors" or Open log would mislead.
    let log = log.filter(|_| !matches!(exit, session::Exit::FailedToStart(_)));
    let mut summary =
        session::summarize(&layout.logs_dir, log, pid.unwrap_or(0), exit, played, None);
    events(GameEvent::Exited { clean });
    if clean {
        let report = logic::backup_saves(
            &layout.data_dir,
            &layout.backups_dir,
            logic::DEFAULT_KEEP_SNAPSHOTS,
        );
        summary.backup = Some(report.summary());
    }
    summary
}

/// Play: checks the build, starts the game and, while it runs, keeps out of
/// the way; the work runs on a thread of its own (`run_and_back_up`).
fn launch_game(hwnd: HWND) {
    let Some((preset, controls)) = with_ui(|ui| (ui.model.setup.preset, ui.model.setup.controls))
    else {
        return;
    };
    let status = |text: &str| {
        with_ui(|ui| ui.model.status = text.to_owned());
        repaint(hwnd);
    };
    let blocked = |text: &str| {
        with_ui(|ui| refuse(ui, text.to_owned()));
        repaint(hwnd);
    };
    let setup = {
        let mut s = STATE.get().unwrap().lock().unwrap();
        if let Some(refusal) = play_refusal(s.phase, s.busy) {
            drop(s);
            // A wait, not an error: the line under Play says it.
            status(refusal);
            return;
        }
        let Some(gd) = s.game_dir.clone() else {
            drop(s);
            blocked("Please select your unpacked game folder first.");
            return;
        };
        let game_exe = logic::game_exe_path(&gd);
        if !game_exe.is_file() {
            drop(s);
            blocked("game_scarlett_master.exe not found in selected folder.");
            return;
        }
        let Some(runtime_exe) = logic::runtime_exe_path(&s.layout.bin_dir) else {
            drop(s);
            blocked("Darp runtime (darp-core.exe / larp.exe) is missing from this folder.");
            return;
        };
        let auto_preset = s
            .gpu
            .as_ref()
            .map_or("series-s", |g| logic::recommended_preset(g.vram_mib));
        s.phase = Phase::Checking;
        (
            s.root.clone(),
            s.layout.clone(),
            runtime_exe,
            gd,
            auto_preset,
        )
    };
    let (root, layout, runtime_exe, game_dir, auto_preset) = setup;
    let preset = preset.arg(auto_preset).to_owned();
    let input_mode = controls.arg().to_owned();
    // Play after a close that waited for work: the user stays. An earlier
    // refusal gives the card back to the last session.
    with_ui(|ui| {
        ui.close_pending = false;
        ui.model.refusal = None;
        show_focus(hwnd, ui);
    });
    status(CHECKING);
    refresh_tools(hwnd);

    let main_hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        let post = |msg: u32| unsafe {
            let _ = PostMessageW(Some(HWND(main_hwnd as _)), msg, WPARAM(0), LPARAM(0));
        };
        // The backup after the game is this launch's: Back up saves and Play
        // wait for it (`Busy::backup`).
        let backing_up = std::cell::Cell::new(false);
        let events = |event: GameEvent| match event {
            GameEvent::Started => post(WM_GAME_STARTED),
            GameEvent::Exited { clean } => {
                if clean {
                    with_state(|s| s.busy.backup = true);
                    backing_up.set(true);
                }
                post(WM_GAME_EXITED);
            }
        };
        let finished = catch_unwind(AssertUnwindSafe(|| {
            // The pin is checked before anything is created or pruned for this launch.
            match logic::check_runtime_pin(&root, &runtime_exe) {
                Err(blocked) => Finished::Refused(blocked),
                Ok(()) => Finished::Played(run_and_back_up(
                    &root,
                    &layout,
                    &runtime_exe,
                    &game_dir,
                    &preset,
                    &input_mode,
                    &events,
                )),
            }
        }))
        .unwrap_or_else(|_| {
            Finished::Refused("The launch stopped unexpectedly; see the logs folder.".to_owned())
        });
        // The cache as the game left it, counted here rather than on the
        // window's thread (R43).
        let cache = logic::CacheStatus::detect(&layout.cache_dir);
        with_state(|s| {
            if backing_up.get() {
                s.busy.backup = false;
            }
            s.finished = Some(finished);
            s.cache = Some(cache);
        });
        post(WM_LAUNCH_DONE);
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            // Native title bar in the launcher palette.
            ui::dress_title_bar(hwnd);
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
            repaint(hwnd);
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
                // The widgets moved: the ring follows the focused one.
                show_focus(hwnd, ui);
            });
            repaint(hwnd);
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
                let brush = with_state(|s| s.brush_bg).unwrap_or(0);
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
                repaint(hwnd);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            // Low word: activated (not WA_INACTIVE); high word: minimised.
            let active = (wparam.0 & 0xFFFF) != 0 && (wparam.0 >> 16) & 0xFFFF == 0;
            update_pad_polling(hwnd, active);
            if (wparam.0 & 0xFFFF) != 0 {
                // Back from elsewhere: FSR 4 may have been installed, or the
                // F10 menu may have changed settings.ini.
                // The cache is not counted here (R43): that lists every
                // pipeline file.
                with_ui(|ui| {
                    refresh_upscaler(ui);
                    if ui.model.page == PageId::GameSettings {
                        read_settings(ui);
                    }
                });
                refresh_tools(hwnd);
                repaint(hwnd);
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
            if let Some(hit) = with_ui(|ui| widget_at(hwnd, ui, x, y).map(|w| w.id)) {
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
                ui.pressed = widget_at(hwnd, ui, x, y).map(|w| w.id);
                ui.pressed
            })
            .flatten();
            if hit.is_some() {
                unsafe { SetCapture(hwnd) };
                set_press(hwnd, hit);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_point(lparam);
            let (pressed, hit, u) = with_ui(|ui| {
                let u = ui::pages::unit(client_rect(hwnd), ui.dpi as f32);
                (ui.pressed.take(), widget_at(hwnd, ui, x, y), u)
            })
            .unwrap_or((None, None, 1.0));
            if pressed.is_some() {
                // Sends WM_CAPTURECHANGED, so not inside `with_ui`.
                let _ = unsafe { ReleaseCapture() };
            }
            set_press(hwnd, None);
            // A click: pressed and released on the same widget. The focus
            // moves there, without its ring.
            if let Some(widget) = hit
                && pressed == Some(widget.id)
            {
                with_ui(|ui| {
                    ui.focus_visible = false;
                    focus_on(hwnd, ui, widget.id);
                });
                // On a ◀ ▶ row the click's side steps it.
                let action = match widget.kind {
                    WidgetKind::ArrowRow { .. } => ui::focus::Action::Step(
                        widget.id,
                        ui::pages::arrow_step_at(widget.rect, u, x),
                    ),
                    _ => ui::focus::Action::Activate(widget.id),
                };
                perform(hwnd, action);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with_ui(|ui| ui.pressed = None);
            set_press(hwnd, None);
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
        WM_TIMER if wparam.0 == FADE_TIMER => {
            let fading = with_ui(advance_fades).unwrap_or(false);
            if !fading {
                let _ = unsafe { KillTimer(Some(hwnd), FADE_TIMER) };
            }
            repaint(hwnd);
            LRESULT(0)
        }
        WM_JOB_DONE => {
            take_done(hwnd);
            LRESULT(0)
        }
        ui::gfx_window::WM_SETTINGS_SAVED => {
            settings_saved(hwnd);
            LRESULT(0)
        }
        ui::gfx_window::WM_SETTINGS_CLOSED => {
            settings_closed(hwnd, wparam.0 != 0);
            LRESULT(0)
        }
        WM_GAME_STARTED => {
            game_started(hwnd);
            LRESULT(0)
        }
        WM_GAME_EXITED => {
            game_exited(hwnd);
            LRESULT(0)
        }
        WM_LAUNCH_DONE => {
            launch_done(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            close_window(hwnd);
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
    // One launcher at a time (R10): a second one shows the first and goes.
    let _instance = match instance::claim(instance::MUTEX_NAME) {
        instance::Claim::First(held) => held,
        instance::Claim::Second => {
            instance::bring_forward(WINDOW_CLASS);
            return;
        }
    };
    let root = darp_root();
    // The launcher sets LARP_CONTROLS_INI on the game only when this file exists.
    let controls_ini_exists = root.join("controls.ini").is_file();
    let layout = logic::Layout::detect(&root);
    let gpu = probe_gpu();
    let game_dir = logic::read_game_dir(&root).or_else(|| layout.default_game_dir.clone());
    let brush_bg = unsafe { CreateSolidBrush(BG_DARK) };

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

    // The owner's background picture (R40), if one was chosen and is still
    // usable; otherwise the built-in one, and a note on the Setup page.
    let mut renderer = ui::d2d::Renderer::new(picture).ok();
    let (background, background_note) = match custom_background::installed(&root) {
        None => (content::BackgroundState::Default, None),
        Some(copy) => match custom_background::check(&copy, custom_background::LIMITS) {
            Ok(image) => {
                if let Some(renderer) = renderer.as_mut() {
                    renderer.set_picture(Some(image));
                }
                (content::BackgroundState::Custom, None)
            }
            Err(_) => (
                content::BackgroundState::CustomFailed,
                Some(Message::new(
                    PageId::Setup,
                    "Your background picture could not be used, so the built-in one is shown.",
                    Tone::Warn,
                )),
            ),
        },
    };

    let model = ui::Model {
        version: logic::DARP_VERSION.to_owned(),
        notice: ui::notice_text(&switches, controls_ini_exists),
        status: play_status(game_dir.as_deref()).to_owned(),
        last_session: demo_session,
        setup: content::SetupModel {
            game_dir: game_dir.as_ref().map(|d| d.to_string_lossy().into_owned()),
            background,
            ..content::SetupModel::default()
        },
        message: background_note,
        ..ui::Model::new(PageId::Play)
    };
    let settings_path = layout.data_dir.join("7952987A").join("settings.ini");
    let system_dpi = unsafe { GetDpiForSystem() }.max(96);
    let mut window_ui = Ui {
        renderer,
        model,
        dpi: forced_dpi.unwrap_or(system_dpi),
        forced_dpi,
        icons: [None, None],
        focus: ui::focus::Focus::new(PageId::Play),
        focus_visible: false,
        hover: ui::focus::Hover::default(),
        press: ui::focus::Hover::default(),
        fade_tick: None,
        pressed: None,
        tracking_mouse: false,
        pad: ui::gamepad::Pad::default(),
        pad_polling: false,
        epoch: Instant::now(),
        root: root.clone(),
        layout: layout.clone(),
        settings_path,
        settings: None,
        clear_plan: None,
        fsr_ready: false,
        cache: logic::CacheStatus {
            pipeline_blobs: 0,
            dstorage_mb: 0,
        },
        close_pending: false,
        cpu: hardware::processor_name(),
        gpu: gpu.clone(),
        ram: hardware::memory_label(),
    };
    refresh_status(&mut window_ui);
    read_settings(&mut window_ui);
    window_ui.model.tools = content::tool_rows(window_ui.fsr_ready, Busy::default());
    UI.with(|cell| *cell.borrow_mut() = Some(window_ui));

    let _ = STATE.set(Mutex::new(AppState {
        root,
        layout,
        gpu,
        game_dir,
        running: false,
        phase: Phase::Idle,
        finished: None,
        cache: None,
        busy: Busy::default(),
        done: Vec::new(),
        brush_bg: brush_bg.0 as isize,
    }));

    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let hinst = HINSTANCE(inst.0);
        let class = to_wide(WINDOW_CLASS);
        let cls = PCWSTR(class.as_ptr());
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::ffi::OsString;
    use std::time::Duration;

    use session::Exit;

    /// An empty folder of its own for one test.
    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("darp-launcher-main-{tag}-{}", std::process::id()));
        if dir.exists() {
            fs::remove_dir_all(&dir).unwrap();
        }
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The variables a command sets, by name.
    fn envs(cmd: &Command) -> BTreeMap<String, Option<OsString>> {
        cmd.get_envs()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(OsStr::to_os_string)))
            .collect()
    }

    /// `launch_command` for a release layout at `root`.
    fn command(root: &Path, inherited_mfg: Option<&str>) -> Command {
        let layout = logic::Layout::detect(root);
        launch_command(
            root,
            &layout,
            &layout.bin_dir.join("larp.exe"),
            &root.join("game"),
            "series-x",
            "gamepad",
            inherited_mfg.map(OsStr::new),
        )
    }

    #[test]
    fn launch_env_is_unchanged() {
        let root = scratch("env");
        let layout = logic::Layout::detect(&root);
        let cmd = command(&root, Some("1"));
        let path = |p: PathBuf| Some(p.into_os_string());
        let text = |v: &str| Some(OsString::from(v));
        // `run_and_back_up` at 39c62046, value for value.
        let want: BTreeMap<String, Option<OsString>> = [
            ("LARP_CACHE_DIR", path(layout.cache_dir.clone())),
            ("LARP_DATA_DIR", path(layout.data_dir.clone())),
            ("LARP_DLSS_PATH", path(layout.bin_dir.join("dlss"))),
            ("LARP_FSR_PATH", path(layout.bin_dir.join("fsr"))),
            (
                "LARP_SHADER_REPLACE",
                path(layout.bin_dir.join("shader-replace")),
            ),
            ("LARP_CONTROLS", text("gamepad")),
            ("LARP_NO_MODS", text("1")),
            ("LARP_DISPLAY_MODE", text("borderless")),
            ("LARP_PIPELINE_WAIT_MS", text("8")),
            ("LARP_LOG", text("info")),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        assert_eq!(envs(&cmd), want);
        // Nothing removed: no `env_remove` (a `None` value) ...
        assert!(cmd.get_envs().all(|(_, v)| v.is_some()));
        // ... and the program, arguments and folder as before.
        assert_eq!(
            cmd.get_program(),
            layout.bin_dir.join("larp.exe").as_os_str()
        );
        let game_exe = logic::game_exe_path(&root.join("game"));
        let args: Vec<&OsStr> = cmd.get_args().collect();
        assert_eq!(
            args,
            [
                OsStr::new("run"),
                game_exe.as_os_str(),
                OsStr::new("--execute"),
                OsStr::new("--console"),
                OsStr::new("series-x"),
            ]
        );
        assert_eq!(cmd.get_current_dir(), Some(root.as_path()));

        // LARP_MFG_UNLOCKER per `mfg_unlocker_env`: "0" unless the user set
        // it (not blank) or the F10 menu's option is on.
        let mfg = |inherited: Option<&str>| {
            envs(&command(&root, inherited))
                .get("LARP_MFG_UNLOCKER")
                .cloned()
        };
        assert_eq!(mfg(None), Some(text("0")));
        assert_eq!(mfg(Some("  ")), Some(text("0")));
        assert_eq!(mfg(Some("1")), None);
        assert_eq!(mfg(Some("0")), None);
        let title = layout.data_dir.join("7952987A");
        fs::create_dir_all(&title).unwrap();
        fs::write(title.join("menu_style.ini"), "mfg_unlocker = 1\n").unwrap();
        assert_eq!(mfg(None), None);

        // LARP_CONTROLS_INI only with `<root>\controls.ini`.
        assert_eq!(envs(&command(&root, None)).get("LARP_CONTROLS_INI"), None);
        fs::write(root.join("controls.ini"), "").unwrap();
        assert_eq!(
            envs(&command(&root, None)).get("LARP_CONTROLS_INI"),
            Some(&path(root.join("controls.ini")))
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn set_by_launcher_is_what_launch_command_always_sets() {
        let root = scratch("always");
        let mut always: Option<BTreeSet<String>> = None;
        let mut any = BTreeSet::new();
        for inherited in [None, Some("1")] {
            for controls_ini in [false, true] {
                let ini = root.join("controls.ini");
                if controls_ini {
                    fs::write(&ini, "").unwrap();
                } else {
                    let _ = fs::remove_file(&ini);
                }
                let names: BTreeSet<String> =
                    envs(&command(&root, inherited)).into_keys().collect();
                any.extend(names.iter().cloned());
                always = Some(match always {
                    None => names,
                    Some(a) => a.intersection(&names).cloned().collect(),
                });
            }
        }
        let listed: BTreeSet<String> = ui::SET_BY_LAUNCHER.iter().map(|s| s.to_string()).collect();
        assert_eq!(listed.len(), ui::SET_BY_LAUNCHER.len(), "no name twice");
        assert_eq!(always.unwrap(), listed);
        // The two it sets only sometimes, which the notice treats on their own.
        let sometimes: Vec<&String> = any.difference(&listed).collect();
        assert_eq!(sometimes, ["LARP_CONTROLS_INI", "LARP_MFG_UNLOCKER"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_refused_launch_says_so_briefly_under_play() {
        assert_eq!(BLOCKED, "Play was blocked — see below");
    }

    #[test]
    fn window_messages_are_distinct() {
        let ids = [
            WM_LAUNCH_DONE,
            WM_JOB_DONE,
            ui::gfx_window::WM_SETTINGS_SAVED,
            ui::gfx_window::WM_SETTINGS_CLOSED,
            WM_GAME_STARTED,
            WM_GAME_EXITED,
        ];
        let set: BTreeSet<u32> = ids.into_iter().collect();
        assert_eq!(set.len(), ids.len(), "{ids:?}");
    }

    #[test]
    fn close_while_running_does_not_exit() {
        let idle = Busy::default();
        // The game is starting or running: the window goes down, Darp stays.
        assert_eq!(on_close(Phase::Playing, idle), CloseAction::Minimise);
        assert_eq!(on_close(Phase::Checking, idle), CloseAction::Minimise);
        let clear = Busy {
            clear: true,
            ..idle
        };
        assert_eq!(on_close(Phase::Playing, clear), CloseAction::Minimise);
        // A backup or Clear cache runs: Darp waits for it, then closes.
        let backup = Busy {
            backup: true,
            ..idle
        };
        for phase in [Phase::Idle, Phase::Ending] {
            assert_eq!(
                on_close(phase, backup),
                CloseAction::Wait(
                    "Darp is still working (backing up your saves); it will close when that finishes."
                )
            );
        }
        assert_eq!(
            on_close(Phase::Idle, clear),
            CloseAction::Wait(
                "Darp is still working (clearing the shader cache); it will close when that finishes."
            )
        );
        // Nothing to wait for: it closes. A game that ended badly has no backup.
        assert_eq!(on_close(Phase::Idle, idle), CloseAction::Exit);
        assert_eq!(on_close(Phase::Ending, idle), CloseAction::Exit);
        let other = Busy {
            zip: true,
            fsr: true,
            update: true,
            ..idle
        };
        assert_eq!(on_close(Phase::Idle, other), CloseAction::Exit);
    }

    #[test]
    fn play_waits_for_a_backup_or_clear_cache() {
        let idle = Busy::default();
        assert_eq!(play_refusal(Phase::Idle, idle), None);
        let backup = Busy {
            backup: true,
            ..idle
        };
        let clear = Busy {
            clear: true,
            ..idle
        };
        assert_eq!(
            play_refusal(Phase::Idle, backup),
            Some("Wait for the backup to finish")
        );
        assert_eq!(
            play_refusal(Phase::Ending, backup),
            Some("Wait for the backup to finish")
        );
        assert_eq!(
            play_refusal(Phase::Idle, clear),
            Some("Wait for Clear cache to finish")
        );
        // One game at a time.
        assert_eq!(play_refusal(Phase::Checking, idle), Some("Checking build…"));
        assert_eq!(
            play_refusal(Phase::Playing, idle),
            Some("Playing — Darp will come back when the game closes")
        );
        assert!(play_refusal(Phase::Ending, idle).is_some());
        // Other work does not hold Play back.
        let other = Busy {
            zip: true,
            fsr: true,
            update: true,
            ..idle
        };
        assert_eq!(play_refusal(Phase::Idle, other), None);
    }

    /// A release layout at `root` with one save file.
    fn with_saves(root: &Path) -> logic::Layout {
        let layout = logic::Layout::detect(root);
        let saves = layout.data_dir.join("7952987A").join("saves");
        fs::create_dir_all(&saves).unwrap();
        fs::write(saves.join("slot0.sav"), b"save").unwrap();
        layout
    }

    #[test]
    fn saves_are_backed_up_after_a_clean_exit_only() {
        let root = scratch("finish");
        let layout = with_saves(&root);
        let log = layout.logs_dir.join("play-1.log");
        fs::create_dir_all(&layout.logs_dir).unwrap();
        fs::write(&log, "2026 ERROR a\n2026  INFO b\n").unwrap();
        let events = RefCell::new(Vec::new());
        let tell = |e: GameEvent| events.borrow_mut().push(e);

        let s = finish_session(
            &layout,
            Some(&log),
            Some(4242),
            Exit::Clean,
            Duration::from_secs(90),
            &tell,
        );
        assert_eq!(s.exit, Exit::Clean);
        assert_eq!((s.errors, s.log.as_deref()), (Some(1), Some(log.as_path())));
        assert_eq!(s.played, Duration::from_secs(90));
        let backup = s.backup.expect("a backup line");
        assert!(backup.starts_with("Saves backed up to "), "{backup}");
        assert_eq!(logic::completed_snapshots(&layout.backups_dir).len(), 1);
        assert_eq!(*events.borrow(), [GameEvent::Exited { clean: true }]);

        for exit in [Exit::Code(3), Exit::FailedToStart("nope".into())] {
            events.borrow_mut().clear();
            let s = finish_session(
                &layout,
                Some(&log),
                Some(4242),
                exit.clone(),
                Duration::from_secs(1),
                &tell,
            );
            let failed = matches!(exit, Exit::FailedToStart(_));
            assert_eq!((s.exit, s.backup), (exit, None));
            assert_eq!(*events.borrow(), [GameEvent::Exited { clean: false }]);
            // Nothing ran: its empty log is not read, so no "0 errors".
            if failed {
                assert_eq!((s.log, s.errors), (None, None));
            }
        }
        // No other backup was made.
        assert_eq!(logic::completed_snapshots(&layout.backups_dir).len(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    /// `where.exe` refuses the launch's arguments with an error and exit code 2.
    fn where_exe() -> PathBuf {
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        PathBuf::from(windows).join("System32").join("where.exe")
    }

    #[test]
    fn run_and_back_up_starts_the_runtime_and_reads_its_log() {
        let root = scratch("run");
        let layout = with_saves(&root);
        let events = RefCell::new(Vec::new());
        let tell = |e: GameEvent| events.borrow_mut().push(e);
        let s = run_and_back_up(
            &root,
            &layout,
            &where_exe(),
            &root.join("game"),
            "series-s",
            "auto",
            &tell,
        );
        assert_eq!(s.exit, Exit::Code(2));
        assert_eq!(
            *events.borrow(),
            [GameEvent::Started, GameEvent::Exited { clean: false }]
        );
        // The play log holds what the child wrote.
        let log = s.log.expect("the play log");
        assert!(log.starts_with(&layout.logs_dir), "{log:?}");
        assert!(fs::metadata(&log).unwrap().len() > 0);
        assert_eq!(s.errors, Some(0));
        for dir in [&layout.cache_dir, &layout.data_dir, &layout.logs_dir] {
            assert!(dir.is_dir(), "{dir:?}");
        }
        // A bad exit: no backup.
        assert_eq!(s.backup, None);
        assert!(logic::completed_snapshots(&layout.backups_dir).is_empty());

        // A runtime that does not start: no Started, and the reason.
        events.borrow_mut().clear();
        let s = run_and_back_up(
            &root,
            &layout,
            &root.join("missing.exe"),
            &root.join("game"),
            "series-s",
            "auto",
            &tell,
        );
        assert!(matches!(s.exit, Exit::FailedToStart(_)), "{:?}", s.exit);
        assert_eq!((s.log, s.errors), (None, None));
        assert_eq!(*events.borrow(), [GameEvent::Exited { clean: false }]);
        fs::remove_dir_all(&root).unwrap();
    }
}
