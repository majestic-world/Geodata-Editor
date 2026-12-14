//! Single-window editor shell and native viewport routing.
mod chrome;
mod style;
mod workspace;
use chrome::{Button, Command, Kind};
use style::{Icon, MONO, Palette, column, row};
use workspace::Tab;
mod inspector;
pub(super) mod native;
mod numbers;
mod project;

use std::{cell::RefCell, rc::Rc, time::Instant};

use super::KeyCode;
use dpi::PhysicalSize;
use gpui::{
    App, Bounds, Context, FocusHandle, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, QuitMode, ScrollDelta, ScrollEvent, Window, WindowBounds,
    WindowOptions, canvas, div, prelude::*, px, rgb, size,
};
use windows::UI::ViewManagement::UISettings;
use winsafe::RECT;

use super::{
    CameraInput, EditorAction, EditorOptions, EditorView, Preview, add, camera_location,
    frames::Paint, scale, welcome_source_map,
};
use crate::{
    editor,
    error::{AppError, Result},
};

pub(super) fn run(options: EditorOptions) -> Result<()> {
    let failure = Rc::new(RefCell::new(None));
    let result = Rc::clone(&failure);
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            if let Ok(enabled) = UISettings::new().and_then(|settings| settings.AnimationsEnabled())
            {
                cx.set_reduce_motion(!enabled);
            }
            if let Err(message) = style::fonts(cx) {
                result.replace(Some(AppError::InvalidData(message)));
                cx.quit();
                return;
            }
            let mut initial = size(px(1469.), px(950.));
            if let Some(display) = cx.primary_display() {
                let screen = display.bounds().size;
                initial.width = initial.width.min(screen.width - px(24.));
                initial.height = initial.height.min(screen.height - px(72.));
            }
            let bounds = Bounds::centered(None, initial, cx);
            let window = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(800.), px(560.))),
                    titlebar: Some(gpui::TitlebarOptions {
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    window.set_window_title(super::WINDOW_TITLE);
                    cx.new(|cx| Workspace::open(options, window, cx))
                },
            );
            cx.spawn(async move |cx| {
                if let Err(error) = window.await {
                    result.replace(Some(AppError::InvalidData(error.to_string())));
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
    failure.take().map_or(Ok(()), Err)
}

#[derive(PartialEq)]
enum Overlay {
    Menu,
    Help,
    Status(gpui::SharedString),
    Flavour,
}

type View = EditorView;
struct Workspace {
    view: std::result::Result<View, (AppError, editor::EditorTheme)>,
    tab: Tab,
    collapsed: std::collections::HashSet<&'static str>,
    panel_width: f32,
    resizing: bool,
    draft: Option<numbers::Draft>,
    tip: Option<(Point<Pixels>, gpui::SharedString)>,
    hover_task: Option<gpui::Task<()>>,
    focus: FocusHandle,
    popup_focus: FocusHandle,
    overlay: Option<Overlay>,
    look: Option<native::Look>,
    tick_pending: bool,
    origin: Point<Pixels>,
}

fn physical(bounds: Bounds<Pixels>, factor: f32) -> RECT {
    let pixel = |n: Pixels| (f32::from(n) * factor).round() as i32;
    RECT {
        left: pixel(bounds.origin.x),
        top: pixel(bounds.origin.y),
        right: pixel(bounds.right()),
        bottom: pixel(bounds.bottom()),
    }
}

impl Workspace {
    fn open(options: EditorOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.release();
            }
            cx.notify();
        })
        .detach();
        cx.on_focus_out(&focus, window, |this, _, _, cx| {
            this.release();
            cx.notify();
        })
        .detach();
        cx.observe_window_visibility(window, |this, visibility, _, cx| {
            if !visibility.is_visible() {
                this.release();
            }
            if let Ok(view) = &mut this.view {
                view.frames.invalidate();
            }
            cx.notify();
        })
        .detach();
        let (tx, rx) = async_channel::bounded(1);
        cx.spawn(async move |this, cx| {
            while rx.recv().await.is_ok() {
                if this
                    .update(cx, |this, cx| {
                        if let Ok(view) = &mut this.view {
                            view.frames.invalidate();
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let view =
            Self::attach(options, window, tx).map_err(|error| (error, editor::load_memory().theme));
        Self {
            view,
            focus,
            popup_focus: cx.focus_handle(),
            tab: Tab::Inspector,
            collapsed: Default::default(),
            panel_width: 352.,
            resizing: false,
            draft: None,
            overlay: None,
            tip: None,
            hover_task: None,
            look: None,
            tick_pending: false,
            origin: Point::default(),
        }
    }

    fn attach(
        options: EditorOptions,
        window: &Window,
        tx: async_channel::Sender<()>,
    ) -> Result<EditorView> {
        let (child, handle) = native::Child::attach(window, tx.clone())?;
        let open_preview = |backends| {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends,
                ..Default::default()
            });
            let surface = instance
                .create_surface(handle.clone())
                .map_err(|e| AppError::InvalidData(e.to_string()))?;
            pollster::block_on(Preview::new(
                instance,
                surface,
                PhysicalSize::new(1, 1),
                welcome_source_map(&options),
            ))
        };
        // Vulkan can initialize successfully yet leave the Win32 child blank.
        // Only probe other drivers if DX12 fails, unless explicitly requested.
        let preview = match wgpu::util::backend_bits_from_env() {
            Some(backends) if backends.is_empty() => {
                return Err(AppError::InvalidArgument(
                    "WGPU_BACKEND inválido. Use dx12 ou vulkan, ou remova a variável.".into(),
                ));
            }
            Some(backends) => open_preview(backends)?,
            None => open_preview(wgpu::Backends::DX12).or_else(|dx12| {
                open_preview(wgpu::Backends::all() - wgpu::Backends::DX12).map_err(|other| {
                    AppError::InvalidData(format!(
                        "Falha ao iniciar o mapa. DirectX 12: {dx12}. Outras APIs: {other}"
                    ))
                })
            })?,
        };
        let direct = options.input.is_some();
        let mut view = EditorView::with_host(child, preview, options, editor::load_memory());
        if view.preview.supports_samples(view.rendering.samples) {
            view.set_samples(view.rendering.samples);
        }
        view.rendering.samples = view.preview.samples;
        view.wake = Some(std::sync::Arc::new(move || {
            let _ = tx.try_send(());
        }));
        if direct {
            view.open_project();
        }
        Ok(view)
    }

    fn release(&mut self) {
        self.resizing = false;
        self.draft = None;
        self.look = None;
        if let Ok(view) = &mut self.view {
            view.preview.input = CameraInput::default();
            view.session.cancel_gesture();
        }
    }

    fn show(&mut self, overlay: Option<Overlay>, cx: &mut Context<Self>) {
        self.release();
        self.tip = None;
        self.hover_task = None;
        self.overlay = overlay;
        cx.notify();
    }

    fn key(&mut self, key: &str, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if down && key == "tab" {
            self.release();
            let backward = window.modifiers().shift;
            if self.overlay.is_some() && !self.popup_focus.contains_focused(window, cx) {
                window.focus(&self.popup_focus, cx);
            }
            let mut first = None;
            loop {
                if backward {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                if self.overlay.is_none() || self.popup_focus.contains_focused(window, cx) {
                    break;
                }
                let current = window.focused(cx);
                if current == first {
                    window.focus(&self.focus, cx);
                    break;
                }
                if first.is_none() {
                    first = current;
                }
            }
            return;
        }
        if down && key == "escape" && self.overlay.is_some() {
            self.execute(Command::Dismiss, window, cx);
            return;
        }
        if self.overlay.is_some() {
            return;
        }
        let Ok(view) = &mut self.view else {
            return;
        };
        if down && window.modifiers().control {
            let action = match key {
                "s" => Command::Save,
                "o" => Command::Open,
                "z" => Command::Undo,
                "y" => Command::Redo,
                _ => return,
            };
            self.execute(action, window, cx);
            return;
        }
        if !view.session.loaded
            || view.loading.is_project_loading()
            || (down && !self.focus.is_focused(window))
        {
            return;
        }
        let code = match key {
            "w" => KeyCode::KeyW,
            "a" => KeyCode::KeyA,
            "s" => KeyCode::KeyS,
            "d" => KeyCode::KeyD,
            "q" => KeyCode::KeyQ,
            "e" => KeyCode::KeyE,
            "up" | "down" if down && view.session.ui.keyboard_height_adjust => {
                self.execute(
                    Command::Step(super::Number::CellHeight, if key == "up" { 1 } else { -1 }),
                    window,
                    cx,
                );
                return;
            }
            "home" if down => {
                view.preview.camera.reset(view.preview.source_map.bounds);
                cx.notify();
                return;
            }
            "escape" if down => {
                view.session.clear_active_selection();
                cx.notify();
                return;
            }
            _ => return,
        };
        let input = &mut view.preview.input;
        if down && !window.modifiers().control {
            if input.pressed.is_empty() {
                view.preview.last_frame = Instant::now();
            }
            input.pressed.insert(code);
        } else {
            input.pressed.remove(&code);
        }
        cx.notify();
    }

    // Apply each raw delta in the button mode under which it arrived.
    fn drain_motion(view: &mut View, look: Option<&native::Look>) {
        if let Some(look) = look {
            let (x, y) = look.delta();
            view.preview
                .input
                .apply_mouse_motion(&mut view.preview.camera, x, y);
        }
    }

    fn pointer_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlay.is_some() {
            self.show(None, cx);
            return;
        }
        window.focus(&self.focus, cx);
        let Ok(view) = &mut self.view else {
            return;
        };
        if view.loading.is_project_loading() {
            return;
        }
        Self::drain_motion(view, self.look.as_ref());
        let right = event.button == MouseButton::Right;
        if right {
            match native::Look::begin(window) {
                Ok(look) => self.look = Some(look),
                Err(error) => {
                    view.session.ui.status = error.to_string();
                    self.release();
                    cx.notify();
                    return;
                }
            }
        }
        view.preview
            .input
            .set_button(&mut view.session, right, true);
        if !right && !view.preview.input.uses_left_for_vertical_navigation() {
            let hit = if event.modifiers.shift || event.modifiers.control {
                view.hit(event.position, self.origin, window.scale_factor())
            } else {
                None
            };
            view.session
                .begin_selection(hit, event.modifiers.shift, event.modifiers.control);
        }
        cx.notify();
    }

    fn pointer_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(view) = &mut self.view else {
            return;
        };
        Self::drain_motion(view, self.look.as_ref());
        let right = event.button == MouseButton::Right;
        if right {
            self.look = None;
        }
        view.preview
            .input
            .set_button(&mut view.session, right, false);
        if !right && view.session.ui.pending_plain_selection && !view.loading.is_project_loading() {
            let hit = view.hit(event.position, self.origin, window.scale_factor());
            view.session.finish_selection(hit);
        }
        cx.notify();
    }

    // Wait for display ticks without dirtying the whole GPUI tree. Keep one
    // callback outstanding even when multiple input events arrive in a tick.
    fn schedule_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tick_pending || !window.is_visible() || !window.is_window_active() {
            return;
        }
        self.tick_pending = true;
        cx.on_next_frame(window, |this, window, cx| {
            this.tick_pending = false;
            if !window.is_visible() || !window.is_window_active() {
                return;
            }
            let Ok(view) = &mut this.view else { return };
            let moving = !view.preview.input.pressed.is_empty();
            let now = Instant::now();
            if view.frames.due(now) {
                Self::drain_motion(view, this.look.as_ref());
                if moving || view.frames.paint(&view.preview.camera, now) == Paint::Draw {
                    cx.notify();
                    return;
                }
            }
            if moving
                || this.look.is_some()
                || view.frames.paint(&view.preview.camera, now) == Paint::Wait
            {
                this.schedule_tick(window, cx);
            }
        });
    }

    fn frame(
        &mut self,
        bounds: Bounds<Pixels>,
        cover: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if !window.is_visible() {
            return Ok(());
        }
        self.origin = bounds.origin;
        let Ok(view) = &mut self.view else {
            return Ok(());
        };
        let factor = window.scale_factor();
        let extent = window.viewport_size();
        let rect = super::viewport_pixels(
            super::Viewport {
                x: bounds.origin.x.into(),
                y: bounds.origin.y.into(),
                w: bounds.size.width.into(),
                h: bounds.size.height.into(),
            },
            factor,
            [
                (f32::from(extent.width) * factor).round() as u32,
                (f32::from(extent.height) * factor).round() as u32,
            ],
        );
        let area = RECT {
            left: rect.x as i32,
            top: rect.y as i32,
            right: rect.right() as i32,
            bottom: rect.bottom() as i32,
        };
        view.host.layout(area, cover.map(|b| physical(b, factor)))?;
        let width = (area.right - area.left).max(0) as u32;
        let height = (area.bottom - area.top).max(0) as u32;
        if width == 0 || height == 0 {
            return Ok(());
        }
        let size = PhysicalSize::new(width, height);
        if size != view.preview.size {
            view.preview.resize(size);
            view.frames.invalidate();
        }
        view.viewport = super::Viewport {
            w: width as f32,
            h: height as f32,
            ..Default::default()
        };
        if view.session.overlay_dirty && !view.session.ui.filters.hide_all_blocks {
            view.frames.invalidate();
        }
        let started = Instant::now();
        match view.frames.paint(&view.preview.camera, started) {
            Paint::Idle => return Ok(()),
            Paint::Wait => {
                self.schedule_tick(window, cx);
                return Ok(());
            }
            Paint::Draw => {}
        }
        let output = match view.preview.surface.get_current_texture() {
            Ok(output) => output,
            Err(error) => {
                match error {
                    wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost => {
                        view.preview.resize(size);
                    }
                    wgpu::SurfaceError::Timeout => {}
                    wgpu::SurfaceError::OutOfMemory => {
                        return Err(AppError::InvalidData(error.to_string()));
                    }
                }
                view.frames.surface_error = Some(error);
                window.request_animation_frame();
                return Ok(());
            }
        };
        let target = output.texture.create_view(&Default::default());
        let mut encoder = view
            .preview
            .device
            .create_command_encoder(&Default::default());
        view.draw_scene(&mut encoder, &target, view.viewport);
        view.preview.queue.submit([encoder.finish()]);
        output.present();
        view.frames
            .presented(view.preview.camera, started, view.rendering.fps);
        Ok(())
    }
}

impl View {
    fn hit(
        &self,
        at: Point<Pixels>,
        origin: Point<Pixels>,
        factor: f32,
    ) -> Option<super::LayerAddress> {
        if self.session.ui.filters.hide_all_blocks {
            return None;
        }
        let x = f32::from(at.x) * factor - (f32::from(origin.x) * factor).round();
        let y = f32::from(at.y) * factor - (f32::from(origin.y) * factor).round();
        self.pick_in(self.viewport, [x, y])
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = match &mut self.view {
            Ok(view) => view,
            Err((error, theme)) => {
                let p = Palette::from(*theme);
                return div()
                    .size_full()
                    .bg(p.bg)
                    .text_color(p.error)
                    .child(error.to_string())
                    .into_any_element();
            }
        };
        let theme = view.session.ui.theme;
        let p = Palette::from(theme);
        let root = column()
            .size_full()
            .bg(p.bg)
            .text_color(p.text)
            .font_family("Inter")
            .text_size(px(13.))
            .line_height(px(20.))
            .track_focus(&self.focus);
        let replacing = view.loading.is_project_loading();
        view.poll_loading();
        if replacing && !view.loading.is_project_loading() {
            if view.session.ui.pending_flavour.is_some() {
                self.show(Some(Overlay::Flavour), cx);
                window.focus(&self.focus, cx);
            } else if view.session.project_error.is_none() {
                self.tab = Tab::Inspector;
                view.preview.input = CameraInput::default();
            }
        }
        let view = self.view.as_mut().expect("attached viewport");
        let active = window.is_visible() && window.is_window_active();
        let preview = &mut view.preview;
        let moving = active && !preview.input.pressed.is_empty();
        if moving {
            if window.modifiers().shift {
                preview.input.pressed.insert(KeyCode::Shift);
            }
            preview.input.update_camera(
                &mut preview.camera,
                preview.last_frame.elapsed().as_secs_f32().min(0.1),
            );
            preview.input.pressed.remove(&KeyCode::Shift);
            preview.last_frame = Instant::now();
        }
        if active && (moving || self.look.is_some()) {
            self.schedule_tick(window, cx);
        }
        let width = f32::from(window.viewport_size().width);
        let panel_width = self.panel_width.min((width - 396.).max(320.));
        let view = self.view.as_ref().expect("attached viewport");
        let popup = chrome::popup(self, view, window, cx);
        let cover = popup.as_ref().map(|(b, _)| *b);
        let this = cx.entity();
        let map = div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pointer_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::pointer_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::pointer_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::pointer_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::pointer_up))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::pointer_up))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                if this.overlay.is_some() {
                    return;
                }
                if let Ok(view) = &mut this.view {
                    let amount = match event.delta {
                        ScrollDelta::Lines(p) => p.y,
                        ScrollDelta::Pixels(p) => f32::from(p.y) / 50.,
                    };
                    let camera = &mut view.preview.camera;
                    camera.position = add(
                        camera.position,
                        scale(camera.forward(), camera.speed * 0.12 * amount),
                    );
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        this.update(cx, |this, cx| {
                            if let Err(error) = this.frame(bounds, cover, window, cx) {
                                this.release();
                                this.view = Err((error, theme));
                                cx.notify();
                            }
                        });
                    },
                )
                .size_full(),
            );
        let root = root
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.end_drag(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.end_drag(window, cx)),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.key(&event.keystroke.key, true, window, cx)
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, window, cx| {
                this.key(&event.keystroke.key, false, window, cx)
            }))
            .child(chrome::header(view, window, cx));
        let root = if !view.session.loaded {
            root.child(project::welcome(view, window, cx))
        } else {
            root.child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .mx_3()
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .bg(p.well)
                            .rounded(px(9.))
                            .child(workspace::toolbar(view, width - panel_width - 32., cx))
                            .child(map),
                    )
                    .child(self.split(p, cx))
                    .child(self.panel(view, panel_width, cx)),
            )
            .child(workspace::status(view, width, cx))
        };
        root.when(self.overlay.is_some(), |b| {
            b.child(div().absolute().size_full().occlude().on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.execute(Command::Dismiss, window, cx)),
            ))
        })
        .children(popup.map(|(_, element)| element))
        .into_any_element()
    }
}
