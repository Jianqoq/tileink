//! gfx_ui retains the outer position only while a window slot lives. Save
//! physical placement between runs and never reopen on a removed monitor.
#[cfg(windows)]
pub fn visible([x, y, w, _]: [i32; 4]) -> bool {
    use windows_sys::Win32::{
        Foundation::RECT,
        Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect},
    };
    let title = RECT {
        left: x + 32,
        top: y,
        right: x + w - 32,
        bottom: y + 24,
    };
    // SAFETY: the OS only reads this initialized rectangle for this call.
    unsafe { !MonitorFromRect(&title, MONITOR_DEFAULTTONULL).is_null() }
}
#[cfg(windows)]
pub fn capture(title: &str) -> Option<[i32; 4]> {
    use windows_sys::Win32::{Foundation::RECT, UI::WindowsAndMessaging::*};
    let name: Vec<_> = title.encode_utf16().chain([0]).collect();
    let mut frame = RECT::default();
    let mut client = RECT::default();
    let mut pid = 0;
    // SAFETY: name is NUL-terminated. Only query this process's window.
    // All outputs are stack values, and no native handle is retained.
    unsafe {
        let mut hwnd = std::ptr::null_mut();
        loop {
            hwnd = FindWindowExW(std::ptr::null_mut(), hwnd, std::ptr::null(), name.as_ptr());
            if hwnd.is_null() {
                return None;
            }
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == std::process::id() {
                break;
            }
        }
        if IsIconic(hwnd) != 0
            || IsZoomed(hwnd) != 0
            || GetWindowRect(hwnd, &mut frame) == 0
            || GetClientRect(hwnd, &mut client) == 0
        {
            return None;
        }
    }
    Some([frame.left, frame.top, client.right, client.bottom])
}
#[cfg(not(windows))]
pub fn visible(_: [i32; 4]) -> bool {
    false
}
#[cfg(not(windows))]
pub fn capture(_: &str) -> Option<[i32; 4]> {
    None
}
