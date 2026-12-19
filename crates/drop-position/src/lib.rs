#![cfg(windows)]

use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};

pub fn cursor_pixels() -> Option<(i32, i32)> {
    let mut point = POINT::default();
    // SAFETY: GetCursorPos fills a valid, writable POINT during this call.
    (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
}
