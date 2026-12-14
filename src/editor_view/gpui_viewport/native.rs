//! A child owns the swapchain, never the input loop. GPUI receives hit tests
//! even inside the map. Clip the child before painting UI across its bounds.
use std::sync::mpsc;

use baseview::{
    Event, EventStatus, HandlerError, WindowContext, WindowHandler, WindowSettings, WindowSize,
    dpi::PhysicalSize,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winsafe::{self as win, HRGN, HWND, HwndPlace, POINT, RECT, SIZE, co, prelude::*};

use crate::error::{AppError, Result};

struct Damage(async_channel::Sender<()>);

impl WindowHandler for Damage {
    fn draw(&self) -> std::result::Result<(), HandlerError> {
        // Keep a single outstanding invalidation, including when minimized.
        let _ = self.0.try_send(());
        Ok(())
    }

    fn resized(&self, _: WindowSize) -> std::result::Result<(), HandlerError> {
        self.draw()
    }

    fn on_event(&self, _: Event) -> EventStatus {
        EventStatus::Ignored
    }
}

fn failure(error: impl std::fmt::Display) -> AppError {
    AppError::InvalidData(format!("Falha na janela do mapa: {error}"))
}

fn id(window: &impl HasWindowHandle) -> Result<isize> {
    match window.window_handle().map_err(failure)?.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get()),
        _ => Err(failure("janela Win32 indisponível")),
    }
}

pub(in crate::editor_view) struct Child {
    window: baseview::Window,
    hwnd: HWND,
    frame: Option<(RECT, Option<RECT>)>,
}

impl Child {
    pub(super) fn attach(
        parent: &gpui::Window,
        damage: async_channel::Sender<()>,
    ) -> Result<(Self, baseview::PlatformHandle)> {
        let settings = WindowSettings::new()
            .with_parent(parent)
            .with_size(PhysicalSize::new(1u32, 1));
        let (tx, rx) = mpsc::sync_channel(1);
        let window = baseview::Window::create(settings, move |context: WindowContext| {
            tx.send(context.platform_handle())?;
            Ok(Damage(damage))
        })
        .map_err(failure)?;
        // On Win32 the builder runs synchronously on the GPUI thread. Match
        // both handles rather than trusting the currently active window.
        let handle = rx.try_recv().map_err(failure)?;
        let parent_id = id(parent)?;
        let child_id = id(&handle)?;
        let mut child = None;
        win::EnumThreadWindows(win::GetCurrentThreadId(), |top| {
            if top.ptr() as isize == parent_id {
                top.EnumChildWindows(|candidate| {
                    if candidate.ptr() as isize == child_id {
                        child = Some(candidate);
                        return false;
                    }
                    true
                });
            }
            true
        })
        .map_err(failure)?;
        let hwnd = child.ok_or_else(|| failure("superfície filha não encontrada"))?;
        hwnd.EnableWindow(false);
        Ok((
            Self {
                window,
                hwnd,
                frame: None,
            },
            handle,
        ))
    }

    pub(super) fn layout(&mut self, bounds: RECT, cover: Option<RECT>) -> Result<()> {
        if self.frame == Some((bounds, cover)) {
            return Ok(());
        }
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;
        if width <= 0 || height <= 0 {
            self.window.hide().map_err(failure)?;
            self.frame = None;
            return Ok(());
        }
        if self.frame.as_ref().map(|f| f.0) != Some(bounds) {
            self.hwnd
                .SetWindowPos(
                    HwndPlace::None,
                    POINT::new(bounds.left, bounds.top),
                    SIZE::new(width, height),
                    co::SWP::NOZORDER | co::SWP::NOACTIVATE,
                )
                .map_err(failure)?;
        }
        let mut region = HRGN::CreateRectRgn(RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        })
        .map_err(failure)?;
        if let Some(rect) = cover {
            let cutout = HRGN::CreateRectRgn(RECT {
                left: rect.left - bounds.left,
                top: rect.top - bounds.top,
                right: rect.right - bounds.left,
                bottom: rect.bottom - bounds.top,
            })
            .map_err(failure)?;
            region
                .CombineRgn(&region, &cutout, co::RGN::DIFF)
                .map_err(failure)?;
        }
        self.hwnd.SetWindowRgn(&region, true).map_err(failure)?;
        // SetWindowRgn transfers ownership to Windows on success only.
        let _ = region.leak();
        if self.frame.is_none() {
            self.window.show().map_err(failure)?;
        }
        self.frame = Some((bounds, cover));
        Ok(())
    }
}

pub(super) struct Look(viewport_input::MouseMotion);

impl Look {
    pub(super) fn begin(window: &gpui::Window) -> Result<Self> {
        let motion = viewport_input::MouseMotion::begin(window).map_err(failure)?;
        let anchor = win::GetCursorPos().map_err(failure)?;
        win::ClipCursor(Some(&RECT {
            left: anchor.x,
            top: anchor.y,
            right: anchor.x + 1,
            bottom: anchor.y + 1,
        }))
        .map_err(failure)?;
        win::ShowCursor(false);
        Ok(Self(motion))
    }

    pub(super) fn delta(&self) -> (f64, f64) {
        self.0.take()
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        let _ = win::ClipCursor(None);
        win::ShowCursor(true);
    }
}
