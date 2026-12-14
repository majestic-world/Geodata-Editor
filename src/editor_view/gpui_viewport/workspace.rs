use super::{super::editor_active_selection_count, *};
use gpui::{AnyElement, CursorStyle, Div, FontWeight, MouseMoveEvent};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Inspector,
    Visual,
    Project,
}

#[derive(Clone, Copy)]
pub(super) enum Display {
    Wire,
    Cull,
    Icons,
    Hide,
    Restricted,
    All,
    Layer,
    Detail(usize),
    Radius(usize),
}

impl View {
    pub(super) fn display_enabled(&self, item: Display) -> bool {
        let ui = &self.session.ui;
        match item {
            Display::Wire | Display::Cull | Display::Hide => true,
            Display::All => !ui.filters.hide_all_blocks && !ui.filters.hide_fully_open_blocks,
            Display::Radius(_) => {
                !ui.filters.hide_all_blocks
                    && !ui.filters.hide_fully_open_blocks
                    && !ui.filters.show_all_open_cells
            }
            _ => !ui.filters.hide_all_blocks,
        }
    }
    pub(super) fn toggle_display(&mut self, item: Display) {
        self.frames.invalidate();
        let ui = &mut self.session.ui;
        match item {
            Display::Wire => self.preview.ui.wireframe ^= true,
            Display::Cull => self.preview.ui.culling ^= true,
            Display::Icons => ui.filters.show_nswe_icons ^= true,
            Display::Hide => ui.filters.hide_all_blocks ^= true,
            Display::Restricted => ui.filters.hide_fully_open_blocks ^= true,
            Display::All => ui.filters.show_all_open_cells ^= true,
            Display::Layer => ui.filters.show_selected_layer_only ^= true,
            Display::Detail(stride) => ui.filters.visual_stride = stride,
            Display::Radius(radius) => ui.filters.open_context_radius = radius,
        }
        if !matches!(
            item,
            Display::Wire | Display::Cull | Display::Icons | Display::Hide
        ) {
            self.session.overlay_dirty = true;
        }
    }
}

pub(super) fn toolbar(view: &View, width: f32, cx: &mut Context<Workspace>) -> Div {
    let ui = &view.session.ui;
    let p = Palette::from(ui.theme);
    let buttons = [
        (
            "Wireframe",
            Icon::Grid,
            Display::Wire,
            view.preview.ui.wireframe,
        ),
        ("Culling", Icon::Eye, Display::Cull, view.preview.ui.culling),
        (
            "NSWE",
            Icon::Compass,
            Display::Icons,
            ui.filters.show_nswe_icons,
        ),
    ];
    let labels = width > 650.;
    let mut bar = row()
        .h(px(44.))
        .px_2()
        .flex_none()
        .gap_1()
        .bg(p.panel)
        .border_b_1()
        .border_color(p.line);
    for (label, icon, item, on) in buttons {
        bar = bar.child(
            Button::new(label, Command::Show(item), if labels { label } else { "" })
                .icon(icon)
                .hint(label)
                .style(toggle(on))
                .draw(view, cx),
        );
    }
    bar.child(
        Button::new(
            "textures",
            Command::Textures,
            if labels { "Texturas" } else { "" },
        )
        .icon(Icon::Cube)
        .hint("Texturas do cliente")
        .style(toggle(ui.filters.textured_view))
        .draw(view, cx),
    )
    .child(div().flex_1())
    .when(view.loading.is_busy() && width > 510., |b| {
        b.child(
            div()
                .text_color(p.gold)
                .child(if view.loading.is_project_loading() {
                    "Carregando projeto…"
                } else {
                    "Preparando texturas…"
                }),
        )
    })
    .child(
        Button::new("home", Command::Home, "")
            .icon(Icon::Target)
            .hint("Restaurar câmera  Home")
            .draw(view, cx),
    )
    .child(
        Button::new("help", Command::Help, "")
            .icon(Icon::Help)
            .hint("Controles do editor")
            .draw(view, cx),
    )
}

pub(super) fn toggle(on: bool) -> Kind {
    if on { Kind::Selected } else { Kind::Quiet }
}

pub(super) fn check(
    view: &View,
    id: &'static str,
    label: &'static str,
    action: Command,
    on: bool,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let p = Palette::from(view.session.ui.theme);
    Button::new(id, action, "")
        .hint(label)
        .draw(view, cx)
        .w_full()
        .px_1()
        .justify_start()
        .child(
            row()
                .size(px(15.))
                .justify_center()
                .border_1()
                .border_color(if on { p.text } else { p.muted })
                .rounded(px(3.))
                .bg(if on { p.text } else { p.well })
                .when(on, |b| b.child(Icon::Check.draw(14.).text_color(p.well))),
        )
        .child(label)
}

pub(super) fn caption(p: Palette, text: impl Into<gpui::SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(p.muted)
        .child(text.into())
}

impl Workspace {
    pub(super) fn section(
        &self,
        view: &View,
        title: &'static str,
        icon: Icon,
        cx: &mut Context<Self>,
        content: impl FnOnce(&mut Context<Self>) -> Div,
    ) -> Div {
        let p = Palette::from(view.session.ui.theme);
        let closed = self.collapsed.contains(title);
        column()
            .flex_none()
            .border_b_1()
            .border_color(p.line)
            .px_3()
            .child(
                Button::new(title, Command::Section(title), "")
                    .hint(title)
                    .draw(view, cx)
                    .w_full()
                    .h(px(40.))
                    .justify_start()
                    .px_1()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon.draw(16.).text_color(p.muted))
                    .child(title)
                    .child(div().flex_1())
                    .child(
                        if closed { Icon::Right } else { Icon::Down }
                            .draw(14.)
                            .text_color(p.muted),
                    ),
            )
            .when(!closed, |b| b.child(content(cx).px_1().pb_4()))
    }
    fn visual(&self, view: &View, cx: &mut Context<Self>) -> Div {
        let ui = &view.session.ui;
        let p = Palette::from(ui.theme);
        column()
            .child(self.section(view, "Geodata", Icon::Layers, cx, |cx| {
                column()
                    .gap_1()
                    .child(check(
                        view,
                        "hide",
                        "Ocultar todos os blocos",
                        Command::Show(Display::Hide),
                        ui.filters.hide_all_blocks,
                        cx,
                    ))
                    .child(check(
                        view,
                        "restricted",
                        "Ocultar blocos 100% livres",
                        Command::Show(Display::Restricted),
                        ui.filters.hide_fully_open_blocks,
                        cx,
                    ))
                    .child(check(
                        view,
                        "all",
                        "Mostrar toda a geodata aberta",
                        Command::Show(Display::All),
                        ui.filters.show_all_open_cells,
                        cx,
                    ))
                    .child(check(
                        view,
                        "layer-only",
                        "Isolar camada selecionada",
                        Command::Show(Display::Layer),
                        ui.filters.show_selected_layer_only,
                        cx,
                    ))
            }))
            .child(
                self.section(view, "Nível de detalhe", Icon::Grid, cx, |cx| {
                    column()
                        .gap_2()
                        .child(caption(p, "Amostragem"))
                        .child(row().gap_1().children([1, 2, 4, 8].map(|n| {
                            Button::new(
                                format!("detail{n}"),
                                Command::Show(Display::Detail(n)),
                                format!("1:{n}"),
                            )
                            .style(toggle(ui.filters.visual_stride == n))
                            .draw(view, cx)
                            .flex_1()
                        })))
                        .child(caption(p, "Raio do contexto aberto · células"))
                        .child(row().gap_1().children([8, 16, 32, 64].map(|n| {
                            Button::new(
                                format!("radius{n}"),
                                Command::Show(Display::Radius(n)),
                                n.to_string(),
                            )
                            .style(toggle(ui.filters.open_context_radius == n))
                            .draw(view, cx)
                            .flex_1()
                        })))
                }),
            )
            .child(self.section(view, "Desempenho", Icon::Compass, cx, |cx| {
                let prefs = view.rendering;
                column()
                    .gap_2()
                    .child(caption(p, "Limite do mapa · FPS"))
                    .child(row().gap_1().children(
                        [(30, "30"), (60, "60"), (120, "120"), (0, "Nativo")].map(
                            |(fps, label)| {
                                Button::new(format!("fps{fps}"), Command::FrameLimit(fps), label)
                                    .style(toggle(prefs.fps == fps))
                                    .draw(view, cx)
                                    .flex_1()
                            },
                        ),
                    ))
                    .child(caption(p, "Suavização de bordas · MSAA"))
                    .child(
                        row().gap_1().children(
                            [(1, "Desligada"), (2, "2×"), (4, "4×")]
                                .into_iter()
                                .filter(|&(n, _)| view.preview.supports_samples(n))
                                .map(|(n, label)| {
                                    Button::new(format!("msaa{n}"), Command::Samples(n), label)
                                        .style(toggle(view.preview.samples == n))
                                        .draw(view, cx)
                                        .flex_1()
                                }),
                        ),
                    )
                    .child(caption(p, "Cache com texturas desligadas · MiB"))
                    .child(row().gap_1().children(
                        [(0, "Sem"), (256, "256"), (512, "512"), (1024, "1024")].map(
                            |(mib, label)| {
                                Button::new(format!("cache{mib}"), Command::CacheBudget(mib), label)
                                    .style(toggle(prefs.cache_mib == mib))
                                    .draw(view, cx)
                                    .flex_1()
                            },
                        ),
                    ))
                    .when_some(view.textured_scene.as_ref(), |col, scene| {
                        let state = if ui.filters.textured_view {
                            "Cena ativa"
                        } else {
                            "Em cache"
                        };
                        col.child(caption(
                            p,
                            format!("{state} · ≈ {} MiB", scene.resident_bytes.div_ceil(1 << 20)),
                        ))
                    })
            }))
    }
    pub(super) fn panel(&self, view: &View, width: f32, cx: &mut Context<Self>) -> Div {
        let p = Palette::from(view.session.ui.theme);
        let tabs = row()
            .h(px(44.))
            .flex_none()
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(p.line)
            .children(
                [
                    (Tab::Inspector, "Inspector"),
                    (Tab::Visual, "Visualização"),
                    (Tab::Project, "Projeto"),
                ]
                .map(|(tab, label)| {
                    Button::new(label, Command::Tab(tab), label)
                        .style(toggle(self.tab == tab))
                        .draw(view, cx)
                        .px_2()
                        .flex_1()
                }),
            );
        let (id, content) = match self.tab {
            Tab::Visual => ("visual-scroll", self.visual(view, cx)),
            Tab::Project => (
                "project-scroll",
                column()
                    .p_4()
                    .gap_4()
                    .child(project::form(view, true, cx))
                    .child(caption(
                        p,
                        format!("{} pacotes de contexto", view.package_count),
                    )),
            ),
            Tab::Inspector => ("inspector-scroll", self.inspector(view, cx)),
        };
        column()
            .w(px(width))
            .flex_none()
            .h_full()
            .bg(p.panel)
            .rounded(px(9.))
            .overflow_hidden()
            .border_1()
            .border_color(p.line)
            .child(tabs)
            .child(
                div()
                    .id(id)
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .child(content),
            )
    }
    pub(super) fn split(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        row()
            .flex_none()
            .justify_center()
            .w(px(8.))
            .h_full()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(div().w(px(2.)).rounded(px(1.)).h(px(36.)).bg(p.line))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.release();
                    this.resizing = true;
                    cx.notify()
                }),
            )
    }
    pub(super) fn drag(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drag_number(event, cx);
        if self.resizing && event.pressed_button == Some(MouseButton::Left) {
            self.panel_width = (f32::from(window.viewport_size().width - event.position.x) - 16.)
                .clamp(320., 560.);
            cx.notify();
        }
    }
}

pub(super) fn status(view: &View, width: f32, cx: &mut Context<Workspace>) -> AnyElement {
    let ui = &view.session.ui;
    let p = Palette::from(ui.theme);
    let point = ui.selected;
    let camera = camera_location(view.preview.source_map.bounds, view.preview.camera.position);
    let context = format!(
        "{}   Geo {}, {}   L{}",
        view.preview.source_map.name, point.x, point.y, ui.visible_layer
    );
    let details = format!(
        "Bloco {}, {}   ·   {} sel.   ·   {} alterados   ·   Câmera {} {} {}",
        point.x / 8,
        point.y / 8,
        editor_active_selection_count(ui),
        view.session.document.changed_blocks(),
        camera[0],
        camera[1],
        camera[2]
    );
    let color = if ui.status.starts_with("Salvo") {
        p.good
    } else if ui.status.starts_with("Falha")
        || view
            .session
            .project_error
            .as_ref()
            .is_some_and(|(_, message)| message == &ui.status)
    {
        p.error
    } else {
        p.muted
    };
    let hint = format!("{context}\n{details}\n{}", ui.status);
    row()
        .flex_none()
        .h(px(32.))
        .px_3()
        .gap_3()
        .text_size(px(12.))
        .child(div().font_family(MONO).text_color(p.muted).child(context))
        .when(width >= 1120., |b| {
            b.child(div().font_family(MONO).text_color(p.muted).child(details))
        })
        .child(
            Button::new("status", Command::Status, "")
                .hint(hint)
                .draw(view, cx)
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .justify_end()
                .px_1()
                .text_color(color)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(ui.status.lines().next().unwrap_or_default().to_owned()),
                )
                .child(Icon::Right.draw(14.).text_color(color)),
        )
        .into_any_element()
}
