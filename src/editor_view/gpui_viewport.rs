//! Single-window editor shell and native viewport routing.
mod chrome;
mod style;
use chrome::{Button, Command, Kind};
use style::{Icon, MONO, Palette, column, row};
mod native;
mod project;

use std::{cell::RefCell, rc::Rc, time::Instant};

use gpui::{
    App, Bounds, Context, FocusHandle, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, QuitMode, ScrollDelta, ScrollEvent, Window, WindowBounds,
    WindowOptions, canvas, div, prelude::*, px, rgb, size,
};
use winit::{dpi::PhysicalSize, keyboard::KeyCode};
use winsafe::RECT;

use super::{
    CameraInput, EditorAction, EditorOptions, EditorView, Preview, add, camera_location, scale,
    welcome_source_map,
};
use crate::{
    editor,
    error::{AppError, Result},
    l2j::Document,
};

pub(super) fn run(options: EditorOptions) -> Result<()> {
    let failure = Rc::new(RefCell::new(None));
    let result = Rc::clone(&failure);
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            if let Err(message) = style::fonts(cx) {
                result.replace(Some(AppError::InvalidData(message)));
                cx.quit();
                return;
            }
            let bounds = Bounds::centered(None, size(px(1437.), px(900.)), cx);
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

#[derive(Clone, Copy, PartialEq)]
enum Overlay {
    Menu,
    Help,
    Status,
    Flavour,
}

type View = EditorView<native::Child>;
struct Workspace {
    view: Result<View>,
    project_panel: bool,
    tip: Option<(Point<Pixels>, gpui::SharedString)>,
    hover_task: Option<gpui::Task<()>>,
    focus: FocusHandle,
    overlay: Option<Overlay>,
    look: Option<native::Look>,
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
                cx.notify();
            }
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
            cx.notify();
        })
        .detach();
        let (tx, rx) = async_channel::bounded(1);
        cx.spawn(async move |this, cx| {
            while rx.recv().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        let view = Self::attach(options, window, tx);
        Self {
            view,
            focus,
            project_panel: false,
            overlay: None,
            tip: None,
            hover_task: None,
            look: None,
            origin: Point::default(),
        }
    }

    fn attach(
        options: EditorOptions,
        window: &Window,
        tx: async_channel::Sender<()>,
    ) -> Result<EditorView<native::Child>> {
        let (child, handle) = native::Child::attach(window, tx.clone())?;
        let instance = wgpu::Instance::default();
        let surface = instance
            .create_surface(handle)
            .map_err(|e| AppError::InvalidData(e.to_string()))?;
        let preview = pollster::block_on(Preview::new(
            instance,
            surface,
            PhysicalSize::new(1, 1),
            welcome_source_map(&options),
            None,
        ))?;
        let direct = options.input.is_some();
        let mut view = EditorView::with_host(
            child,
            preview,
            Document::blank(),
            false,
            0,
            options,
            editor::load_memory(),
        );
        view.wake = Some(std::sync::Arc::new(move || {
            let _ = tx.try_send(());
        }));
        if direct {
            view.open_project();
        }
        Ok(view)
    }

    fn release(&mut self) {
        self.look = None;
        if let Ok(view) = &mut self.view {
            view.preview.input = CameraInput::default();
            view.session.ui.pending_plain_selection = false;
            view.session.ui.rectangle_start = None;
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
            if window.modifiers().shift {
                window.focus_prev(cx)
            } else {
                window.focus_next(cx)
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
        if down && !self.focus.is_focused(window) {
            return;
        }
        let code = match key {
            "w" => KeyCode::KeyW,
            "a" => KeyCode::KeyA,
            "s" => KeyCode::KeyS,
            "d" => KeyCode::KeyD,
            "q" => KeyCode::KeyQ,
            "e" => KeyCode::KeyE,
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
        let input = &mut view.preview.input;
        if event.button == MouseButton::Right {
            match native::Look::begin(window) {
                Ok(look) => self.look = Some(look),
                Err(error) => {
                    view.session.ui.status = error.to_string();
                    self.release();
                    cx.notify();
                    return;
                }
            }
            input.right_pressed = true;
            view.session.ui.pending_plain_selection = false;
        } else {
            input.left_pressed = true;
            view.session.ui.pending_plain_selection = !input.uses_left_for_vertical_navigation();
        }
        input.update_dual_button_navigation();
        cx.notify();
    }

    fn pointer_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(view) = &mut self.view else {
            return;
        };
        let input = &mut view.preview.input;
        if event.button == MouseButton::Right {
            input.right_pressed = false;
            self.look = None;
        } else {
            input.left_pressed = false;
        }
        input.update_dual_button_navigation();
        if event.button == MouseButton::Left
            && std::mem::take(&mut view.session.ui.pending_plain_selection)
            && view.session.loaded
            && !view.loading.is_project_loading()
        {
            let factor = window.scale_factor();
            let x =
                f32::from(event.position.x) * factor - (f32::from(self.origin.x) * factor).round();
            let y =
                f32::from(event.position.y) * factor - (f32::from(self.origin.y) * factor).round();
            if let Some(hit) = view.pick_in(view.viewport, [x, y]) {
                view.session.select_brush_area(hit);
            }
        }
        cx.notify();
    }

    fn frame(
        &mut self,
        bounds: Bounds<Pixels>,
        cover: Option<Bounds<Pixels>>,
        window: &mut Window,
    ) -> Result<()> {
        self.origin = bounds.origin;
        let Ok(view) = &mut self.view else {
            return Ok(());
        };
        let factor = window.scale_factor();
        let area = physical(bounds, factor);
        view.host.layout(area, cover.map(|b| physical(b, factor)))?;
        let width = (area.right - area.left).max(0) as u32;
        let height = (area.bottom - area.top).max(0) as u32;
        if width == 0 || height == 0 {
            return Ok(());
        }
        let size = PhysicalSize::new(width, height);
        if size != view.preview.size {
            view.preview.resize(size);
        }
        view.viewport = super::Viewport {
            w: width as f32,
            h: height as f32,
            ..Default::default()
        };
        let output = match view.preview.surface.get_current_texture() {
            Ok(output) => output,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                view.preview.resize(size);
                window.request_animation_frame();
                return Ok(());
            }
            Err(wgpu::SurfaceError::Timeout) => {
                window.request_animation_frame();
                return Ok(());
            }
            Err(e) => return Err(AppError::InvalidData(e.to_string())),
        };
        let target = output.texture.create_view(&Default::default());
        let mut encoder = view
            .preview
            .device
            .create_command_encoder(&Default::default());
        view.draw_scene(&mut encoder, &target, view.viewport, |_, _| {});
        view.preview.queue.submit([encoder.finish()]);
        output.present();
        Ok(())
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = match &mut self.view {
            Ok(view) => view,
            Err(error) => {
                return div()
                    .size_full()
                    .bg(rgb(0x282828))
                    .text_color(rgb(0xf28b82))
                    .child(error.to_string())
                    .into_any_element();
            }
        };
        let p = Palette::from(view.session.ui.theme);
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
                self.overlay = Some(Overlay::Flavour);
            } else if view.session.invalid_field.is_none() {
                self.project_panel = false;
                view.preview.input = CameraInput::default();
            }
        }
        let preview = &mut view.preview;
        if let Some(look) = &self.look {
            let (x, y) = look.delta();
            preview.input.apply_mouse_motion(&mut preview.camera, x, y);
        }
        let moving = !preview.input.pressed.is_empty();
        if moving {
            if window.modifiers().shift {
                preview.input.pressed.insert(KeyCode::ShiftLeft);
            }
            preview.input.update_camera(
                &mut preview.camera,
                preview.last_frame.elapsed().as_secs_f32().min(0.1),
            );
            preview.input.pressed.remove(&KeyCode::ShiftLeft);
            preview.last_frame = Instant::now();
        }
        if moving || self.look.is_some() || view.probe.is_some() {
            window.request_animation_frame();
        }
        let pos = camera_location(preview.source_map.bounds, preview.camera.position);
        let cell = view.session.ui.selected;
        let info = format!(
            "{}    Geo {}, {}  L{}    Câmera {} {} {}",
            preview.source_map.name, cell.x, cell.y, cell.layer, pos[0], pos[1], pos[2]
        );
        let status = view.session.ui.status.clone();
        let view = self.view.as_ref().expect("attached viewport");
        let popup = chrome::popup(self, view, window, cx);
        let cover = popup.as_ref().map(|(b, _)| *b);
        let this = cx.entity();
        let map = div()
            .flex_1()
            .h_full()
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
                            if let Err(error) = this.frame(bounds, cover, window) {
                                this.release();
                                this.view = Err(error);
                                cx.notify();
                            }
                        });
                    },
                )
                .size_full(),
            );
        let root = root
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
                row().mx_3().gap_2().h(px(42.)).child(
                    Button::new("textures", Command::Textures, "Texturas")
                        .icon(Icon::Cube)
                        .style(if view.session.ui.textured_view {
                            Kind::Selected
                        } else {
                            Kind::Secondary
                        })
                        .draw(view, cx),
                ),
            )
            .child(
                div().flex().flex_1().min_h_0().child(map).child(
                    column()
                        .w(px(352.))
                        .p_4()
                        .bg(p.panel)
                        .when(self.project_panel, |b| {
                            b.child(project::form(view, true, cx))
                        })
                        .child(status),
                ),
            )
            .child(
                row()
                    .px_3()
                    .h(px(34.))
                    .justify_between()
                    .font_family(MONO)
                    .text_size(px(12.))
                    .child(info)
                    .child(Button::new("status", Command::Status, "Resultado").draw(view, cx)),
            )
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
