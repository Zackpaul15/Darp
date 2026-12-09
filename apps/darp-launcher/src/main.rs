#![windows_subsystem = "windows"]

mod logic;

use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    IDXGIAdapter1, IDXGIFactory6,
};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, FW_BOLD,
    FW_NORMAL, HBRUSH, HDC, HFONT, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CW_USEDEFAULT,
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, IDC_ARROW, LoadCursorW, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOW, SendMessageW, SetWindowTextW, ShowWindow,
    TranslateMessage, WM_ACTIVATE, WM_APP, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_SETFONT,
    WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_MINIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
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

const WM_LAUNCH_DONE: u32 = WM_APP + 1;
const WM_FSR_DONE: u32 = WM_APP + 2;
const WM_UTIL_DONE: u32 = WM_APP + 3;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// Dark palette (BGR COLORREF)
const BG_DARK: COLORREF = COLORREF(0x0020_1916); // #161920
const FIELD_DARK: COLORREF = COLORREF(0x0030_2622); // #222630
const TEXT_LIGHT: COLORREF = COLORREF(0x00F4_F0EC);
const TEXT_MUTED: COLORREF = COLORREF(0x00B8_A89E);

struct AppState {
    root: PathBuf,
    layout: logic::Layout,
    gpu: Option<logic::GpuInfo>,
    game_dir: Option<PathBuf>,
    running: bool,
    installing_fsr: bool,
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
    hwnd_cache_lbl: isize,
    brush_bg: isize,
    brush_field: isize,
    font_title: isize,
    font_ui: isize,
}

static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();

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
        let larp_exe = s.layout.bin_dir.join("larp.exe");
        if !larp_exe.is_file() {
            drop(s);
            set_text(hwnd_status, "larp.exe is missing from this Darp folder.");
            return;
        }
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
            gd,
            hwnd_preset,
            hwnd_input,
            auto_preset,
            HWND(s.hwnd_play as _),
            hwnd_status,
        )
    };
    let (root, layout, game_dir, hwnd_preset, hwnd_input, auto_preset, hwnd_play, hwnd_status) = setup;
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
        for dir in [&layout.cache_dir, &layout.data_dir, &layout.logs_dir] {
            let _ = fs::create_dir_all(dir);
        }
        logic::prune_logs_and_dumps(&layout.logs_dir);

        let log_path = layout.logs_dir.join(format!("play-{}.log", logic::timestamp_slug()));
        let larp_exe = layout.bin_dir.join("larp.exe");
        let game_exe = logic::game_exe_path(&game_dir);

        let mut cmd = Command::new(&larp_exe);
        cmd.args(["run"])
            .arg(&game_exe)
            .args(["--execute", "--console", &preset])
            .current_dir(&root)
            .env("LARP_CACHE_DIR", &layout.cache_dir)
            .env("LARP_DATA_DIR", &layout.data_dir)
            .env("LARP_DLSS_PATH", layout.bin_dir.join("dlss"))
            .env("LARP_FSR_PATH", layout.bin_dir.join("fsr"))
            .env("LARP_SHADER_REPLACE", layout.bin_dir.join("shader-replace"))
            .env("LARP_CONTROLS", &input_mode)
            .env("LARP_NO_MODS", "1")
            .env("LARP_DISPLAY_MODE", "borderless")
            .env("LARP_PIPELINE_WAIT_MS", "8")
            .env("LARP_LOG", "info")
            .creation_flags(CREATE_NO_WINDOW);

        let controls_ini = root.join("controls.ini");
        if controls_ini.is_file() {
            cmd.env("LARP_CONTROLS_INI", controls_ini);
        }

        if let Ok(log_file) = File::create(&log_path)
            && let Ok(err_file) = log_file.try_clone()
        {
            cmd.stdout(Stdio::from(log_file)).stderr(Stdio::from(err_file));
        }

        let msg = match cmd.status() {
            Ok(status) => {
                let code = status.code().unwrap_or(-1);
                if code == 0 {
                    match logic::backup_save_folder(&layout.data_dir, &layout.backups_dir, logic::DEFAULT_KEEP_SNAPSHOTS) {
                        Ok(Some(_)) => "Exited cleanly (0) — Save folder backed up!".to_owned(),
                        Ok(None) => "Exited cleanly (0).".to_owned(),
                        Err(e) => format!("Exited cleanly (0) — Backup warning: {e}"),
                    }
                } else {
                    format!("Exited with code {code} — click Open Logs to inspect.")
                }
            }
            Err(e) => format!("Failed to launch larp.exe: {e}"),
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
                let dark: i32 = 1;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    &dark as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                );

                let font_title = CreateFontW(
                    -22, 0, 0, 0, FW_BOLD.0 as i32, 0, 0, 0,
                    FONT_CHARSET(0), FONT_OUTPUT_PRECISION(0), FONT_CLIP_PRECISION(0), FONT_QUALITY(5),
                    0, w!("Segoe UI"),
                );
                let font_ui = CreateFontW(
                    -14, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0,
                    FONT_CHARSET(0), FONT_OUTPUT_PRECISION(0), FONT_CLIP_PRECISION(0), FONT_QUALITY(5),
                    0, w!("Segoe UI"),
                );

                let inst = GetModuleHandleW(None).unwrap_or_default();
                let hinst = HINSTANCE(inst.0);

                let make = |cls: PCWSTR, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, id: isize| -> HWND {
                    let wt = to_wide(text);
                    let child = CreateWindowExW(
                        Default::default(),
                        cls,
                        PCWSTR(wt.as_ptr()),
                        windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style),
                        x, y, w, h,
                        Some(hwnd),
                        Some(windows::Win32::UI::WindowsAndMessaging::HMENU(id as _)),
                        Some(hinst),
                        None,
                    )
                    .unwrap_or_default();
                    set_font(child, font_ui);
                    child
                };

                let title = make(w!("STATIC"), "DARP", (WS_CHILD | WS_VISIBLE).0, 20, 14, 200, 28, 0);
                set_font(title, font_title);
                let _sub = make(
                    w!("STATIC"),
                    "AMD-Focused D3D12 Compatibility Layer (Async Compute FSR FG + Present Queue)",
                    (WS_CHILD | WS_VISIBLE).0,
                    20, 44, 520, 20, 0,
                );

                let (gpu_line, fsr_line, cache_line, game_text, auto_preset) = {
                    let s = STATE.get().unwrap().lock().unwrap();
                    let gpu_line = match &s.gpu {
                        Some(g) => format!(
                            "GPU: {} ({:.1} GiB VRAM)  |  Auto Preset: {}",
                            g.name,
                            g.vram_mib as f64 / 1024.0,
                            logic::recommended_preset(g.vram_mib)
                        ),
                        None => "GPU: Not detected  |  Auto Preset: series-s".to_owned(),
                    };
                    let fsr_line = format!("Upscaler: {}", logic::UpscalerStatus::detect(&s.layout.bin_dir).summary());
                    let cache_line = format!("Cache: {}", logic::CacheStatus::detect(&s.layout.cache_dir).summary());
                    let game_text = s
                        .game_dir
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let auto_preset = s
                        .gpu
                        .as_ref()
                        .map_or("series-s", |g| logic::recommended_preset(g.vram_mib))
                        .to_owned();
                    (gpu_line, fsr_line, cache_line, game_text, auto_preset)
                };

                let _gpu_lbl = make(w!("STATIC"), &gpu_line, (WS_CHILD | WS_VISIBLE).0, 20, 74, 520, 20, 0);
                let hwnd_fsr_lbl = make(w!("STATIC"), &fsr_line, (WS_CHILD | WS_VISIBLE).0, 20, 96, 520, 20, ID_FSR_LBL);
                let hwnd_cache_lbl = make(w!("STATIC"), &cache_line, (WS_CHILD | WS_VISIBLE).0, 20, 118, 520, 20, ID_CACHE_LBL);

                let _gd_lbl = make(w!("STATIC"), "Game Folder (contains game_scarlett_master.exe):", (WS_CHILD | WS_VISIBLE).0, 20, 148, 400, 20, 0);
                let hwnd_game = make(
                    w!("EDIT"),
                    &game_text,
                    (WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP).0 | 0x0800, // ES_READONLY
                    20, 170, 420, 26, ID_GAME_EDIT,
                );
                let _browse = make(
                    w!("BUTTON"),
                    "Browse...",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_PUSHBUTTON as u32,
                    448, 169, 92, 28, ID_BROWSE_BTN,
                );

                let _p_lbl = make(w!("STATIC"), "Console Preset:", (WS_CHILD | WS_VISIBLE).0, 20, 210, 120, 20, 0);
                let hwnd_preset = make(
                    w!("COMBOBOX"),
                    "",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | CBS_DROPDOWNLIST as u32,
                    20, 232, 248, 120, ID_PRESET_COMBO,
                );
                add_combo_item(hwnd_preset, &format!("Auto ({auto_preset})"));
                add_combo_item(hwnd_preset, "Series X (16 GB+ VRAM)");
                add_combo_item(hwnd_preset, "Series S (8-12 GB VRAM)");
                SendMessageW(hwnd_preset, CB_SETCURSEL, Some(WPARAM(0)), None);

                let _i_lbl = make(w!("STATIC"), "Controls:", (WS_CHILD | WS_VISIBLE).0, 290, 210, 120, 20, 0);
                let hwnd_input = make(
                    w!("COMBOBOX"),
                    "",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | CBS_DROPDOWNLIST as u32,
                    290, 232, 250, 120, ID_INPUT_COMBO,
                );
                add_combo_item(hwnd_input, "Auto (KBM + Gamepad)");
                add_combo_item(hwnd_input, "Keyboard & Mouse");
                add_combo_item(hwnd_input, "Gamepad Only");
                SendMessageW(hwnd_input, CB_SETCURSEL, Some(WPARAM(0)), None);

                let hwnd_play = make(
                    w!("BUTTON"),
                    "PLAY DARP",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_DEFPUSHBUTTON as u32,
                    20, 278, 520, 40, ID_PLAY_BTN,
                );
                set_font(hwnd_play, font_title);

                let _bak = make(
                    w!("BUTTON"),
                    "Backup Saves",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_PUSHBUTTON as u32,
                    20, 330, 166, 30, ID_BACKUP_BTN,
                );
                let _logs = make(
                    w!("BUTTON"),
                    "Open Logs",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_PUSHBUTTON as u32,
                    197, 330, 166, 30, ID_LOGS_BTN,
                );
                let fsr_btn_text = {
                    let s = STATE.get().unwrap().lock().unwrap();
                    if logic::UpscalerStatus::detect(&s.layout.bin_dir).fsr_fg {
                        "Open FSR Folder"
                    } else {
                        "Install FSR 4"
                    }
                };
                let hwnd_fsr_btn = make(
                    w!("BUTTON"),
                    fsr_btn_text,
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_PUSHBUTTON as u32,
                    374, 330, 166, 30, ID_FSR_BTN,
                );

                let hwnd_zip_btn = make(
                    w!("BUTTON"),
                    "Zip Logs (Bug Report)",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_PUSHBUTTON as u32,
                    20, 368, 255, 28, ID_ZIP_BTN,
                );
                let hwnd_update_btn = make(
                    w!("BUTTON"),
                    &format!("Check Updates ({})", logic::DARP_VERSION),
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_PUSHBUTTON as u32,
                    285, 368, 255, 28, ID_UPDATE_BTN,
                );

                let hwnd_status = make(
                    w!("STATIC"),
                    "Ready. Saves are backed up automatically on clean exit.",
                    (WS_CHILD | WS_VISIBLE).0,
                    20, 408, 520, 22, ID_STATUS_LBL,
                );

                let mut s = STATE.get().unwrap().lock().unwrap();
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
                s.hwnd_cache_lbl = hwnd_cache_lbl.0 as isize;
                s.font_title = font_title.0 as isize;
                s.font_ui = font_ui.0 as isize;
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as _);
            let s = STATE.get().unwrap().lock().unwrap();
            let ctrl = lparam.0;
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(
                    hdc,
                    if ctrl == s.hwnd_status || ctrl == s.hwnd_fsr_lbl || ctrl == s.hwnd_cache_lbl {
                        TEXT_MUTED
                    } else {
                        TEXT_LIGHT
                    },
                );
                SetBkColor(hdc, BG_DARK);
            }
            LRESULT(s.brush_bg)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as _);
            let s = STATE.get().unwrap().lock().unwrap();
            unsafe {
                SetTextColor(hdc, TEXT_LIGHT);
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
                ID_PLAY_BTN => launch_game(hwnd),
                ID_BACKUP_BTN => {
                    let (layout, hwnd_status) = {
                        let s = STATE.get().unwrap().lock().unwrap();
                        (s.layout.clone(), HWND(s.hwnd_status as _))
                    };
                    match logic::backup_save_folder(&layout.data_dir, &layout.backups_dir, logic::DEFAULT_KEEP_SNAPSHOTS) {
                        Ok(Some(p)) => set_text(hwnd_status, &format!("Backed up saves to {}", p.display())),
                        Ok(None) => set_text(hwnd_status, "No saves found yet in data\\7952987A\\saves."),
                        Err(e) => set_text(hwnd_status, &format!("Backup failed: {e}")),
                    }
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
                    let larp_exe = layout.bin_dir.join("larp.exe");
                    if !larp_exe.is_file() {
                        set_text(hwnd_status, "larp.exe is missing from this Darp folder.");
                        return LRESULT(0);
                    }
                    unsafe {
                        let _ = EnableWindow(hwnd_zip_btn, false);
                    }
                    set_text(hwnd_status, "Creating sanitized log ZIP (username stripped)...");
                    let main_hwnd = hwnd.0 as isize;
                    std::thread::spawn(move || {
                        let out = Command::new(&larp_exe)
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
            if (wparam.0 & 0xFFFF) != 0 {
                // Release `STATE` lock BEFORE calling `set_text`: `SetWindowTextW`
                // synchronously sends `WM_CTLCOLORSTATIC`, which locks `STATE`.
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
                    let summary = format!("Upscaler: {}", status.summary());
                    set_text(hwnd_fsr_lbl, &summary);
                    if hwnd_fsr_btn != 0 {
                        set_text(
                            HWND(hwnd_fsr_btn as _),
                            if status.fsr_fg { "Open FSR Folder" } else { "Install FSR 4" },
                        );
                    }
                }
            }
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
            unsafe {
                let _ = EnableWindow(hwnd_fsr_btn, true);
            }
            set_text(hwnd_fsr_btn, if status.fsr_fg { "Open FSR Folder" } else { "Install FSR 4" });
            set_text(hwnd_fsr_lbl, &format!("Upscaler: {}", status.summary()));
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
    let root = darp_root();
    let layout = logic::Layout::detect(&root);
    let gpu = probe_gpu();
    let game_dir = logic::read_game_dir(&root).or_else(|| layout.default_game_dir.clone());
    let brush_bg = unsafe { CreateSolidBrush(BG_DARK) };
    let brush_field = unsafe { CreateSolidBrush(FIELD_DARK) };

    let _ = STATE.set(Mutex::new(AppState {
        root,
        layout,
        gpu,
        game_dir,
        running: false,
        installing_fsr: false,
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
        hwnd_cache_lbl: 0,
        brush_bg: brush_bg.0 as isize,
        brush_field: brush_field.0 as isize,
        font_title: 0,
        font_ui: 0,
    }));

    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let hinst = HINSTANCE(inst.0);
        let cls = w!("DarpLauncherWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: cls,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH(brush_bg.0),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            Default::default(),
            cls,
            w!("Darp Launcher"),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            576,
            478,
            None,
            None,
            Some(hinst),
            None,
        )
        .expect("create launcher window");

        let _ = ShowWindow(hwnd, SW_SHOW);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
