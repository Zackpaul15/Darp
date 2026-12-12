//! The controller, through XInput: buttons and the left stick become
//! [`Nav`]s. The window reads it from a [`POLL_MS`] timer only while it is
//! the foreground window and no game is running (`main.rs`). The edge and
//! repeat logic is pure and takes times as arguments; [`Pad`] reads the
//! device.

use windows::Win32::Foundation::{ERROR_DEVICE_NOT_CONNECTED, ERROR_SUCCESS};
use windows::Win32::UI::Input::XboxController::{
    XINPUT_GAMEPAD_A, XINPUT_GAMEPAD_B, XINPUT_GAMEPAD_BUTTON_FLAGS, XINPUT_GAMEPAD_DPAD_DOWN,
    XINPUT_GAMEPAD_DPAD_LEFT, XINPUT_GAMEPAD_DPAD_RIGHT, XINPUT_GAMEPAD_DPAD_UP,
    XINPUT_GAMEPAD_LEFT_SHOULDER, XINPUT_GAMEPAD_RIGHT_SHOULDER, XINPUT_STATE, XInputGetState,
};

use super::focus::Nav;

/// The poll timer's period.
pub const POLL_MS: u32 = 16;
/// A held stick repeats its direction first after this long...
pub const STICK_FIRST_MS: u64 = 400;
/// ...then this often.
pub const STICK_REPEAT_MS: u64 = 120;
/// Past half of the stick's full travel (32767) it counts as a D-pad press.
const STICK_THRESHOLD: i32 = 16_384;
/// With no controller connected, the four slots are looked at this often
/// (reading an empty slot is slow, so not every poll).
const SCAN_MS: u64 = 1_000;

/// The buttons that navigate and what each does.
const BUTTONS: [(XINPUT_GAMEPAD_BUTTON_FLAGS, Nav); 8] = [
    (XINPUT_GAMEPAD_DPAD_UP, Nav::Up),
    (XINPUT_GAMEPAD_DPAD_DOWN, Nav::Down),
    (XINPUT_GAMEPAD_DPAD_LEFT, Nav::Left),
    (XINPUT_GAMEPAD_DPAD_RIGHT, Nav::Right),
    (XINPUT_GAMEPAD_A, Nav::Activate),
    (XINPUT_GAMEPAD_B, Nav::Back),
    (XINPUT_GAMEPAD_RIGHT_SHOULDER, Nav::NextTab),
    (XINPUT_GAMEPAD_LEFT_SHOULDER, Nav::PrevTab),
];

/// The [`Nav`]s of the buttons pressed in `now` but not in `prev` (XInput
/// `wButtons`): the D-pad, A, B, RB and LB. A held button gives nothing.
pub fn pad_to_nav(prev: u16, now: u16) -> Vec<Nav> {
    let pressed = now & !prev;
    BUTTONS
        .iter()
        .filter(|(button, _)| pressed & button.0 != 0)
        .map(|&(_, nav)| nav)
        .collect()
}

/// The left stick (`sThumbLX`, `sThumbLY`; up is positive) as a D-pad
/// direction: the axis pushed further, once past half its travel.
pub fn stick_dir(x: i16, y: i16) -> Option<Nav> {
    let (x, y) = (i32::from(x), i32::from(y));
    if x.abs().max(y.abs()) < STICK_THRESHOLD {
        None
    } else if x.abs() >= y.abs() {
        Some(if x < 0 { Nav::Left } else { Nav::Right })
    } else {
        Some(if y < 0 { Nav::Down } else { Nav::Up })
    }
}

/// Turns a held stick direction into presses: one at once, the next
/// [`STICK_FIRST_MS`] later, then one every [`STICK_REPEAT_MS`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StickRepeat {
    /// The direction held and when it next repeats (ms).
    held: Option<(Nav, u64)>,
}

impl StickRepeat {
    /// The stick points at `dir` at `now_ms`: the press to act on, if any.
    pub fn update(&mut self, dir: Option<Nav>, now_ms: u64) -> Option<Nav> {
        let Some(dir) = dir else {
            self.held = None;
            return None;
        };
        match self.held {
            Some((held, due)) if held == dir => {
                if now_ms < due {
                    return None;
                }
                // On the beat, unless polls stopped for longer than a beat:
                // then one press and a fresh beat, not a burst.
                let next = due + STICK_REPEAT_MS;
                let next = if next > now_ms {
                    next
                } else {
                    now_ms + STICK_REPEAT_MS
                };
                self.held = Some((dir, next));
            }
            _ => self.held = Some((dir, now_ms + STICK_FIRST_MS)),
        }
        Some(dir)
    }
}

/// The controller in use, read by the window's poll timer.
#[derive(Debug, Default)]
pub struct Pad {
    /// The XInput slot of the controller in use.
    slot: Option<u32>,
    /// The buttons at the last read; `None` until a first read after
    /// [`Pad::reset`] (whatever is held then is not a press).
    prev: Option<u16>,
    stick: StickRepeat,
    /// When to look for a controller again while none is connected.
    next_scan_ms: u64,
}

impl Pad {
    /// Polling starts (again): buttons held now are not presses.
    pub fn reset(&mut self) {
        self.prev = None;
        self.stick = StickRepeat::default();
        self.next_scan_ms = 0;
    }

    /// Reads the controller at `now_ms` and returns what was pressed. No
    /// controller (ERROR_DEVICE_NOT_CONNECTED, or any other failure) gives
    /// nothing and is not reported.
    pub fn poll(&mut self, now_ms: u64) -> Vec<Nav> {
        let state = match self.slot {
            Some(slot) => {
                let state = read(slot);
                if state.is_none() {
                    self.slot = None;
                    self.next_scan_ms = now_ms + SCAN_MS;
                }
                state
            }
            None if now_ms >= self.next_scan_ms => {
                self.next_scan_ms = now_ms + SCAN_MS;
                (0..4).find_map(|slot| {
                    let state = read(slot)?;
                    self.slot = Some(slot);
                    Some(state)
                })
            }
            None => None,
        };
        let Some(state) = state else {
            self.prev = None;
            self.stick = StickRepeat::default();
            return Vec::new();
        };
        let pad = state.Gamepad;
        let buttons = pad.wButtons.0;
        let dir = stick_dir(pad.sThumbLX, pad.sThumbLY);
        let stick = self.stick.update(dir, now_ms);
        let Some(prev) = self.prev.replace(buttons) else {
            // The first read: what is held now was held before polling.
            return Vec::new();
        };
        let mut out = pad_to_nav(prev, buttons);
        out.extend(stick);
        out
    }
}

/// Slot `slot`'s state; `None` when no controller is there
/// (ERROR_DEVICE_NOT_CONNECTED) or it could not be read.
fn read(slot: u32) -> Option<XINPUT_STATE> {
    let mut state = XINPUT_STATE::default();
    // SAFETY: `state` is a valid, writable XINPUT_STATE for the call.
    match unsafe { XInputGetState(slot, &mut state) } {
        r if r == ERROR_SUCCESS.0 => Some(state),
        // No controller in this slot: the usual case, not an error.
        r if r == ERROR_DEVICE_NOT_CONNECTED.0 => None,
        // Any other failure is treated the same way, quietly.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::XboxController::{XINPUT_GAMEPAD_START, XINPUT_GAMEPAD_X};

    #[test]
    fn pad_edges_only_newly_pressed() {
        let b = |flags: &[XINPUT_GAMEPAD_BUTTON_FLAGS]| flags.iter().fold(0u16, |a, f| a | f.0);
        assert_eq!(pad_to_nav(0, 0), []);
        for (button, nav) in BUTTONS {
            assert_eq!(pad_to_nav(0, button.0), [nav], "{button:?}");
            // Held: nothing more.
            assert_eq!(pad_to_nav(button.0, button.0), [], "{button:?} held");
            // Let go: nothing.
            assert_eq!(pad_to_nav(button.0, 0), [], "{button:?} released");
        }
        // Only the new one of two.
        let a_held = b(&[XINPUT_GAMEPAD_A]);
        assert_eq!(
            pad_to_nav(a_held, b(&[XINPUT_GAMEPAD_A, XINPUT_GAMEPAD_DPAD_DOWN])),
            [Nav::Down]
        );
        // Two at once, in a fixed order.
        assert_eq!(
            pad_to_nav(0, b(&[XINPUT_GAMEPAD_B, XINPUT_GAMEPAD_DPAD_UP])),
            [Nav::Up, Nav::Back]
        );
        // Buttons that do not navigate.
        assert_eq!(
            pad_to_nav(0, b(&[XINPUT_GAMEPAD_START, XINPUT_GAMEPAD_X])),
            []
        );

        // The stick: past half its travel, the axis pushed further.
        assert_eq!(stick_dir(0, 0), None);
        assert_eq!(stick_dir(16_383, 0), None);
        assert_eq!(stick_dir(16_384, 0), Some(Nav::Right));
        assert_eq!(stick_dir(-32_768, 0), Some(Nav::Left));
        assert_eq!(stick_dir(0, 20_000), Some(Nav::Up));
        assert_eq!(stick_dir(-5_000, -20_000), Some(Nav::Down));
        assert_eq!(stick_dir(25_000, 20_000), Some(Nav::Right));
    }

    #[test]
    fn stick_repeat_timing() {
        let mut s = StickRepeat::default();
        assert_eq!(s.update(None, 0), None);
        // Pushed: at once, then after 400 ms, then every 120 ms.
        let up = Some(Nav::Up);
        let at = |s: &mut StickRepeat, ms| s.update(up, ms);
        assert_eq!(at(&mut s, 1_000), up);
        assert_eq!(at(&mut s, 1_016), None);
        assert_eq!(at(&mut s, 1_399), None);
        assert_eq!(at(&mut s, 1_400), up);
        assert_eq!(at(&mut s, 1_519), None);
        assert_eq!(at(&mut s, 1_520), up);
        assert_eq!(at(&mut s, 1_641), up);
        assert_eq!(at(&mut s, 1_759), None);
        // On the 120 ms beat (not 1_641 + 120): no drift from late polls.
        assert_eq!(at(&mut s, 1_760), up);
        // A long gap gives one press, not a burst of the missed ones.
        assert_eq!(at(&mut s, 5_000), up);
        assert_eq!(at(&mut s, 5_016), None);
        assert_eq!(at(&mut s, 5_120), up);
        // Another direction counts as a new push.
        assert_eq!(s.update(Some(Nav::Left), 5_130), Some(Nav::Left));
        assert_eq!(s.update(Some(Nav::Left), 5_250), None);
        assert_eq!(s.update(Some(Nav::Left), 5_530), Some(Nav::Left));
        // Let go and pushed again: at once.
        assert_eq!(s.update(None, 5_540), None);
        assert_eq!(s.update(Some(Nav::Left), 5_556), Some(Nav::Left));
        assert_eq!(s.update(Some(Nav::Left), 5_600), None);
    }
}
