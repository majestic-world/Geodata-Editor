use super::{
    super::{
        BrushAnchor, Direction, EditableBlockType, LayerAddress, NSWE_PRESET_MASKS, Number,
        editor_active_selection_count, nswe_preset_tooltip,
    },
    workspace::{caption, check, toggle},
    *,
};
use gpui::{Div, Rgba, Svg, svg};
use std::sync::LazyLock;

fn compass(mask: u8, size: f32, color: Rgba) -> Svg {
    static GLYPHS: LazyLock<[String; 16]> = LazyLock::new(|| {
        std::array::from_fn(|mask| {
            let mut path = String::from("M11 12h2M12 11v2");
            for (direction, arrow, stop) in [
                (Direction::North, "M12 8V2M9 5l3-3 3 3", "M8 4h8"),
                (Direction::South, "M12 16v6M9 19l3 3 3-3", "M8 20h8"),
                (Direction::West, "M8 12H2M5 9l-3 3 3 3", "M4 8v8"),
                (Direction::East, "M16 12h6M19 9l3 3-3 3", "M20 8v8"),
            ] {
                path.push_str(if mask as u8 & direction.bit() != 0 {
                    arrow
                } else {
                    stop
                });
            }
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="none" stroke="black" stroke-width="1.65" stroke-linejoin="round" stroke-linecap="round" d="{path}"/></svg>"#
            )
        })
    });
    svg()
        .data(GLYPHS[usize::from(mask & 15)].as_bytes())
        .size(px(size))
        .text_color(color)
}

impl Workspace {
    pub(super) fn inspector(&self, view: &View, cx: &mut Context<Self>) -> Div {
        let session = &view.session;
        let ui = &session.ui;
        let p = Palette::from(ui.theme);
        let point = ui.selected;
        let count = editor_active_selection_count(ui);
        let layers = session.document.layer_count(point.x, point.y).unwrap_or(0);
        let cell = session.document.cell(point);
        let mask = cell.map(|v| v.nswe);
        column()
            .child(self.section(view, "Seleção", Icon::Target, cx, |cx| {
                column()
                    .gap_2()
                    .child(
                        row()
                            .gap_2()
                            .child(self.numeric(view, Number::X, "Geo X", cx))
                            .child(self.numeric(view, Number::Y, "Geo Y", cx))
                            .child(self.numeric(view, Number::Layer, "Camada", cx)),
                    )
                    .child(
                        row()
                            .justify_between()
                            .child(caption(
                                p,
                                match count {
                                    0 => "Clique no mapa ou informe Geo X/Y".into(),
                                    1 => "1 célula selecionada".into(),
                                    _ => format!("{count} células selecionadas"),
                                },
                            ))
                            .when(count > 0, |b| {
                                b.child(
                                    Button::new("clear", Command::Clear, "Limpar")
                                        .hint("Limpar seleção  Esc")
                                        .draw(view, cx)
                                        .h(px(24.))
                                        .px_2()
                                        .text_size(px(12.)),
                                )
                            }),
                    )
            }))
            .child(self.section(view, "Pincel", Icon::Grid, cx, |cx| {
                column()
                    .gap_2()
                    .child(
                        row()
                            .gap_2()
                            .child(self.numeric(view, Number::BrushWidth, "Largura", cx))
                            .child(self.numeric(view, Number::BrushHeight, "Altura do pincel", cx)),
                    )
                    .child(row().gap_1().children(
                        [BrushAnchor::Left, BrushAnchor::Center, BrushAnchor::Right].map(
                            |anchor| {
                                Button::new(anchor.label(), Command::Anchor(anchor), anchor.label())
                                    .hint(anchor.description())
                                    .style(toggle(ui.brush_anchor == anchor))
                                    .draw(view, cx)
                                    .flex_1()
                                    .px_1()
                                    .h(px(28.))
                            },
                        ),
                    ))
            }))
            .child(
                self.section(view, "Camadas e altura", Icon::Layers, cx, |cx| {
                    column()
                        .gap_2()
                        .when(cell.is_none(), |b| {
                            b.child(
                                caption(p, "A camada visível não existe nesta coluna.")
                                    .text_color(p.error),
                            )
                        })
                        .child(row().flex_wrap().gap_1().children((0..layers).map(|index| {
                            let address = LayerAddress::new(point.x, point.y, index);
                            let height = session
                                .document
                                .cell(address)
                                .map(|v| v.height.to_string())
                                .unwrap_or_else(|| "—".into());
                            Button::new(
                                format!("layer-{index}"),
                                Command::Layer(index),
                                format!("L{index}  {height}"),
                            )
                            .style(toggle(index == ui.visible_layer))
                            .draw(view, cx)
                            .h(px(27.))
                            .px_2()
                            .font_family(MONO)
                            .text_size(px(12.))
                        })))
                        .child(
                            row()
                                .gap_2()
                                .items_end()
                                .child(self.numeric(
                                    view,
                                    Number::CellHeight,
                                    "Altura da célula",
                                    cx,
                                ))
                                .child(div().flex_1().child(check(
                                    view,
                                    "arrows",
                                    "Usar ↑ e ↓",
                                    Command::Arrows,
                                    ui.keyboard_height_adjust,
                                    cx,
                                ))),
                        )
                }),
            )
            .child(
                self.section(view, "Passabilidade", Icon::Compass, cx, |cx| {
                    let mut grid = column().gap_1().child(
                        row()
                            .gap_3()
                            .pb_1()
                            .children(mask.map(|mask| compass(mask, 35., p.gold)))
                            .child(
                                column()
                                    .child(div().font_family(MONO).text_color(p.gold).child(
                                        mask.map_or_else(
                                            || "Sem camada".into(),
                                            |m| format!("NSWE  {m:04b}"),
                                        ),
                                    ))
                                    .child(caption(p, "Seta: aberto   ·   Traço: bloqueado")),
                            ),
                    );
                    for masks in NSWE_PRESET_MASKS.chunks_exact(4) {
                        grid = grid.child(row().gap_1().children(masks.iter().map(|&value| {
                            let selected = mask == Some(value) && count > 0;
                            Button::new(
                                format!("mask-{value}"),
                                Command::Edit(EditorAction::ApplyPreset(value)),
                                "",
                            )
                            .hint(nswe_preset_tooltip(value))
                            .style(if selected {
                                Kind::Selected
                            } else {
                                Kind::Secondary
                            })
                            .draw(view, cx)
                            .flex_1()
                            .h(px(38.))
                            .when(selected, |b| b.border_color(p.gold))
                            .child(compass(
                                value,
                                25.,
                                if selected { p.gold } else { p.text },
                            ))
                        })));
                    }
                    grid
                }),
            )
            .child(self.section(view, "Bloco", Icon::Cube, cx, |cx| {
                let (bx, by) = (point.x / 8, point.y / 8);
                let current = session.document.block_type(bx, by);
                let changed = session.document.is_block_dirty(bx, by);
                column()
                    .gap_2()
                    .child(
                        row()
                            .justify_between()
                            .child(caption(p, format!("Bloco {bx}, {by}")))
                            .child(
                                caption(p, if changed { "Alterado" } else { "Original" })
                                    .text_color(if changed { p.gold } else { p.muted }),
                            ),
                    )
                    .child(
                        row().gap_1().children(
                            [
                                EditableBlockType::Simple,
                                EditableBlockType::Complex,
                                EditableBlockType::Multilayer,
                            ]
                            .map(|kind| {
                                let label = format!("{kind:?}");
                                Button::new(
                                    label.clone(),
                                    Command::Edit(EditorAction::Convert(kind)),
                                    label,
                                )
                                .style(toggle(current == Some(kind)))
                                .draw(view, cx)
                                .px_1()
                                .flex_1()
                            }),
                        ),
                    )
                    .child(
                        Button::new("block", Command::Block, "Selecionar bloco 8 × 8")
                            .icon(Icon::Grid)
                            .style(Kind::Secondary)
                            .draw(view, cx),
                    )
                    .child(
                        Button::new(
                            "restore",
                            Command::Edit(EditorAction::RestoreBlock),
                            "Restaurar bloco-base",
                        )
                        .hint("Descartar apenas as alterações deste bloco")
                        .style(Kind::Danger)
                        .draw(view, cx),
                    )
            }))
    }
}
