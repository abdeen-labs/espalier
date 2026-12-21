// Espalier for Windows: the window, drawn with GPUI from the Mac app's
// design tokens (espalier-theme) and filled by the bundled git
// (espalier-git). Usage: `espalier [repository path]`.

// A windowed program, with no console window behind it.
#![windows_subsystem = "windows"]

mod repo;
mod style;
mod views;

use std::borrow::Cow;
use std::path::PathBuf;

use espalier_git::GitRuntime;
use espalier_theme::{metrics, Appearance, Theme};
use gpui::{prelude::*, px, size, App, Bounds, TitlebarOptions, WindowBounds, WindowOptions};

use crate::repo::RepoSnapshot;
use crate::views::MainWindow;

/// The bundled faces (Resources/Fonts in EspalierUI).
fn load_fonts(cx: &App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Packages/EspalierKit/Sources/EspalierUI/Resources/Fonts/allo/AlloVariable-Round.ttf"))),
        Cow::Borrowed(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Packages/EspalierKit/Sources/EspalierUI/Resources/Fonts/maple-mono/MapleMonoNL[wght].ttf"))),
        Cow::Borrowed(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Packages/EspalierKit/Sources/EspalierUI/Resources/Fonts/geist/Geist[wght].ttf"))),
        Cow::Borrowed(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Packages/EspalierKit/Sources/EspalierUI/Resources/Fonts/geist-mono/GeistMono[wght].ttf"))),
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("Couldn't load the bundled fonts: {error:#}");
    }
}

fn main() {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().expect("a working directory"));
    let appearance = match std::env::var("ESPALIER_APPEARANCE").as_deref() {
        Ok("dark") => Appearance::Dark,
        _ => Appearance::Light,
    };

    let runtime = GitRuntime::locate();
    let snapshot = runtime
        .as_ref()
        .map_err(|e| e.to_string())
        .and_then(|rt| RepoSnapshot::load(rt, &path).map_err(|e| e.to_string()));

    gpui_platform::application().run(move |cx: &mut App| {
        load_fonts(cx);
        // ESPALIER_LEFT_DISPLAY=1 opens the window on the leftmost display,
        // so a test window stays off the main screen.
        let display = std::env::var_os("ESPALIER_LEFT_DISPLAY").and_then(|_| {
            cx.displays()
                .into_iter()
                .min_by(|a, b| a.bounds().origin.x.partial_cmp(&b.bounds().origin.x).unwrap())
                .map(|d| d.id())
        });
        let bounds = Bounds::centered(
            display,
            size(px(metrics::window::DEFAULT_WIDTH), px(metrics::window::DEFAULT_HEIGHT)),
            cx,
        );
        let theme = Theme::default_look(appearance);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id: display,
                // Espalier draws its own toolbar where the title bar was.
                titlebar: Some(TitlebarOptions {
                    title: Some("Espalier".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                window_min_size: Some(size(px(metrics::window::MINIMUM_WIDTH), px(metrics::window::MINIMUM_HEIGHT))),
                ..Default::default()
            },
            move |_, cx| cx.new(|_| MainWindow::new(theme, snapshot.clone())),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
