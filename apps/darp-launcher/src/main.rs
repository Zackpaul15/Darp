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
#[allow(
    dead_code,
    reason = "run_and_back_up and the Last session card of later tasks use it"
)]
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
use std::time::Instant;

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
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyIcon, DispatchMessageW, GetClientRect,
    GetForegroundWindow, GetMessageW, HICON, ICON_BIG, ICON_SMALL, IDC_ARROW, IMAGE_ICON, IsIconic,
    KillTimer, LR_DEFAULTCOLOR, LoadCursorW, LoadImageW, MINMAXINFO, MSG, PostMessageW,
    PostQuitMessage, RegisterClassExW, SIZE_MINIMIZED, SM_CXICON, SM_CXSMICON, SM_CYICON,
    SM_CYSMICON, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SYSTEM_METRICS_INDEX,
    SendMessageW, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, WINDOW_STYLE, WM_ACTIVATE,
    WM_APP, WM_CAPTURECHANGED, WM_CREATE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETICON,
    WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU,
    WS_THICKFRAME,
};
use windows::core::{PCWSTR, w};

use settings_file::SettingsFile;
use ui::content::{self, Busy, ToolId};
use ui::widgets::{ButtonId, SetupChoice, WidgetId, WidgetKind};
use ui::{Message, PageId, Tone};

/// The launch thread is done (Task 13 wires Play).
const WM_LAUNCH_DONE: u32 = WM_APP + 1;
/// A worker of a Tools row is done: its result waits in `AppState::done`.
const WM_JOB_DONE: u32 = WM_APP + 2;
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

/// Painted when Direct2D cannot draw.
const BG_DARK: COLORREF = COLORREF(0x0018_090D); // #0D0918

/// What the window and its worker threads share. Never kept locked across a
/// call that can send the window a message.
struct AppState {
    root: PathBuf,
    layout: logic::Layout,
    gpu: Option<logic::GpuInfo>,
    game_dir: Option<PathBuf>,
    running: bool,
    last_status: String,
    /// The Tools rows whose work runs.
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

/// Does what a key, the controller or a click asked for. Play and the Last
/// session card's buttons do nothing yet: Task 13 wires them.
fn perform(hwnd: HWND, action: ui::focus::Action) {
    use ui::focus::Action;
    match action {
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

/// Shows `message` on its page.
fn say(hwnd: HWND, message: Option<Message>) {
    with_ui(|ui| {
        ui.model.message = message;
        show_focus(hwnd, ui);
    });
    repaint(hwnd);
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
        game: s.running,
        ..s.busy
    })
    .unwrap_or_default();
    with_ui(|ui| {
        ui.model.tools = content::tool_rows(ui.fsr_ready, busy);
        show_focus(hwnd, ui);
    });
}

/// Looks at `bin` and the cache again: FSR 4 and the System rows.
fn refresh_status(ui: &mut Ui) {
    let upscaler = logic::UpscalerStatus::detect(&ui.layout.bin_dir);
    let cache = logic::CacheStatus::detect(&ui.layout.cache_dir);
    ui.fsr_ready = upscaler.fsr_fg;
    ui.model.system = ui::system_rows(
        ui.cpu.clone(),
        ui.gpu.as_ref(),
        ui.ram.clone(),
        upscaler,
        cache,
    );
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
            if with_state(|s| s.running).unwrap_or(false) {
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
        ToolId::ZipLogs => {
            let Some(runtime_exe) = logic::runtime_exe_path(&layout.bin_dir) else {
                say(
                    hwnd,
                    tools(
                        "Darp runtime (darp-core.exe / larp.exe) is missing from this folder.",
                        Tone::Bad,
                    ),
                );
                return;
            };
            if start_job(hwnd, Job::Zip, move || {
                zip_logs(&root, &layout, &runtime_exe)
            }) {
                say(
                    hwnd,
                    tools(
                        "Creating sanitized log ZIP (username stripped)...",
                        Tone::Muted,
                    ),
                );
            }
        }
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

/// The local time as `plan_clear` takes it (R21).
fn minute_now() -> String {
    let t = unsafe { GetLocalTime() };
    content::minute_stamp(t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
}

/// `runtime zip-logs`, as the old Zip logs button ran it.
fn zip_logs(root: &Path, layout: &logic::Layout, runtime_exe: &Path) -> Done {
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
    Done::Message(Message::new(PageId::Tools, text, tone))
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
        // The Last session card's: Task 13.
        ButtonId::OpenLog | ButtonId::ZipLogs => {}
        ButtonId::AllSettings => open_all_settings(hwnd),
        // The All graphics settings window's own.
        ButtonId::ResetGame | ButtonId::ResetDarp | ButtonId::GfxCancel | ButtonId::GfxSave => {}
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
    let Some(plan) = with_ui(|ui| ui.clear_plan.clone()).flatten() else {
        return;
    };
    close_confirm(hwnd);
    if start_job(hwnd, Job::Clear, move || {
        let (text, tone) = actions::run_clear(&plan, procs::guard);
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
    with_ui(refresh_status);
    refresh_tools(hwnd);
    repaint(hwnd);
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
    let Some((preset, controls)) = with_ui(|ui| (ui.model.setup.preset, ui.model.setup.controls))
    else {
        return;
    };
    let status = |text: &str| {
        with_ui(|ui| ui.model.status = text.to_owned());
        repaint(hwnd);
    };
    let setup = {
        let mut s = STATE.get().unwrap().lock().unwrap();
        if s.running {
            return;
        }
        let Some(gd) = s.game_dir.clone() else {
            drop(s);
            status("Please select your unpacked game folder first.");
            return;
        };
        let game_exe = logic::game_exe_path(&gd);
        if !game_exe.is_file() {
            drop(s);
            status("game_scarlett_master.exe not found in selected folder.");
            return;
        }
        let Some(runtime_exe) = logic::runtime_exe_path(&s.layout.bin_dir) else {
            drop(s);
            status("Darp runtime (darp-core.exe / larp.exe) is missing from this folder.");
            return;
        };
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
            auto_preset,
        )
    };
    let (root, layout, runtime_exe, game_dir, auto_preset) = setup;
    let preset = preset.arg(auto_preset).to_owned();
    let input_mode = controls.arg().to_owned();
    status(&format!("Running Darp ({preset})..."));

    let main_hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        // The pin is checked before anything is created or pruned for this launch.
        let msg = match logic::check_runtime_pin(&root, &runtime_exe) {
            Err(blocked) => blocked,
            Ok(()) => run_and_back_up(
                &root,
                &layout,
                &runtime_exe,
                &game_dir,
                &preset,
                &input_mode,
            ),
        };

        if let Ok(mut s) = STATE.get().unwrap().lock() {
            s.running = false;
            s.last_status = msg;
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(main_hwnd as _)),
                WM_LAUNCH_DONE,
                WPARAM(0),
                LPARAM(0),
            );
        }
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
                with_ui(|ui| {
                    refresh_status(ui);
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
        WM_LAUNCH_DONE => {
            let text = with_state(|s| s.last_status.clone()).unwrap_or_default();
            with_ui(|ui| ui.model.status = text);
            refresh_tools(hwnd);
            repaint(hwnd);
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
        last_status: String::new(),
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
