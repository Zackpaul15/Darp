use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreatePen, CreateSolidBrush, DeleteObject, FillRect, FrameRect, GetDC, HDC, HGDIOBJ, PS_SOLID,
    Polyline, ReleaseDC, SelectObject,
};
use windows::Win32::UI::Controls::{COMBOBOXINFO, GetComboBoxInfo, SetWindowTheme};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, WM_NCDESTROY, WM_PAINT, WM_PRINTCLIENT};
use windows::core::{PCWSTR, w};

use super::{BTN_PRESSED, FIELD_DARK, TEXT_ACCENT, TEXT_MUTED};

pub fn apply(hwnd: HWND) {
    unsafe {
        let _ = SetWindowTheme(hwnd, w!("DarkMode_CFD"), PCWSTR::null());
        let _ = SetWindowSubclass(hwnd, Some(window_proc), 0, 0);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, id: usize, _data: usize,
) -> LRESULT {
    unsafe {
        if message == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(window_proc), id);
        }

        let result = DefSubclassProc(hwnd, message, wparam, lparam);
        if message == WM_PRINTCLIENT {
            draw_chrome(hwnd, HDC(wparam.0 as _));
        } else if message == WM_PAINT {
            let hdc = GetDC(Some(hwnd));
            draw_chrome(hwnd, hdc);
            ReleaseDC(Some(hwnd), hdc);
        }
        result
    }
}

unsafe fn draw_chrome(hwnd: HWND, hdc: HDC) {
    let mut client = RECT::default();
    let mut info = COMBOBOXINFO {
        cbSize: std::mem::size_of::<COMBOBOXINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if hdc.0.is_null() || GetClientRect(hwnd, &mut client).is_err() || GetComboBoxInfo(hwnd, &mut info).is_err() {
            return;
        }

        // Keep the native text, hit targets, popup, and accessibility provider.
        // Repaint only the collapsed control's border and drop arrow.
        let focus = GetFocus() == hwnd;
        let border = CreateSolidBrush(if focus { TEXT_ACCENT } else { BTN_PRESSED });
        let field = CreateSolidBrush(FIELD_DARK);
        let inset = RECT {
            left: client.left + 1,
            top: client.top + 1,
            right: client.right - 1,
            bottom: client.bottom - 1,
        };
        let button = RECT { left: info.rcButton.left.saturating_sub(1), ..inset };
        FillRect(hdc, &button, field);
        FrameRect(hdc, &client, border);
        FrameRect(hdc, &inset, field);

        let x = (button.left + button.right) / 2;
        let y = (button.top + button.bottom) / 2;
        let arrow = CreatePen(PS_SOLID, 1, if focus { TEXT_ACCENT } else { TEXT_MUTED });
        let old_pen = SelectObject(hdc, HGDIOBJ(arrow.0));
        let points = [POINT { x: x - 4, y: y - 2 }, POINT { x, y: y + 2 }, POINT { x: x + 4, y: y - 2 }];
        let _ = Polyline(hdc, &points);
        let _ = SelectObject(hdc, old_pen);
        let _ = DeleteObject(HGDIOBJ(arrow.0));
        let _ = DeleteObject(HGDIOBJ(field.0));
        let _ = DeleteObject(HGDIOBJ(border.0));
    }
}
