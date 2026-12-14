//! Commit a drag once, on release, so a single gesture is one undo operation.
use super::{super::Number, *};
use gpui::{CursorStyle, Div, MouseMoveEvent};

pub(super) struct Draft {
    field: Number,
    text: String,
    original: i32,
    press: Option<f32>,
    dragged: bool,
    replace: bool,
}

impl Draft {
    fn new(field: Number, value: i32, press: Option<f32>) -> Self {
        Self {
            field,
            text: value.to_string(),
            original: value,
            press,
            dragged: false,
            replace: true,
        }
    }
}

impl Workspace {
    pub(super) fn commit_number(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.take() else {
            return;
        };
        if let Ok(view) = &mut self.view
            && !view.loading.is_project_loading()
            && !draft.replace
            && let Ok(value) = draft.text.parse()
        {
            view.session.number(draft.field, value);
        }
        cx.notify();
    }
    pub(super) fn drag_number(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.draft
            && let Some(start) = draft.press
            && event.pressed_button == Some(MouseButton::Left)
        {
            let steps = ((f32::from(event.position.x) - start) / 4.) as i32;
            if steps != 0 || draft.dragged {
                draft.dragged = true;
                draft.replace = false;
                draft.text = (draft.original + steps * draft.field.step()).to_string();
                cx.notify();
            }
        }
    }
    pub(super) fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.resizing = false;
        if let Some(draft) = &mut self.draft {
            draft.press = None;
            if draft.dragged {
                self.commit_number(cx);
                window.focus(&self.focus, cx);
            }
        }
    }
    fn number_key(
        &mut self,
        field: Number,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if self.overlay.is_some() {
            return;
        }
        let Ok(view) = &self.view else { return };
        if !view.enabled(Command::Step(field, 0)) {
            return;
        }
        if event.keystroke.modifiers.control && matches!(key, "s" | "o" | "z" | "y") {
            // Only Save includes a draft. Committing before Redo would fork the history.
            if key == "s" {
                self.commit_number(cx);
            }
            return;
        }
        cx.stop_propagation();
        let current = view.session.value(field);
        let draft = self
            .draft
            .get_or_insert_with(|| Draft::new(field, current, None));
        match key {
            "escape" => {
                self.draft = None;
                window.focus(&self.focus, cx);
            }
            "tab" | "enter" => {
                self.commit_number(cx);
                if key == "enter" {
                    window.focus(&self.focus, cx);
                } else if event.keystroke.modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
            }
            "up" | "down" => {
                let step = if key == "up" { 1 } else { -1 };
                let value = draft
                    .text
                    .parse::<i32>()
                    .unwrap_or(current)
                    .saturating_add(step * field.step());
                draft.text = value.to_string();
                draft.replace = false;
            }
            "a" if event.keystroke.modifiers.control => draft.replace = true,
            "backspace" | "delete" => {
                if draft.replace || key == "delete" {
                    draft.text.clear();
                } else {
                    draft.text.pop();
                }
                draft.replace = false;
            }
            _ if !event.keystroke.modifiers.control
                && (key.len() == 1 && key.as_bytes()[0].is_ascii_digit()
                    || key == "-" && field == Number::CellHeight) =>
            {
                if draft.replace {
                    draft.text.clear();
                    draft.replace = false;
                }
                if draft.text.len() < 7 && (key != "-" || draft.text.is_empty()) {
                    draft.text.push_str(key);
                }
            }
            _ => return,
        }
        cx.notify();
    }
    pub(super) fn numeric(
        &self,
        view: &View,
        field: Number,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = Palette::from(view.session.ui.theme);
        let enabled = view.enabled(Command::Step(field, 0));
        let value = view.session.value(field);
        let active = self.draft.as_ref().filter(|draft| draft.field == field);
        let text = active.map_or_else(|| value.to_string(), |draft| draft.text.clone());
        let control = |step, icon: Icon, cx: &mut Context<Self>| {
            Button::new(format!("{label}{step}"), Command::Step(field, step), "")
                .hint(format!(
                    "{} {label}",
                    if step == 1 { "Aumentar" } else { "Diminuir" }
                ))
                .draw(view, cx)
                .w(px(23.))
                .h(px(28.))
                .child(icon.draw(13.).text_color(p.muted))
        };
        let mut input = row()
            .id(label)
            .flex_1()
            .h_full()
            .min_w_0()
            .justify_center()
            .aria_label(label)
            .font_family(MONO)
            .border_1()
            .border_color(if active.is_some() { p.gold } else { p.well })
            .rounded(px(3.))
            .child(text);
        if enabled {
            input = input
                .focusable()
                .tab_stop(true)
                .focus_visible(move |b| b.border_color(p.gold))
                .cursor(CursorStyle::ResizeLeftRight)
                .on_key_down(cx.listener(move |this, event, window, cx| {
                    this.number_key(field, event, window, cx)
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.release();
                        this.draft =
                            Some(Draft::new(field, value, Some(f32::from(event.position.x))));
                        cx.notify();
                    }),
                )
                .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                    if this.draft.as_ref().is_some_and(|d| d.field == field) {
                        this.commit_number(cx);
                    }
                }));
        }
        column()
            .gap_1()
            .flex_1()
            .min_w_0()
            .child(workspace::caption(p, label))
            .child(
                row()
                    .w_full()
                    .h(px(32.))
                    .bg(p.well)
                    .border_1()
                    .border_color(p.line)
                    .rounded(px(5.))
                    .child(control(-1, Icon::Min, cx))
                    .child(input)
                    .child(control(1, Icon::Plus, cx)),
            )
    }
}
