use std::time::Duration;

use gpui::{Animation, AnimationExt, AnyElement, Div, SharedString, WindowControlArea};

use super::super::{BrushAnchor, Number, ProjectPicker};
use super::{style::*, *};
use crate::editor::{EditorTheme, MapType};

#[derive(Clone, Copy)]
pub(super) enum Command {
    Menu,
    Help,
    Dismiss,
    Open,
    Load,
    Pick(ProjectPicker),
    Variant(MapType),
    Accept,
    Save,
    Undo,
    Redo,
    Theme,
    Textures,
    FrameLimit(u32),
    Samples(u32),
    CacheBudget(u32),
    Tab(Tab),
    Section(&'static str),
    Show(workspace::Display),
    Home,
    Step(Number, i32),
    Edit(EditorAction),
    Anchor(BrushAnchor),
    Arrows,
    Layer(usize),
    Block,
    Clear,
    Status,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Kind {
    #[default]
    Quiet,
    Secondary,
    Primary,
    Selected,
    Danger,
}

pub(super) struct Button {
    id: SharedString,
    pub(super) action: Command,
    label: SharedString,
    icon: Option<Icon>,
    hint: Option<SharedString>,
    kind: Kind,
}

impl Button {
    pub(super) fn new(
        id: impl Into<SharedString>,
        action: Command,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            action,
            label: label.into(),
            icon: None,
            hint: None,
            kind: Kind::Quiet,
        }
    }
    pub(super) fn style(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }
    pub(super) fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    pub(super) fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    pub(super) fn draw(self, view: &View, cx: &mut Context<Workspace>) -> gpui::Stateful<Div> {
        let p = Palette::from(view.session.ui.theme);
        let action = self.action;
        let enabled = view.enabled(action);
        let (background, foreground, border) = match self.kind {
            Kind::Quiet => (gpui::rgba(0), p.text, gpui::rgba(0)),
            Kind::Secondary => (p.panel, p.text, p.line),
            Kind::Selected => (p.selected, p.text, p.selected),
            Kind::Primary => (p.text, p.well, p.text),
            Kind::Danger => (p.panel, p.error, p.line),
        };
        let name = self.hint.clone().unwrap_or_else(|| self.label.clone());
        let mut button = row()
            .id(self.id)
            .flex_none()
            .justify_center()
            .gap_2()
            .h(px(32.))
            .rounded(px(5.))
            .border_1()
            .border_color(border)
            .bg(background)
            .text_color(foreground)
            .aria_label(name)
            .when(self.label.is_empty(), |b| b.w(px(32.)))
            .when(!self.label.is_empty(), |b| b.px_3())
            .children(self.icon.map(|icon| icon.draw(16.).text_color(foreground)))
            .when(!self.label.is_empty(), |b| b.child(self.label));
        if let Some(hint) = self.hint {
            button = button.on_hover(cx.listener(move |this, over: &bool, window, cx| {
                this.tooltip(*over, hint.clone(), window, cx)
            }));
        }
        if !enabled {
            return button.opacity(0.42);
        }
        button
            .focusable()
            .tab_stop(true)
            .focus_visible(move |b| b.border_color(p.gold))
            .cursor_pointer()
            .hover(move |b| {
                if self.kind == Kind::Primary {
                    b.opacity(0.85)
                } else {
                    b.bg(p.hover).border_color(p.selected)
                }
            })
            .active(move |b| b.bg(p.selected).text_color(p.text))
            .on_click(cx.listener(move |this, _, window, cx| this.execute(action, window, cx)))
    }
}

impl View {
    pub(super) fn enabled(&self, action: Command) -> bool {
        let ready = self.session.loaded && !self.loading.is_project_loading();
        match action {
            Command::Undo => ready && self.session.document.undo_label().is_some(),
            Command::Redo => ready && self.session.document.redo_label().is_some(),
            Command::Save => ready,
            Command::Open | Command::Load | Command::Pick(_) | Command::Variant(_) => {
                !self.loading.is_busy()
                    && self.session.picker.is_none()
                    && self.session.ui.pending_flavour.is_none()
            }
            Command::Step(Number::CellHeight, _) | Command::Edit(_) | Command::Clear => {
                ready && !self.session.ui.selection_hidden
            }
            Command::Step(_, _)
            | Command::Anchor(_)
            | Command::Arrows
            | Command::Layer(_)
            | Command::Block => ready,
            Command::Textures => {
                self.session.loaded && (ready || self.session.ui.filters.textured_view)
            }
            Command::Samples(n) => !self.loading.is_busy() && self.preview.supports_samples(n),
            Command::Home => ready,
            Command::Show(item) => ready && self.display_enabled(item),
            _ => true,
        }
    }
}

impl Workspace {
    pub(super) fn tooltip(
        &mut self,
        over: bool,
        text: SharedString,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.hover_task = None;
        if !over {
            if self.tip.take().is_some() {
                cx.notify();
            }
            return;
        }
        if self.overlay.is_some() || self.look.is_some() {
            return;
        }
        let at = window.mouse_position();
        self.hover_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(380))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.tip = Some((at, text));
                cx.notify()
            });
        }));
    }

    pub(super) fn execute(&mut self, action: Command, window: &mut Window, cx: &mut Context<Self>) {
        if !self.view.as_ref().is_ok_and(|view| view.enabled(action)) {
            return;
        }
        let open_menu = self.overlay != Some(Overlay::Menu);
        self.show(None, cx);
        let Ok(view) = &mut self.view else { return };
        let previous = view.rendering;
        match action {
            Command::Menu => self.overlay = open_menu.then_some(Overlay::Menu),
            Command::Help => self.overlay = Some(Overlay::Help),
            Command::Status => {
                let preview = &view.preview;
                let gpu = &preview.adapter_info;
                let frame = match &view.frames.surface_error {
                    Some(error) => format!("Falha ao obter quadro: {error:?}"),
                    None if view.frames.displayed.is_some() => {
                        "Quadro enviado para exibição".into()
                    }
                    None => "Aguardando o primeiro quadro".into(),
                };
                let message = format!(
                    "{}\n\nMapa: {} · {} × {} · MSAA {}×\nGPU: {}\n{}",
                    view.session.ui.status,
                    gpu.backend.to_str(),
                    view.viewport.width() as u32,
                    view.viewport.height() as u32,
                    preview.samples,
                    gpu.name,
                    frame,
                );
                self.overlay = Some(Overlay::Status(message.into()));
            }
            Command::Dismiss => {
                view.session.resolve_flavour(false);
            }
            Command::Accept => {
                if view.session.resolve_flavour(true) {
                    view.open_project();
                }
            }
            Command::Open => {
                if view.session.loaded {
                    self.tab = Tab::Project;
                } else {
                    self.pick_path(ProjectPicker::Geodata, window, cx);
                }
            }
            Command::Load => view.open_project(),
            Command::Pick(kind) => self.pick_path(kind, window, cx),
            Command::Variant(kind) => {
                view.session.ui.map_type = kind;
                view.session.project_error = None;
            }
            Command::Save => {
                view.session.apply(EditorAction::Save);
                self.overlay = Some(Overlay::Status(view.session.ui.status.clone().into()));
            }
            Command::Layer(layer) => view.session.number(Number::Layer, layer as i32),
            Command::Step(field, step) => view
                .session
                .number(field, view.session.value(field) + field.step() * step),
            Command::Arrows => view.session.ui.keyboard_height_adjust ^= true,
            Command::Block => {
                view.session.select_current_block_cells();
            }
            Command::Anchor(anchor) => view.session.ui.brush_anchor = anchor,
            Command::Clear => view.session.clear_active_selection(),
            Command::Edit(edit) => view.session.apply(edit),
            Command::Undo => view.session.apply(EditorAction::Undo),
            Command::Redo => view.session.apply(EditorAction::Redo),
            Command::Theme => {
                view.session.ui.theme = view.session.ui.theme.toggled();
                if let Err(error) = view.persist_memory() {
                    view.session.ui.status = format!("Falha ao guardar o tema: {error}");
                }
            }
            Command::FrameLimit(fps) => {
                view.rendering.fps = fps;
                view.frames.reset_limit();
            }
            Command::Samples(n) => {
                if n != view.preview.samples {
                    view.set_samples(n);
                    view.rendering.samples = view.preview.samples;
                    view.frames.invalidate();
                }
            }
            Command::CacheBudget(mib) => {
                view.rendering.cache_mib = mib;
                view.trim_texture_cache();
            }
            Command::Home => view.preview.camera.reset(view.preview.source_map.bounds),
            Command::Tab(tab) => self.tab = tab,
            Command::Section(title) => {
                if !self.collapsed.remove(title) {
                    self.collapsed.insert(title);
                }
            }
            Command::Show(item) => view.toggle_display(item),
            Command::Textures => {
                view.session.ui.filters.textured_view = !view.session.ui.filters.textured_view;
                if view.session.ui.filters.textured_view {
                    view.enable_textured_view();
                } else {
                    view.trim_texture_cache();
                }
                view.frames.invalidate();
            }
        }
        if let Ok(view) = &mut self.view
            && view.rendering != previous
            && let Err(error) = view.persist_memory()
        {
            view.session.ui.status = format!("Falha ao guardar o desempenho: {error}");
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }
}

pub(super) fn header(view: &View, window: &Window, cx: &mut Context<Workspace>) -> Div {
    let theme = view.session.ui.theme;
    let p = Palette::from(theme);
    let wide = window.viewport_size().width > px(1020.);
    let name = view
        .session
        .document
        .original_path()
        .and_then(|path| path.file_name())
        .unwrap_or_default()
        .to_string_lossy();
    let modified = view.session.document.has_unsaved_changes();
    let loaded = view.session.loaded;
    let controls = [
        (WindowControlArea::Min, Icon::Min, "Minimizar"),
        (
            WindowControlArea::Max,
            if window.is_maximized() {
                Icon::Restore
            } else {
                Icon::Max
            },
            if window.is_maximized() {
                "Restaurar"
            } else {
                "Maximizar"
            },
        ),
        (WindowControlArea::Close, Icon::Close, "Fechar"),
    ];
    row()
        .h(px(54.))
        .flex_none()
        .pl_3()
        .gap_1()
        .bg(p.bg)
        .child(
            div()
                .pl_2()
                .text_color(p.gold)
                .child(Icon::Layers.draw(23.).text_color(p.gold)),
        )
        .child(
            Button::new("menu", Command::Menu, "Geodata Editor")
                .hint("Menu do aplicativo")
                .draw(view, cx)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_size(px(15.))
                .child(Icon::Down.draw(13.).text_color(p.muted)),
        )
        .when(wide, |b| {
            b.child(
                div()
                    .text_color(p.muted)
                    .text_size(px(12.))
                    .child(concat!("v", env!("CARGO_PKG_VERSION"))),
            )
        })
        .child(
            row()
                .h_full()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .window_control_area(WindowControlArea::Drag)
                .when(loaded, |b| {
                    b.child(divider(p)).child(
                        div()
                            .truncate()
                            .text_color(if modified { p.gold } else { p.text })
                            .child(format!("{}{}", if modified { "●  " } else { "" }, name)),
                    )
                }),
        )
        .when(loaded, |b| {
            b.child(
                Button::new("open", Command::Open, if wide { "Abrir" } else { "" })
                    .icon(Icon::Open)
                    .hint("Abrir projeto  Ctrl+O")
                    .draw(view, cx),
            )
            .child(
                Button::new("undo", Command::Undo, "")
                    .icon(Icon::Undo)
                    .hint("Desfazer  Ctrl+Z")
                    .draw(view, cx),
            )
            .child(
                Button::new("redo", Command::Redo, "")
                    .icon(Icon::Redo)
                    .hint("Refazer  Ctrl+Y")
                    .draw(view, cx),
            )
            .child(
                Button::new("save", Command::Save, "Salvar")
                    .style(Kind::Primary)
                    .icon(Icon::Save)
                    .hint("Salvar  Ctrl+S")
                    .draw(view, cx),
            )
            .child(divider(p))
        })
        .child(
            Button::new("theme", Command::Theme, "")
                .icon(if theme == EditorTheme::Dark {
                    Icon::Sun
                } else {
                    Icon::Moon
                })
                .hint(format!("Tema {}", theme.toggled().label()))
                .draw(view, cx),
        )
        .child(divider(p))
        .child(
            row()
                .h_full()
                .children(controls.into_iter().map(|(area, icon, label)| {
                    row()
                        .id(label)
                        .h_full()
                        .w(px(44.))
                        .justify_center()
                        .aria_label(label)
                        .window_control_area(area)
                        .hover(move |b| {
                            if label == "Fechar" {
                                b.bg(rgb(0xbc3030)).text_color(rgb(0xffffff))
                            } else {
                                b.bg(p.hover)
                            }
                        })
                        .on_hover(cx.listener(move |this, over: &bool, w, cx| {
                            this.tooltip(*over, label.into(), w, cx)
                        }))
                        .child(icon.draw(15.).text_color(p.text))
                })),
        )
}

pub(super) fn popup(
    workspace: &Workspace,
    view: &View,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> Option<(Bounds<Pixels>, AnyElement)> {
    let p = Palette::from(view.session.ui.theme);
    let width = f32::from(window.viewport_size().width);
    let height = f32::from(window.viewport_size().height);
    let (x, y, w, h, body) = match workspace.overlay.as_ref() {
        Some(Overlay::Menu) => {
            let mut menu = column().p_2();
            for (group, id, label, shortcut, action, icon) in [
                (
                    "Projeto",
                    "menu-open",
                    "Abrir projeto",
                    "Ctrl+O",
                    Command::Open,
                    Icon::Open,
                ),
                (
                    "",
                    "menu-save",
                    "Salvar",
                    "Ctrl+S",
                    Command::Save,
                    Icon::Save,
                ),
                (
                    "Edição",
                    "menu-undo",
                    "Desfazer",
                    "Ctrl+Z",
                    Command::Undo,
                    Icon::Undo,
                ),
                (
                    "",
                    "menu-redo",
                    "Refazer",
                    "Ctrl+Y",
                    Command::Redo,
                    Icon::Redo,
                ),
                (
                    "Visualização",
                    "menu-textures",
                    "Texturas",
                    "",
                    Command::Textures,
                    Icon::Cube,
                ),
                (
                    "Ajuda",
                    "menu-help",
                    "Controles do editor",
                    "",
                    Command::Help,
                    Icon::Help,
                ),
            ] {
                if !group.is_empty() {
                    menu = menu.child(
                        div()
                            .px_3()
                            .pt_2()
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child(group),
                    );
                }
                menu = menu.child(
                    Button::new(id, action, label)
                        .icon(icon)
                        .draw(view, cx)
                        .justify_start()
                        .child(div().flex_1())
                        .child(
                            div()
                                .font_family(MONO)
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(shortcut),
                        ),
                );
            }
            (12., 48., 248., 336., menu)
        }
        Some(kind) => {
            let (title,body):(&str, SharedString)=match kind {
                Overlay::Help=>("Controles do editor", "W A S D   Mover   ·   Q / E   Descer / subir   ·   Shift   Acelerar\nBotão direito   Girar   ·   Dois botões   Subir / descer\nRoda   Aproximar / afastar   ·   Home   Restaurar câmera\n\nClique   Pincel   ·   Shift + clique   Alternar célula\nShift + arraste   Retângulo   ·   Ctrl + cliques   Faixa\nEsc   Limpar seleção ou fechar painel\n\nCtrl + O   Abrir   ·   Ctrl + S   Salvar   ·   Ctrl + Z / Y   Histórico".into()),
                Overlay::Status(message)=>("Resultado da operação",message.clone()),
                Overlay::Flavour=>("Variante disponível",view.session.ui.status.clone().into()),
                Overlay::Menu=>unreachable!(),
            };
            let w = 520.;
            let h = if *kind == Overlay::Help { 366. } else { 262. };
            let dialog = column()
                .p_5()
                .size_full()
                .gap_3()
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_size(px(17.))
                        .child(title),
                )
                .child(
                    div()
                        .id("message")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .overflow_x_scroll()
                        .line_height(px(23.))
                        .child(body),
                )
                .child(
                    row()
                        .justify_end()
                        .gap_2()
                        .when(*kind == Overlay::Flavour, |b| {
                            b.child(
                                Button::new("accept", Command::Accept, "Usar variante disponível")
                                    .style(Kind::Primary)
                                    .draw(view, cx),
                            )
                        })
                        .child(
                            Button::new(
                                "dismiss",
                                Command::Dismiss,
                                if *kind == Overlay::Flavour {
                                    "Cancelar"
                                } else {
                                    "Fechar"
                                },
                            )
                            .style(Kind::Secondary)
                            .draw(view, cx),
                        ),
                );
            ((width - w) / 2., (height - h) / 2., w, h, dialog)
        }
        None => {
            let (at, text) = workspace.tip.as_ref()?;
            // Technical paths have no spaces; break them at character boundaries.
            let limit = ((width - 36.).min(560.) / 7.8).max(1.) as usize;
            let mut wrapped = String::with_capacity(text.len());
            let mut columns = 0;
            let mut longest = 0;
            for ch in text.chars() {
                if ch == '\n' || columns == limit {
                    wrapped.push('\n');
                    columns = 0;
                }
                if ch != '\n' {
                    wrapped.push(ch);
                    columns += 1;
                    longest = longest.max(columns);
                }
            }
            let w = (longest as f32 * 7.8 + 24.).max(90.);
            let h = 14. + 20. * wrapped.lines().count() as f32;
            (
                (f32::from(at.x) + 10.).min(width - w - 6.),
                (f32::from(at.y) + 19.).min(height - h - 5.),
                w,
                h,
                div()
                    .px_2()
                    .py_1()
                    .text_size(px(12.))
                    .line_height(px(19.))
                    .font_family(MONO)
                    .child(wrapped),
            )
        }
    };
    let bounds = Bounds::new(gpui::point(px(x), px(y)), size(px(w), px(h)));
    let body = body
        .when(workspace.overlay.is_some(), |b| {
            b.track_focus(&workspace.popup_focus)
        })
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(w))
        .h(px(h))
        .occlude()
        .bg(p.panel)
        .border_1()
        .border_color(p.selected)
        .shadow_md()
        .with_animation(
            "popup",
            Animation::new(Duration::from_millis(120)),
            |b, t| b.opacity(0.75 + t * 0.25),
        );
    Some((bounds, body.into_any_element()))
}
