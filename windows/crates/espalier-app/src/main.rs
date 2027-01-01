// Espalier for Windows: the window, drawn with GPUI from the Mac app's
// design tokens (espalier-theme) and filled by the bundled git
// (espalier-git). Usage: `espalier [repository path or link]`.

// A windowed program, with no console window behind it.
#![windows_subsystem = "windows"]

mod account_repositories;
mod about;
mod ai;
mod all_work;
mod assisted;
mod ai_conflicts;
mod branch_list;
mod branch_place;
mod branch_popover;
mod branches;
mod changes;
mod avatars;
mod cloning;
mod co_authors;
mod completions;
mod detail;
mod command_palette;
mod commands;
mod commit_identities;
mod commit_message;
mod create_repository;
mod credentials;
mod commits;
mod conflicts;
mod custom_tools;
mod diff_find;
mod diff_images;
mod diff_select;
mod diff_text;
mod diff_view;
mod discarding;
mod external;
mod failures;
mod formatting;
mod github;
mod graph_view;
mod home;
mod hooks;
mod icons;
mod instance;
mod integration;
mod integrations;
mod lfs;
mod links;
mod logs;
mod markdown;
mod menu;
mod messages;
mod motion;
mod navigation;
mod new_pull_request;
mod notifying;
mod preferences;
mod rail;
mod protection;
mod provider_sheet;
mod push_protection;
mod publishing;
mod pull_request_preview;
mod pull_requests;
mod refreshing;
mod row_menus;
mod searching;
mod settings;
mod opening;
mod operations;
#[cfg(test)]
mod operations_tests;
mod repo;
mod repository_model;
mod rewriting;
mod selectable;
mod selecting;
mod repository_popover;
mod repository_settings;
mod ignoring;
mod sidebar;
mod sign_in;
mod simple;
mod stashes;
mod store;
mod style;
mod syncing;
mod pruning;
mod text_field;
mod tooltip;
mod views;
mod undo;
mod welcome;
mod work;
mod working_copy;
mod work_pulls;
mod work_view;
mod worktrees;

use std::borrow::Cow;

use espalier_git::GitRuntime;
use espalier_theme::metrics;
use gpui::{prelude::*, px, size, App, Bounds, TitlebarOptions, WindowBounds, WindowOptions};

use crate::views::MainWindow;

/// The bundled faces (Resources/Fonts in EspalierUI).
fn load_fonts(cx: &App) {
    let fonts = espalier_theme::fonts::BUNDLED.iter().map(|f| Cow::Borrowed(f.bytes)).collect();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        log::error!("Couldn't load the bundled fonts: {error:#}");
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

/// A test run of a debug build: its windows open on the leftmost screen,
/// behind whatever is in use.
pub(crate) fn is_test_run() -> bool {
    cfg!(debug_assertions) && std::env::var_os("ESPALIER_TEST_WINDOW").is_some()
}

pub(crate) fn leftmost_display(cx: &App) -> Option<gpui::DisplayId> {
    let displays = cx.displays();
    displays.iter().min_by(|a, b| f32::from(a.bounds().origin.x).total_cmp(&f32::from(b.bounds().origin.x))).map(|d| d.id())
}

fn main() {
    // A folder or link named on the command line opens; else the folder
    // open last.
    let named = std::env::args_os().nth(1).map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
    let named = links::absolute(&named, &std::env::current_dir().unwrap_or_default());
    let Some(requests) = instance::claim(&named) else { return };
    logs::start();
    let (path, request) = match links::Request::parse(&named) {
        links::Request::Folder(path) => (Some(path), None),
        links::Request::Show => (None, None),
        request => (None, Some(request)),
    };
    let runtime = GitRuntime::locate();
    gpui_platform::application().with_assets(icons::Assets).run(move |cx: &mut App| {
        load_fonts(cx);
        let is_test = is_test_run();
        let display_id = is_test.then(|| leftmost_display(cx)).flatten();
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
                cx.new(|cx| {
                    let mut main = MainWindow::new(runtime.as_ref().ok().cloned(), path.clone(), window, cx);
                    main.requests.extend(request);
                    main.follow_requests(requests, window, cx);
                    main.answer_git(cx);
                    main.keep_desktop_links(cx);
                    main
                })
            },
        )
        .detach_and_log_err(cx);
        if !is_test {
            cx.activate(true);
        }
    });
}
