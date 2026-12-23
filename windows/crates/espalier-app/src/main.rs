// Espalier for Windows: the window, drawn with GPUI from the Mac app's
// design tokens (espalier-theme) and filled by the bundled git
// (espalier-git). Usage: `espalier [repository path]`.

// A windowed program, with no console window behind it.
#![windows_subsystem = "windows"]

mod ai;
mod all_work;
mod assisted;
mod ai_conflicts;
mod branch_list;
mod branch_place;
mod branch_popover;
mod branches;
mod changes;
mod co_authors;
mod detail;
mod command_palette;
mod commands;
mod commit_identities;
mod commit_message;
mod commits;
mod conflicts;
mod custom_tools;
mod diff_images;
mod diff_text;
mod diff_view;
mod discarding;
mod formatting;
mod github;
mod graph_view;
mod home;
mod icons;
mod integrations;
mod markdown;
mod menu;
mod navigation;
mod new_pull_request;
mod notifying;
mod preferences;
mod rail;
mod provider_sheet;
mod publishing;
mod pull_request_preview;
mod pull_requests;
mod refreshing;
mod searching;
mod settings;
mod repo;
mod repository_settings;
mod ignoring;
mod sidebar;
mod sign_in;
mod simple;
mod stashes;
mod store;
mod style;
mod text_field;
mod tooltip;
mod views;
mod work;
mod work_pulls;
mod work_view;
mod worktrees;

use std::borrow::Cow;
use std::path::PathBuf;

use espalier_git::GitRuntime;
use espalier_theme::metrics;
use gpui::{prelude::*, px, size, App, Bounds, TitlebarOptions, WindowBounds, WindowOptions};

use crate::views::MainWindow;

/// The bundled faces (Resources/Fonts in EspalierUI).
fn load_fonts(cx: &App) {
    let fonts = espalier_theme::fonts::BUNDLED.iter().map(|f| Cow::Borrowed(f.bytes)).collect();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("Couldn't load the bundled fonts: {error:#}");
    }
}

/// Opens at `wanted` whatever the screens' scales: Windows makes a window
/// on one screen and moves it to another, and scales it between them.
pub(crate) fn hold_size(wanted: gpui::Size<gpui::Pixels>, window: &gpui::Window) {
    window.on_next_frame(move |window, _| {
        if (window.viewport_size().width - wanted.width).abs() > px(2.) && !window.is_maximized() {
            window.resize(wanted);
        }
    });
}

fn main() {
    // A folder named on the command line opens; else the one open last.
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let runtime = GitRuntime::locate();
    gpui_platform::application().with_assets(icons::Assets).run(move |cx: &mut App| {
        load_fonts(cx);
        text_field::bind_keys(cx);
        // Test runs of a debug build open on the leftmost screen, behind
        // whatever is in use.
        let is_test = cfg!(debug_assertions) && std::env::var_os("ESPALIER_TEST_WINDOW").is_some();
        let displays = cx.displays();
        let leftmost = displays.iter().min_by(|a, b| f32::from(a.bounds().origin.x).total_cmp(&f32::from(b.bounds().origin.x)));
        let display_id = leftmost.filter(|_| is_test).map(|d| d.id());
        let bounds = Bounds::centered(
            display_id,
            size(px(metrics::window::DEFAULT_WIDTH), px(metrics::window::DEFAULT_HEIGHT)),
            cx,
        );
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id,
                focus: !is_test,
                // Espalier draws its own toolbar where the title bar was.
                titlebar: Some(TitlebarOptions {
                    title: Some("Espalier".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                window_min_size: Some(size(px(metrics::window::MINIMUM_WIDTH), px(metrics::window::MINIMUM_HEIGHT))),
                ..Default::default()
            },
            move |window, cx| {
                hold_size(bounds.size, window);
                cx.new(|cx| MainWindow::new(runtime.as_ref().ok().cloned(), path.clone(), window, cx))
            },
        )
        .detach_and_log_err(cx);
        if !is_test {
            cx.activate(true);
        }
    });
}
