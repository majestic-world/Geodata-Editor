//! Foreground-only mouse deltas for one editor viewport. No second message loop.
#![cfg(windows)]
#![deny(unsafe_op_in_unsafe_fn)]

use std::{cell::Cell, io, ptr};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Input::{
            GetRawInputData, KeyboardAndMouse::GetFocus, MOUSE_MOVE_ABSOLUTE, RAWINPUT,
            RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_REMOVE, RIM_TYPEMOUSE,
            RegisterRawInputDevices,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{WM_INPUT, WM_NCDESTROY},
    },
};

thread_local! {
    static DELTA: Cell<Option<(i64, i64)>> = const { Cell::new(None) };
}

/// A short-lived registration for a right-button gesture. HWND keeps the guard
/// on the UI thread. No pointer to a Rust allocation crosses the callback boundary.
pub struct MouseMotion(HWND);

impl MouseMotion {
    pub fn begin(window: &impl HasWindowHandle) -> io::Result<Self> {
        let RawWindowHandle::Win32(handle) =
            window.window_handle().map_err(io::Error::other)?.as_raw()
        else {
            return Err(io::Error::other("expected a Win32 window"));
        };
        let hwnd = handle.hwnd.get() as HWND;
        // SAFETY: GetFocus returns only a window in the calling thread's input queue.
        if unsafe { GetFocus() } != hwnd || DELTA.get().is_some() {
            return Err(io::Error::other(
                "mouse capture requires the focused viewport",
            ));
        }
        // SAFETY: subclass uses a static function, no borrowed data, on the window thread.
        if unsafe { SetWindowSubclass(hwnd, Some(receive), 1, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if let Err(error) = register(hwnd) {
            // SAFETY: undo the exact registration above on the same thread.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(receive), 1);
            }
            return Err(error);
        }
        DELTA.set(Some((0, 0)));
        Ok(Self(hwnd))
    }

    pub fn take(&self) -> (f64, f64) {
        let (x, y) = DELTA.replace(Some((0, 0))).unwrap_or_default();
        (x as f64, y as f64)
    }
}

fn register(hwnd: HWND) -> io::Result<()> {
    let device = RAWINPUTDEVICE {
        usUsagePage: 1, // Generic Desktop Controls
        usUsage: 2,     // Mouse
        dwFlags: if hwnd.is_null() { RIDEV_REMOVE } else { 0 },
        hwndTarget: hwnd,
    };
    // SAFETY: the call consumes one initialized descriptor synchronously.
    if unsafe { RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

impl Drop for MouseMotion {
    fn drop(&mut self) {
        DELTA.set(None);
        let _ = register(ptr::null_mut());
        // SAFETY: callback identity is static, including after WM_NCDESTROY.
        unsafe {
            RemoveWindowSubclass(self.0, Some(receive), 1);
        }
    }
}

unsafe extern "system" fn receive(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_INPUT {
        let mut input = RAWINPUT::default();
        let mut bytes = size_of::<RAWINPUT>() as u32;
        // SAFETY: l is the WM_INPUT packet. Both output buffers have the declared
        // sizes and remain live for the call. Ignore non-mouse and partial packets.
        let read = unsafe {
            GetRawInputData(
                l as _,
                RID_INPUT,
                (&raw mut input).cast(),
                &mut bytes,
                size_of::<RAWINPUTHEADER>() as u32,
            )
        };
        if read == size_of::<RAWINPUT>() as u32 && input.header.dwType == RIM_TYPEMOUSE {
            // SAFETY: the packet size and tag select the initialized mouse member.
            let mouse = unsafe { input.data.mouse };
            if mouse.usFlags & MOUSE_MOVE_ABSOLUTE == 0 {
                let _ = DELTA.try_with(|delta| {
                    if let Some((x, y)) = delta.get() {
                        delta.set(Some((
                            x.saturating_add(mouse.lLastX.into()),
                            y.saturating_add(mouse.lLastY.into()),
                        )));
                    }
                });
            }
        }
    } else if msg == WM_NCDESTROY {
        // SAFETY: Windows is destroying the window associated with this callback.
        unsafe {
            RemoveWindowSubclass(hwnd, Some(receive), id);
        }
    }
    // SAFETY: always forward the original message so Windows frees foreground packets.
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}
