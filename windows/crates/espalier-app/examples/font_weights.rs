// Draws each bundled family at every weight from 100 to 900, to check that
// the platform's text system picks a face for each weight. "Allo Variable"
// is the name on the Mac; on Windows only the default instance answers to
// it (espalier_theme::fonts::ALLO_FAMILY_ON_WINDOWS).

#![windows_subsystem = "windows"]

use std::borrow::Cow;

use espalier_theme::fonts::{ALLO_FAMILY_ON_WINDOWS, BUNDLED};
use gpui::{div, prelude::*, px, rgb, size, App, Bounds, Context, FontWeight, Window, WindowBounds, WindowOptions};

const FAMILIES: [&str; 5] = ["Allo Variable", ALLO_FAMILY_ON_WINDOWS, "Maple Mono NL", "Geist", "Geist Mono"];

struct Weights;

impl Render for Weights {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().size_full().bg(rgb(0xFFFBF3)).text_color(rgb(0x2B2119)).p(px(16.)).flex().flex_col().gap(px(4.));
        for family in FAMILIES {
            let mut row = div().flex().gap(px(14.)).child(div().w(px(140.)).text_size(px(12.)).child(family));
            for w in (100..=900).step_by(100) {
                row = row.child(div().font_family(family).font_weight(FontWeight(w as f32)).text_size(px(18.)).child(format!("Hist{w}")));
            }
            root = root.child(row);
        }
        root
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.text_system().add_fonts(BUNDLED.iter().map(|f| Cow::Borrowed(f.bytes)).collect()).unwrap();
        let bounds = Bounds::centered(None, size(px(1100.), px(240.)), cx);
        cx.open_window(WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() }, |_, cx| {
            cx.new(|_| Weights)
        })
        .detach_and_log_err(cx);
    });
}
