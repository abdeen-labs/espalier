// Espalier for Windows: the window, drawn with GPUI from the Mac app's
// design tokens (espalier-theme) and filled by the bundled git
// (espalier-git). Usage: `espalier [repository path]`.

// A windowed program, with no console window behind it.
#![windows_subsystem = "windows"]

mod branches;
mod changes;
mod detail;
mod graph_view;
mod icons;
mod repo;
mod style;
mod text_field;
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
    let fonts = espalier_theme::fonts::BUNDLED.iter().map(|f| Cow::Borrowed(f.bytes)).collect();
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

    let theme = Theme::default_look(appearance);
    let runtime = GitRuntime::locate();
    let snapshot = runtime
        .as_ref()
        .map_err(|e| e.to_string())
        .and_then(|rt| RepoSnapshot::load(rt, &path, &theme.definition).map_err(|e| e.to_string()));

    gpui_platform::application().with_assets(icons::Assets).run(move |cx: &mut App| {
        load_fonts(cx);
        text_field::bind_keys(cx);
        let bounds = Bounds::centered(
            None,
            size(px(metrics::window::DEFAULT_WIDTH), px(metrics::window::DEFAULT_HEIGHT)),
            cx,
        );
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // Espalier draws its own toolbar where the title bar was.
                titlebar: Some(TitlebarOptions {
                    title: Some("Espalier".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                window_min_size: Some(size(px(metrics::window::MINIMUM_WIDTH), px(metrics::window::MINIMUM_HEIGHT))),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| MainWindow::new(theme, runtime.as_ref().ok().cloned(), path.clone(), snapshot.clone(), window, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
