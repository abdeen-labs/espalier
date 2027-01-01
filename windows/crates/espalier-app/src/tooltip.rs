// A control's tooltip: a line of secondary text on a small card.

use espalier_theme::Theme;
use gpui::{div, prelude::*, AnimationExt, px, AnyView, App, Context, SharedString, Window};

use crate::style::{card_shadow, sans, ThemeExt};

struct Tooltip {
    theme: Theme,
    text: SharedString,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let d = &t.definition;
        sans(div(), t, 12., 400)
            .max_w(px(320.))
            .px(px(8.))
            .py(px(4.))
            // A pill, or Frost's small card.
            .rounded(px(if d.is_frost() { d.radii.row } else { 14. }))
            .bg(t.col(d.background))
            .border_1()
            .border_color(t.col(d.line))
            .shadow(card_shadow(t))
            .text_color(t.col(if d.is_frost() { d.text2 } else { d.text }))
            .child(self.text.clone())
            .with_animation("tooltip", crate::style::entrance(), |card, at| card.opacity(at))
    }
}

pub fn tooltip(theme: &Theme, text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (theme, text) = (*theme, text.into());
    move |_, cx| cx.new(|_| Tooltip { theme, text: text.clone() }).into()
}
