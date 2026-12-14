use gpui::{AnyElement, Div, FontWeight, fill, point};
use rfd::AsyncFileDialog;

use super::{
    super::{MapType, ProjectPicker, dialog_directory},
    *,
};

struct PathField<'a> {
    id: &'static str,
    title: &'static str,
    value: &'a str,
    empty: &'static str,
    icon: Icon,
}

impl ProjectPicker {
    fn field(self, ui: &super::super::EditorUi) -> PathField<'_> {
        let (id, title, value, empty, icon) = match self {
            ProjectPicker::Client => (
                "client",
                "Pasta do cliente",
                &ui.client_root,
                "Selecionar pasta do Lineage II",
                Icon::Open,
            ),
            ProjectPicker::Geodata => (
                "geodata",
                "Arquivo de geodata",
                &ui.open_path,
                "Selecionar .l2j, .l2g ou _conv.dat",
                Icon::File,
            ),
        };

        PathField {
            id,
            title,
            value,
            empty,
            icon,
        }
    }
}

impl Workspace {
    pub(super) fn pick_path(
        &mut self,
        kind: ProjectPicker,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(view) = &mut self.view else { return };
        if !view.session.begin_picker(kind) {
            return;
        }
        let ui = &view.session.ui;
        let dialog = AsyncFileDialog::new().set_parent(window);
        let PathField { value, title, .. } = kind.field(ui);
        let mut dialog = dialog.set_title(title);
        if let Some(dir) = dialog_directory(value) {
            dialog = dialog.set_directory(dir);
        }
        cx.spawn(async move |this, cx| {
            let file = match kind {
                ProjectPicker::Client => dialog.pick_folder().await,
                ProjectPicker::Geodata => {
                    dialog
                        .add_filter("Geodata (.l2j, .l2g, _conv.dat)", &["l2j", "l2g", "dat"])
                        .pick_file()
                        .await
                }
            };
            let _ = this.update(cx, |this, cx| {
                if let Ok(view) = &mut this.view {
                    view.session
                        .finish_picker(file.map(|file| file.path().to_owned()));
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn path_field(view: &View, kind: ProjectPicker, cx: &mut Context<Workspace>) -> Div {
    let session = &view.session;
    let ui = &session.ui;
    let p = Palette::from(ui.theme);
    let PathField {
        id,
        title,
        value,
        empty,
        icon,
    } = kind.field(ui);
    let error = session.field_error(kind);
    let action = Command::Pick(kind);
    let hint = if value.is_empty() { empty } else { value }.to_owned();
    let field = Button::new(id, action, "")
        .hint(hint.clone())
        .draw(view, cx)
        .w_full()
        .h(px(42.))
        .px_3()
        .bg(p.well)
        .border_color(if error.is_some() { p.error } else { p.line })
        .justify_start()
        .child(icon.draw(17.).text_color(p.muted))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(MONO)
                .truncate()
                .text_ellipsis_middle()
                .text_color(if value.is_empty() { p.muted } else { p.text })
                .child(hint),
        )
        .child(Icon::More.draw(18.).text_color(p.muted));
    column()
        .gap_2()
        .child(div().font_weight(FontWeight::MEDIUM).child(title))
        .child(field)
        .when_some(error, |b, message| {
            b.child(
                div()
                    .text_color(p.error)
                    .text_size(px(12.))
                    .child(message.to_owned()),
            )
        })
}

pub(super) fn form(view: &View, compact: bool, cx: &mut Context<Workspace>) -> Div {
    let ui = &view.session.ui;
    let p = Palette::from(ui.theme);
    let loading = view.loading.is_project_loading();
    let package = view.session.map_package();
    let variants = row().gap_1().p(px(3.)).rounded(px(7.)).bg(p.well).children(
        [MapType::Normal, MapType::Classic].into_iter().map(|kind| {
            Button::new(kind.label(), Command::Variant(kind), kind.label())
                .style(if ui.map_type == kind {
                    Kind::Selected
                } else {
                    Kind::Quiet
                })
                .draw(view, cx)
                .w(px(84.))
                .h(px(28.))
        }),
    );
    let submit = Button::new(
        "load",
        Command::Load,
        if loading {
            "Carregando…"
        } else {
            "Carregar projeto"
        },
    )
    .icon(if loading { Icon::Layers } else { Icon::Arrow })
    .style(Kind::Primary)
    .draw(view, cx)
    .h(px(36.));
    column()
        .gap_4()
        .child(path_field(view, ProjectPicker::Client, cx))
        .child(
            row()
                .justify_between()
                .child("Tipo de mapa")
                .child(variants),
        )
        .child(path_field(view, ProjectPicker::Geodata, cx))
        .child(
            row()
                .gap_2()
                .text_size(px(12.))
                .text_color(p.muted)
                .child(Icon::Cube.draw(15.).text_color(p.muted))
                .child("Pacote esperado")
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .font_family(MONO)
                        .truncate()
                        .text_color(if package.is_some() { p.gold } else { p.muted })
                        .child(
                            package
                                .map(|v| format!("{v}.unr"))
                                .unwrap_or_else(|| "—".into()),
                        ),
                ),
        )
        .child(
            row()
                .pt_4()
                .border_t_1()
                .border_color(p.line)
                .gap_2()
                .justify_end()
                .when(!compact, |b| {
                    b.child(
                        row()
                            .flex_1()
                            .gap_2()
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child(if loading {
                                "Preparando a região e as camadas…"
                            } else {
                                ".l2j   /   .l2g   /   _conv.dat"
                            }),
                    )
                })
                .child(submit),
        )
}

pub(super) fn welcome(view: &View, window: &Window, cx: &mut Context<Workspace>) -> AnyElement {
    let p = Palette::from(view.session.ui.theme);
    let small = window.viewport_size().height < px(650.);
    let dots = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut y = bounds.top();
            while y < bounds.bottom() {
                let mut x = bounds.left();
                while x < bounds.right() {
                    window.paint_quad(fill(Bounds::new(point(x, y), size(px(1.), px(1.))), p.line));
                    x += px(12.);
                }
                y += px(12.);
            }
        },
    )
    .absolute()
    .size_full();
    column()
        .relative()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(dots)
        .child(
            column()
                .id("welcome")
                .max_h_full()
                .overflow_y_scroll()
                .w(px(564.))
                .pb(if small { px(8.) } else { px(56.) })
                .gap_4()
                .child(
                    column()
                        .px_1()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(26.))
                                .line_height(px(36.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Abrir projeto"),
                        )
                        .child(
                            div().text_color(p.muted).text_size(px(14.)).child(
                                "Escolha o cliente e a geodata da região que deseja editar.",
                            ),
                        ),
                )
                .child(
                    div()
                        .bg(p.panel)
                        .border_1()
                        .border_color(p.line)
                        .rounded(px(10.))
                        .p_6()
                        .shadow_sm()
                        .child(form(view, false, cx)),
                ),
        )
        .into_any_element()
}
