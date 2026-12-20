//! EXPERIMENT (issue 75), not for main: a child window that libmpv draws into with Direct3D, so
//! that decoded frames are not copied. Anything egui paints inside the video rectangle is hidden
//! behind it (menus, fullscreen controls, previews).

use eframe::egui;

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    pub(super) type Hwnd = *mut c_void;

    pub(super) const WS_CHILD: u32 = 0x4000_0000;
    /// A disabled window lets the mouse through to its parent, so the UI keeps the clicks.
    pub(super) const WS_DISABLED: u32 = 0x0800_0000;
    pub(super) const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
    pub(super) const WS_CLIPCHILDREN: u32 = 0x0200_0000;
    pub(super) const SS_BLACKRECT: u32 = 0x0000_0004;
    pub(super) const SWP_NOACTIVATE: u32 = 0x0010;
    pub(super) const SWP_SHOWWINDOW: u32 = 0x0040;
    pub(super) const SW_HIDE: i32 = 0;

    #[link(name = "user32")]
    unsafe extern "system" {
        pub(super) fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Hwnd,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> Hwnd;
        pub(super) fn SetWindowPos(
            window: Hwnd,
            after: Hwnd,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            flags: u32,
        ) -> i32;
        pub(super) fn ShowWindow(window: Hwnd, command: i32) -> i32;
    }
}

/// The video's own window, a child of the program's window. Windows destroys it with its parent.
pub(crate) struct ChildWindow {
    handle: isize,
    /// Where it was last put (x, y, width, height in pixels); `None` while hidden.
    shown_at: Option<[i32; 4]>,
}

impl ChildWindow {
    /// Makes the (still hidden) child window; `None` where that is not possible.
    #[cfg(windows)]
    pub(crate) fn create(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let RawWindowHandle::Win32(parent) = cc.window_handle().ok()?.as_raw() else {
            return None;
        };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let style = win::WS_CHILD
            | win::WS_DISABLED
            | win::WS_CLIPSIBLINGS
            | win::WS_CLIPCHILDREN
            | win::SS_BLACKRECT;
        // SAFETY: `class` is a NUL-terminated name of a system window class, the parent is the live
        // window eframe just made, and this is its thread.
        let window = unsafe {
            win::CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                style,
                0,
                0,
                16,
                16,
                parent.hwnd.get() as win::Hwnd,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (!window.is_null()).then_some(Self {
            handle: window as isize,
            shown_at: None,
        })
    }

    /// Other systems keep the OpenGL path.
    #[cfg(not(windows))]
    pub(crate) fn create(_cc: &eframe::CreationContext<'_>) -> Option<Self> {
        None
    }

    /// The window's number, as libmpv's `wid` option takes it.
    pub(crate) fn id(&self) -> i64 {
        self.handle as i64
    }

    /// Puts the window over `rect` (egui points), or hides it.
    pub(crate) fn place(&mut self, rect: egui::Rect, pixels_per_point: f32, visible: bool) {
        let pixels = |points: f32| (points * pixels_per_point).round() as i32;
        let wanted = visible.then(|| {
            [
                pixels(rect.min.x),
                pixels(rect.min.y),
                pixels(rect.width()),
                pixels(rect.height()),
            ]
        });
        if wanted == self.shown_at {
            return;
        }
        self.shown_at = wanted;
        #[cfg(windows)]
        match wanted {
            // SAFETY: our own child window, used on the thread that made it.
            Some([x, y, width, height]) => unsafe {
                win::SetWindowPos(
                    self.handle as win::Hwnd,
                    std::ptr::null_mut(),
                    x,
                    y,
                    width,
                    height,
                    win::SWP_NOACTIVATE | win::SWP_SHOWWINDOW,
                );
            },
            // SAFETY: as above.
            None => unsafe {
                win::ShowWindow(self.handle as win::Hwnd, win::SW_HIDE);
            },
        }
    }
}
