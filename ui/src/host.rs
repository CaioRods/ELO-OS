//! Hosting native apps inside Elo windows (prototype of the compatibility layer / Ponte).
//!
//! The app keeps running as a real native window, so it is fully usable; Elo removes its
//! own frame, makes it a child of the Elo window and keeps it glued to the content area of
//! an Elo glass window (moving, maximizing, minimizing and closing with it).
//! On Elo OS itself, apps will instead be clients of the Elo compositor.

use std::process::{Child, Command};

use vello::kurbo::Rect;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, POINT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_STYLE, GWLP_HWNDPARENT, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, GW_OWNER,
    IsWindow, IsWindowVisible, PostMessageW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_CLOSE, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
};

pub const CHROME: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";

pub struct HostedApp {
    child: Child,
    hwnd: HWND,
    shown: bool,
    placed: Option<(i32, i32, i32, i32)>,
}

struct Search {
    pid: u32,
    found: HWND,
}

unsafe extern "system" fn find_window(h: HWND, lp: LPARAM) -> BOOL {
    let s = unsafe { &mut *(lp as *mut Search) };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, &mut pid) };
    if pid != s.pid || unsafe { IsWindowVisible(h) } == 0 || !unsafe { GetWindow(h, GW_OWNER) }.is_null() {
        return 1;
    }
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(h, class.as_mut_ptr(), class.len() as i32) } as usize;
    if String::from_utf16_lossy(&class[..n]) == "Chrome_WidgetWin_1" {
        s.found = h;
        return 0;
    }
    1
}

impl HostedApp {
    /// Starts Chrome in its own profile (it never touches the user's normal profile,
    /// tabs or logins), off-screen until Elo places it.
    pub fn launch_chrome(url: &str) -> std::io::Result<Self> {
        let profile = std::path::Path::new(&std::env::var("LOCALAPPDATA").unwrap_or_default()).join("Elo").join("chrome-profile");
        let child = Command::new(CHROME)
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(["--no-first-run", "--no-default-browser-check", "--new-window", "--window-position=-32000,-32000"])
            .arg(url)
            .spawn()?;
        Ok(HostedApp { child, hwnd: std::ptr::null_mut(), shown: false, placed: None })
    }

    /// True once the app's main window exists and has been adopted.
    pub fn ready(&self) -> bool {
        !self.hwnd.is_null()
    }

    /// False once the app quit (its window is gone).
    pub fn alive(&mut self) -> bool {
        if self.ready() {
            unsafe { IsWindow(self.hwnd) != 0 }
        } else {
            matches!(self.child.try_wait(), Ok(None))
        }
    }

    /// Looks for the app window and, when found, strips its frame and makes it belong to Elo.
    pub fn poll(&mut self, owner: HWND) {
        if self.ready() {
            return;
        }
        let mut s = Search { pid: self.child.id(), found: std::ptr::null_mut() };
        unsafe { EnumWindows(Some(find_window), &mut s as *mut Search as LPARAM) };
        if s.found.is_null() {
            return;
        }
        self.hwnd = s.found;
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE);
            let strip = (WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX) as isize;
            SetWindowLongPtrW(self.hwnd, GWL_STYLE, style & !strip);
            SetWindowLongPtrW(self.hwnd, GWLP_HWNDPARENT, owner as isize);
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// Keeps the app glued to `r` (physical pixels, relative to the owner's client area).
    pub fn place(&mut self, owner: HWND, r: Rect) {
        if !self.ready() {
            return;
        }
        let mut origin = POINT { x: r.x0.round() as i32, y: r.y0.round() as i32 };
        unsafe { ClientToScreen(owner, &mut origin) };
        let want = (origin.x, origin.y, r.width().round() as i32, r.height().round() as i32);
        if self.placed != Some(want) {
            let first = if self.placed.is_none() { SWP_FRAMECHANGED } else { 0 };
            unsafe { SetWindowPos(self.hwnd, std::ptr::null_mut(), want.0, want.1, want.2, want.3, SWP_NOZORDER | SWP_NOACTIVATE | first) };
            self.placed = Some(want);
        }
    }

    pub fn show(&mut self, on: bool) {
        if self.ready() && on != self.shown {
            unsafe { ShowWindow(self.hwnd, if on { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
            self.shown = on;
        }
    }

    pub fn close(&mut self) {
        if self.ready() {
            unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
        } else {
            let _ = self.child.kill();
        }
    }
}

impl Drop for HostedApp {
    fn drop(&mut self) {
        self.close();
    }
}
