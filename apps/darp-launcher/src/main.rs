#![windows_subsystem = "windows"]

mod logic;

use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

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
    DeleteObject, DrawTextW, Ellipse, EndPaint, FW_BOLD, FW_SEMIBOLD, FillRect, GetStockObject, HBRUSH, HDC, HFONT,
    HGDIOBJ, NULL_PEN, PAINTSTRUCT, PS_SOLID, RoundRect, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    TRANSPARENT, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_OWNERDRAW, CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CW_USEDEFAULT, CreateWindowExW,
    DefWindowProcW, DispatchMessageW, GetMessageW, GetWindowTextW, IDC_ARROW, LoadCursorW, MSG, PostMessageW,
    PostQuitMessage, RegisterClassW, SW_SHOW, SendMessageW, SetWindowTextW, ShowWindow, TranslateMessage, WM_ACTIVATE,
    WM_APP, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM,
    WM_PAINT, WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_MINIMIZEBOX, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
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
const ID_SUB_LBL: isize = 115;
const ID_GPU_LBL: isize = 116;
const ID_CARD_LBL_BASE: isize = 120;

const WM_LAUNCH_DONE: u32 = WM_APP + 1;
const WM_FSR_DONE: u32 = WM_APP + 2;
const WM_UTIL_DONE: u32 = WM_APP + 3;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ── Unified Royal Purple Dark-Glass Palette (BGR COLORREF, matching F9 HUD) ─
const BG_DARK: COLORREF = COLORREF(0x0018_090D); // #0D0918
const CARD_BG: COLORREF = COLORREF(0x0028_0E15); // #150E28
const CARD_HDR: COLORREF = COLORREF(0x0036_131D); // #1D1336
const FIELD_DARK: COLORREF = COLORREF(0x0036_131D); // #1D1336
const BORDER_PURPLE: COLORREF = COLORREF(0x00EA_3393); // #9333EA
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

// Card rectangles (client coords)
const CARD_X: i32 = 16;
const CARD_W: i32 = 548;
const CARD1_Y: i32 = 62;
const CARD1_H: i32 = 104;
const CARD2_Y: i32 = 176;
const CARD2_H: i32 = 132;
const CARD3_Y: i32 = 318;
const CARD3_H: i32 = 142;

struct AppState {
    root: PathBuf,
    layout: logic::Layout,
    gpu: Option<logic::GpuInfo>,
    game_dir: Option<PathBuf>,
    running: bool,
    installing_fsr: bool,
    fsr_ready: bool,
    last_status: String,
    hwnd_main: isize,
    hwnd_title: isize,
    hwnd_sub: isize,
    hwnd_gpu_lbl: isize,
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
    brush_card: isize,
    brush_field: isize,
    font_brand: isize,
    font_card: isize,
    font_play: isize,
    font_btn: isize,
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

unsafe fn draw_card(hdc: HDC, x: i32, y: i32, w: i32, h: i32, title: &str, font_card: HFONT, dot: bool) {
    unsafe {
        let hdr_h = 26;
        // Card body + crisp Royal Purple border
        let pen_border = CreatePen(PS_SOLID, 1, BORDER_PURPLE);
        let br_card = CreateSolidBrush(CARD_BG);
        let old_pen = SelectObject(hdc, HGDIOBJ(pen_border.0));
        let old_br = SelectObject(hdc, HGDIOBJ(br_card.0));
        let _ = RoundRect(hdc, x, y, x + w, y + h, 10, 10);

        // Header tint strip inside top of card
        let br_hdr = CreateSolidBrush(CARD_HDR);
        let hdr_rc = RECT {
            left: x + 2,
            top: y + 2,
            right: x + w - 2,
            bottom: y + hdr_h,
        };
        FillRect(hdc, &hdr_rc, br_hdr);

        // Subtle divider line under header
        let br_div = CreateSolidBrush(BORDER_DIM);
        let div_rc = RECT {
            left: x + 1,
            top: y + hdr_h,
            right: x + w - 1,
            bottom: y + hdr_h + 1,
        };
        FillRect(hdc, &div_rc, br_div);

        // Section title text
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, TEXT_ACCENT);
        let old_font = SelectObject(hdc, HGDIOBJ(font_card.0));
        let mut wt: Vec<u16> = title.encode_utf16().collect();
        let mut trc = RECT {
            left: x + 14,
            top: y + 2,
            right: x + w - 28,
            bottom: y + hdr_h,
        };
        DrawTextW(hdc, &mut wt, &mut trc, DT_VCENTER | DT_SINGLELINE);

        if dot {
            let br_dot = CreateSolidBrush(STATUS_GREEN);
            let _ = SelectObject(hdc, GetStockObject(NULL_PEN));
            let _ = SelectObject(hdc, HGDIOBJ(br_dot.0));
            let cx = x + w - 16;
            let cy = y + hdr_h / 2 + 1;
            let _ = Ellipse(hdc, cx - 4, cy - 4, cx + 5, cy + 5);
            let _ = DeleteObject(HGDIOBJ(br_dot.0));
        }

        let _ = SelectObject(hdc, old_font);
        let _ = SelectObject(hdc, old_pen);
        let _ = SelectObject(hdc, old_br);
        let _ = DeleteObject(HGDIOBJ(pen_border.0));
        let _ = DeleteObject(HGDIOBJ(br_card.0));
        let _ = DeleteObject(HGDIOBJ(br_hdr.0));
        let _ = DeleteObject(HGDIOBJ(br_div.0));
    }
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

        // Clear corners to card background so rounded edges look clean
        let bg_color = if is_play || id != ID_BROWSE_BTN { CARD_BG } else { CARD_BG };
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
            (CARD_BG, BORDER_DIM, TEXT_MUTED)
        } else if is_pressed {
            (BTN_PRESSED, TEXT_ACCENT, TEXT_WHITE)
        } else if is_focused {
            (BTN_FILL, TEXT_ACCENT, TEXT_WHITE)
        } else {
            (BTN_FILL, BORDER_PURPLE, TEXT_WHITE)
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
        for dir in [&layout.cache_dir, &layout.data_dir, &layout.logs_dir] {
            let _ = fs::create_dir_all(dir);
        }
        logic::prune_logs_and_dumps(&layout.logs_dir);

        let log_path = layout.logs_dir.join(format!("play-{}.log", logic::timestamp_slug()));
        let game_exe = logic::game_exe_path(&game_dir);

        let mut cmd = Command::new(&runtime_exe);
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
            Err(e) => format!("Failed to launch Darp runtime: {e}"),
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
                // Windows 11 Royal Purple dark titlebar + neon purple border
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
                    &CARD_BG.0 as *const _ as *const _,
                    std::mem::size_of::<u32>() as u32,
                );
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_BORDER_COLOR,
                    &BORDER_PURPLE.0 as *const _ as *const _,
                    std::mem::size_of::<u32>() as u32,
                );
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_TEXT_COLOR,
                    &TEXT_ACCENT.0 as *const _ as *const _,
                    std::mem::size_of::<u32>() as u32,
                );

                // Modern condensed gaming typography (Bahnschrift + Segoe UI Semibold)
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
                let font_brand = make_font(-28, FW_BOLD.0 as i32, w!("Bahnschrift"));
                let font_card = make_font(-13, FW_SEMIBOLD.0 as i32, w!("Bahnschrift"));
                let font_play = make_font(-19, FW_BOLD.0 as i32, w!("Bahnschrift"));
                let font_btn = make_font(-14, FW_SEMIBOLD.0 as i32, w!("Bahnschrift"));
                let font_ui = make_font(-13, FW_SEMIBOLD.0 as i32, w!("Segoe UI Semibold"));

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

                // Top header outside cards
                let hwnd_title = make(
                    w!("STATIC"),
                    &format!("DARP  //  {}", logic::DARP_VERSION),
                    (WS_CHILD | WS_VISIBLE).0,
                    18, 10, 420, 28, ID_TITLE_LBL,
                );
                set_font(hwnd_title, font_brand);
                let hwnd_sub = make(
                    w!("STATIC"),
                    "AMD-FOCUSED D3D12 COMPATIBILITY LAYER  •  ASYNC COMPUTE FSR FG + PRESENT QUEUE",
                    (WS_CHILD | WS_VISIBLE).0,
                    18, 40, 544, 18, ID_SUB_LBL,
                );
                set_font(hwnd_sub, font_card);

                let (gpu_line, fsr_line, fsr_ready, cache_line, game_text, auto_preset) = {
                    let s = STATE.get().unwrap().lock().unwrap();
                    let gpu_line = match &s.gpu {
                        Some(g) => format!(
                            "GPU:  {}  ({:.1} GiB VRAM)   |   Auto: {}",
                            g.name,
                            g.vram_mib as f64 / 1024.0,
                            logic::recommended_preset(g.vram_mib)
                        ),
                        None => "GPU:  Not detected   |   Auto: series-s".to_owned(),
                    };
                    let up = logic::UpscalerStatus::detect(&s.layout.bin_dir);
                    let fsr_line = format!("Upscaler:  {}", up.summary());
                    let cache_line = format!("Cache:  {}", logic::CacheStatus::detect(&s.layout.cache_dir).summary());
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
                    (gpu_line, fsr_line, up.fsr_fg, cache_line, game_text, auto_preset)
                };

                // ── Card 01 // DARP SYSTEM ──────────────────────────────────
                let hwnd_gpu_lbl = make(
                    w!("STATIC"),
                    &gpu_line,
                    (WS_CHILD | WS_VISIBLE).0,
                    CARD_X + 14, CARD1_Y + 34, CARD_W - 28, 20, ID_GPU_LBL,
                );
                let hwnd_fsr_lbl = make(
                    w!("STATIC"),
                    &fsr_line,
                    (WS_CHILD | WS_VISIBLE).0,
                    CARD_X + 14, CARD1_Y + 56, CARD_W - 28, 20, ID_FSR_LBL,
                );
                let hwnd_cache_lbl = make(
                    w!("STATIC"),
                    &cache_line,
                    (WS_CHILD | WS_VISIBLE).0,
                    CARD_X + 14, CARD1_Y + 78, CARD_W - 28, 20, ID_CACHE_LBL,
                );

                // ── Card 02 // LAUNCH CONFIG ────────────────────────────────
                let _gd_lbl = make(
                    w!("STATIC"),
                    "Game Folder (contains game_scarlett_master.exe):",
                    (WS_CHILD | WS_VISIBLE).0,
                    CARD_X + 14, CARD2_Y + 33, 420, 18, ID_CARD_LBL_BASE,
                );
                let hwnd_game = make(
                    w!("EDIT"),
                    &game_text,
                    (WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP).0 | 0x0800, // ES_READONLY
                    CARD_X + 14, CARD2_Y + 53, 424, 26, ID_GAME_EDIT,
                );
                let _browse = make(
                    w!("BUTTON"),
                    "BROWSE...",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_OWNERDRAW as u32,
                    CARD_X + 446, CARD2_Y + 52, 88, 28, ID_BROWSE_BTN,
                );

                let _p_lbl = make(
                    w!("STATIC"),
                    "Console Preset:",
                    (WS_CHILD | WS_VISIBLE).0,
                    CARD_X + 14, CARD2_Y + 86, 150, 18, ID_CARD_LBL_BASE + 1,
                );
                let hwnd_preset = make(
                    w!("COMBOBOX"),
                    "",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | CBS_DROPDOWNLIST as u32,
                    CARD_X + 14, CARD2_Y + 104, 252, 120, ID_PRESET_COMBO,
                );
                add_combo_item(hwnd_preset, &format!("Auto ({auto_preset})"));
                add_combo_item(hwnd_preset, "Series X (16 GB+ VRAM)");
                add_combo_item(hwnd_preset, "Series S (8-12 GB VRAM)");
                SendMessageW(hwnd_preset, CB_SETCURSEL, Some(WPARAM(0)), None);

                let _i_lbl = make(
                    w!("STATIC"),
                    "Controls:",
                    (WS_CHILD | WS_VISIBLE).0,
                    CARD_X + 282, CARD2_Y + 86, 150, 18, ID_CARD_LBL_BASE + 2,
                );
                let hwnd_input = make(
                    w!("COMBOBOX"),
                    "",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | CBS_DROPDOWNLIST as u32,
                    CARD_X + 282, CARD2_Y + 104, 252, 120, ID_INPUT_COMBO,
                );
                add_combo_item(hwnd_input, "Auto (KBM + Gamepad)");
                add_combo_item(hwnd_input, "Keyboard & Mouse");
                add_combo_item(hwnd_input, "Gamepad Only");
                SendMessageW(hwnd_input, CB_SETCURSEL, Some(WPARAM(0)), None);

                // ── Card 03 // ACTIONS & TOOLS ──────────────────────────────
                let hwnd_play = make(
                    w!("BUTTON"),
                    "PLAY DARP",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_OWNERDRAW as u32,
                    CARD_X + 14, CARD3_Y + 35, CARD_W - 28, 38, ID_PLAY_BTN,
                );

                let _bak = make(
                    w!("BUTTON"),
                    "BACKUP SAVES",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_OWNERDRAW as u32,
                    CARD_X + 14, CARD3_Y + 81, 168, 26, ID_BACKUP_BTN,
                );
                let _logs = make(
                    w!("BUTTON"),
                    "OPEN LOGS",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_OWNERDRAW as u32,
                    CARD_X + 190, CARD3_Y + 81, 168, 26, ID_LOGS_BTN,
                );
                let fsr_btn_text = if fsr_ready { "OPEN FSR FOLDER" } else { "INSTALL FSR 4" };
                let hwnd_fsr_btn = make(
                    w!("BUTTON"),
                    fsr_btn_text,
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_OWNERDRAW as u32,
                    CARD_X + 366, CARD3_Y + 81, 168, 26, ID_FSR_BTN,
                );

                let hwnd_zip_btn = make(
                    w!("BUTTON"),
                    "ZIP LOGS (BUG REPORT)",
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_OWNERDRAW as u32,
                    CARD_X + 14, CARD3_Y + 111, 256, 24, ID_ZIP_BTN,
                );
                let hwnd_update_btn = make(
                    w!("BUTTON"),
                    &format!("CHECK UPDATES ({})", logic::DARP_VERSION),
                    (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | BS_OWNERDRAW as u32,
                    CARD_X + 278, CARD3_Y + 111, 256, 24, ID_UPDATE_BTN,
                );

                // Bottom status strip
                let hwnd_status = make(
                    w!("STATIC"),
                    "Ready. Saves are backed up automatically on clean exit.",
                    (WS_CHILD | WS_VISIBLE).0,
                    18, 468, 544, 20, ID_STATUS_LBL,
                );

                let mut s = STATE.get().unwrap().lock().unwrap();
                s.fsr_ready = fsr_ready;
                s.hwnd_main = hwnd.0 as isize;
                s.hwnd_title = hwnd_title.0 as isize;
                s.hwnd_sub = hwnd_sub.0 as isize;
                s.hwnd_gpu_lbl = hwnd_gpu_lbl.0 as isize;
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
                s.font_brand = font_brand.0 as isize;
                s.font_card = font_card.0 as isize;
                s.font_play = font_play.0 as isize;
                s.font_btn = font_btn.0 as isize;
                s.font_ui = font_ui.0 as isize;
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let font_card = STATE
                .get()
                .and_then(|c| c.lock().ok())
                .map_or(0, |s| s.font_card);
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                let fc = HFONT(font_card as _);
                draw_card(hdc, CARD_X, CARD1_Y, CARD_W, CARD1_H, "01 // DARP SYSTEM", fc, true);
                draw_card(hdc, CARD_X, CARD2_Y, CARD_W, CARD2_H, "02 // LAUNCH CONFIG", fc, false);
                draw_card(hdc, CARD_X, CARD3_Y, CARD_W, CARD3_H, "03 // ACTIONS & TOOLS", fc, false);
                let _ = EndPaint(hwnd, &ps);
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
            let s = STATE.get().unwrap().lock().unwrap();
            let ctrl = lparam.0;
            let on_main_bg = ctrl == s.hwnd_title || ctrl == s.hwnd_sub || ctrl == s.hwnd_status;
            let text_col = if ctrl == s.hwnd_title {
                TEXT_WHITE
            } else if ctrl == s.hwnd_sub {
                TEXT_ACCENT
            } else if ctrl == s.hwnd_fsr_lbl && s.fsr_ready {
                STATUS_GREEN
            } else if ctrl == s.hwnd_gpu_lbl {
                TEXT_WHITE
            } else {
                TEXT_MUTED
            };
            let (bg_col, brush) = if on_main_bg {
                (BG_DARK, s.brush_bg)
            } else {
                (CARD_BG, s.brush_card)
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
                    let summary = format!("Upscaler:  {}", status.summary());
                    set_text(hwnd_fsr_lbl, &summary);
                    if hwnd_fsr_btn != 0 {
                        set_text(
                            HWND(hwnd_fsr_btn as _),
                            if status.fsr_fg { "OPEN FSR FOLDER" } else { "INSTALL FSR 4" },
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
            if let Ok(mut s) = STATE.get().unwrap().lock() {
                s.fsr_ready = status.fsr_fg;
            }
            unsafe {
                let _ = EnableWindow(hwnd_fsr_btn, true);
            }
            set_text(hwnd_fsr_btn, if status.fsr_fg { "OPEN FSR FOLDER" } else { "INSTALL FSR 4" });
            set_text(hwnd_fsr_lbl, &format!("Upscaler:  {}", status.summary()));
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
    let brush_card = unsafe { CreateSolidBrush(CARD_BG) };
    let brush_field = unsafe { CreateSolidBrush(FIELD_DARK) };

    let _ = STATE.set(Mutex::new(AppState {
        root,
        layout,
        gpu,
        game_dir,
        running: false,
        installing_fsr: false,
        fsr_ready: false,
        last_status: String::new(),
        hwnd_main: 0,
        hwnd_title: 0,
        hwnd_sub: 0,
        hwnd_gpu_lbl: 0,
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
        brush_card: brush_card.0 as isize,
        brush_field: brush_field.0 as isize,
        font_brand: 0,
        font_card: 0,
        font_play: 0,
        font_btn: 0,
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
            596,
            536,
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
