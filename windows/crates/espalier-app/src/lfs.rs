// Setting Git LFS up (LFSAlerts.swift and StateNotices.swift): offered after
// adding or cloning repositories that use it, with the questions about the
// hooks and global filters in its way. Also "How are you planning to use
// this fork?", asked after cloning one (ChooseForkSettingsSheet.swift).

use std::path::PathBuf;

use espalier_git::{describe_error, initialize_lfs, install_lfs_filters, is_lfs_filter_mismatch, is_using_lfs, ExecOptions, LfsAnswer, LfsHooks, LfsOutcome};
use espalier_theme::text_style;
use gpui::{div, prelude::*, px, Context};

use crate::branches::{Notice, Sheet};
use crate::discarding::Confirmed;
use crate::store::same_path;
use crate::style::{sans, ThemeExt};
use crate::views::MainWindow;

/// The most items a question lists.
const LISTED: usize = 10;

fn bulleted(items: &[String]) -> String {
    let mut lines: Vec<String> = items.iter().take(LISTED).map(|i| format!("• {i}")).collect();
    if items.len() > LISTED {
        lines.push(format!("and {} more", crate::formatting::count(items.len() - LISTED)));
    }
    lines.join("\n")
}

/// The hooks a question names: within the one repository by their path in
/// it, else in full, each once.
fn hook_names(asked: &[LfsHooks]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for LfsHooks { repository, hooks } in asked {
        for hook in hooks {
            let shown = if asked.len() == 1 { hook.strip_prefix(repository).unwrap_or(hook) } else { hook };
            let name = shown.display().to_string();
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

fn question(title: &str, message: String, button: &str, action: Confirmed) -> Sheet {
    Sheet::Confirm { title: title.into(), message, button: button.into(), action, alternative: None }
}

/// Asks to replace global filters that aren't Git LFS's own; Git LFS is
/// then set up in `paths`.
fn filters_question(paths: Vec<PathBuf>) -> Sheet {
    Sheet::Confirm {
        title: "Update Existing Git LFS Filters?".into(),
        message: "Your global Git config already has Git LFS filters, but not the values Git LFS expects. Update them now?".into(),
        button: "Update Existing Filters".into(),
        action: Confirmed::UpdateLfsFilters(paths),
        alternative: Some(("Edit Global Git Config…".into(), Confirmed::EditGlobalConfig)),
    }
}

/// `text` with each `name` in it bold.
pub(crate) fn with_bold(text: String, name: &str) -> gpui::StyledText {
    let bold = gpui::HighlightStyle { font_weight: Some(gpui::FontWeight::SEMIBOLD), ..Default::default() };
    let ranges: Vec<_> = text.match_indices(name).map(|(at, found)| (at..at + found.len(), bold)).collect();
    gpui::StyledText::new(text).with_highlights(ranges)
}

impl MainWindow {
    /// Installs Git LFS's global filters, asking about others that are
    /// there already.
    pub(crate) fn install_lfs_filters_at_launch(&mut self, cx: &mut Context<Self>) {
        // A test leaves the user's own configuration alone.
        if crate::is_test_run() && std::env::var_os("GIT_CONFIG_GLOBAL").is_none() {
            return;
        }
        let Some(runtime) = self.runtime.clone() else { return };
        let task = cx.background_executor().spawn(async move { install_lfs_filters(&runtime, false, &ExecOptions { is_background: true, ..Default::default() }) });
        cx.spawn(async move |this, cx| {
            let Err(error) = task.await else { return };
            log::error!("Could not install the global Git LFS filters.");
            if is_lfs_filter_mismatch(&error) {
                let _ = this.update(cx, |this, cx| {
                    this.waiting_sheets.push(filters_question(Vec::new()));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn update_lfs_filters(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let app = cx.to_async();
        self.run("Updating Git LFS Filters".into(), cx, |rt, _, opts| install_lfs_filters(rt, true, opts), move |window, result| match result {
            Err(error) => window.notice = Some(Notice { message: describe_error(&error), is_error: true }),
            Ok(()) if paths.is_empty() => {}
            Ok(()) => app
                .spawn(async move |cx| {
                    let _ = this.update(cx, |this, cx| this.initialize_lfs_now(paths, None, cx));
                })
                .detach(),
        });
    }

    /// "How are you planning to use this fork?"'s content.
    pub(crate) fn fork_use_content(&self, parent: &str, fork: &str, is_for_fork: bool, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let choose = |value: bool| {
            move |this: &mut Self, _: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut Context<Self>| {
                if let Some(Sheet::ForkUse { is_for_fork, .. }) = &mut this.sheet {
                    *is_for_fork = value;
                }
                cx.notify();
            }
        };
        let helps = |name: &str| with_bold(format!("Espalier helps you contribute to {name}."), name);
        let target = if is_for_fork { fork } else { parent };
        let lines = [
            format!("Pull requests targeting {target} will be shown in the pull request list."),
            format!("Issues will be created in {target}."),
            format!("\"View on GitHub\" will open {target} in the browser."),
            format!("New branches will be based on {target}'s default branch."),
            format!("Autocompletion of users and issues will be based on {target}."),
        ];
        let lines = lines.into_iter().map(|line| {
            sans(div().flex().gap(px(6.)), &t, text_style::CALLOUT, 400)
                .text_color(t.col(t.definition.text2))
                .child("•")
                .child(div().flex_1().min_w_0().child(with_bold(line, target)))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(self.choice_row("fork-parent", "To contribute to the parent project".into(), helps(parent), !is_for_fork, cx.listener(choose(false))))
                    .child(self.choice_row("fork-own", "For my own purposes".into(), helps(fork), is_for_fork, cx.listener(choose(true)))),
            )
            .child(div().flex().flex_col().gap(px(2.)).children(lines))
    }

    pub(crate) fn save_fork_use(&mut self, path: PathBuf, is_for_fork: bool, cx: &mut Context<Self>) {
        if let Some(record) = self.store.record_mut(&path) {
            record.contributes_to_fork = is_for_fork;
            self.store.save();
        }
        self.github.accounts_changed();
        self.reload();
        cx.notify();
    }

    /// Offers to set Git LFS up in those of `paths` that use it.
    pub(crate) fn offer_lfs(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone().filter(|_| !paths.is_empty()) else { return };
        let task = cx.background_executor().spawn(async move {
            let options = ExecOptions { is_background: true, ..Default::default() };
            paths.into_iter().filter(|p| is_using_lfs(&runtime, p, &options)).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let paths = task.await;
            if paths.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let message = match paths.len() {
                    n if n > LISTED => format!("{} repositories use Git LFS. Initialize Git LFS to contribute to them.", crate::formatting::count(n)),
                    n => {
                        let list = bulleted(&paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>());
                        let (these, them) = if n == 1 { ("This repository uses", "it") } else { ("The repositories use", "them") };
                        format!("{these} Git LFS. Initialize Git LFS to contribute to {them}.\n\n{list}")
                    }
                };
                this.waiting_sheets.push(question("Initialize Git LFS", message, "Initialize Git LFS", Confirmed::InitializeLfs { paths, answer: None }));
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks what waits for the open sheet to close.
    pub(crate) fn ask_next_waiting(&mut self, cx: &mut Context<Self>) {
        if self.sheet.is_some() || self.sheet_behind.is_some() || self.busy.is_some() {
            return;
        }
        if !self.waiting_sheets.is_empty() {
            self.suppresses_question = false;
            self.sheet = Some(self.waiting_sheets.remove(0));
            cx.notify();
            return;
        }
        // A clone turns out to be a fork once GitHub has told of it.
        let Some(path) = &self.asks_fork_use else { return };
        if !same_path(path, &self.path) {
            self.asks_fork_use = None;
            return;
        }
        let Some((parent, fork)) = self.github.link.as_ref().and_then(crate::github::Link::fork_names) else { return };
        let is_for_fork = self.store.record(&self.path).is_some_and(|r| r.contributes_to_fork);
        self.asks_fork_use = None;
        self.sheet = Some(Sheet::ForkUse { path: self.path.clone(), parent, fork, is_for_fork });
        cx.notify();
    }

    pub(crate) fn initialize_lfs_now(&mut self, paths: Vec<PathBuf>, answer: Option<LfsAnswer>, cx: &mut Context<Self>) {
        let asked_for = paths.clone();
        self.run(
            "Initializing Git LFS".into(),
            cx,
            move |rt, _, opts| initialize_lfs(rt, &paths, answer.as_ref(), &espalier_git::RecycleBin, opts),
            move |window, result| match result {
                Ok(LfsOutcome::Done(failures)) if failures.is_empty() => {}
                Ok(LfsOutcome::Done(failures)) => window.notice = Some(Notice { message: failures.join("\n"), is_error: true }),
                Ok(LfsOutcome::AskAboutHooks(asked)) => {
                    let message = format!("Git LFS replaces these hooks:\n\n{}\n\nThe old hooks are moved to the Recycle Bin.", bulleted(&hook_names(&asked)));
                    let answer = Some(LfsAnswer { asked, replaces: true });
                    window.waiting_sheets.push(question("Replace Hooks?", message, "Replace Hooks", Confirmed::InitializeLfs { paths: asked_for, answer }));
                }
                Err(error) if is_lfs_filter_mismatch(&error) => {
                    window.waiting_sheets.push(filters_question(asked_for));
                }
                Err(error) => window.notice = Some(Notice { message: describe_error(&error), is_error: true }),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_are_named_once_and_by_repository() {
        let hooks = |repository: &str, hooks: &[&str]| LfsHooks { repository: repository.into(), hooks: hooks.iter().map(PathBuf::from).collect() };
        assert_eq!(hook_names(&[hooks("C:\\a", &["C:\\a\\.git\\hooks\\pre-push", "C:\\shared\\post-merge"])]), [".git\\hooks\\pre-push", "C:\\shared\\post-merge"]);
        let shared = ["C:\\shared\\pre-push"];
        assert_eq!(hook_names(&[hooks("C:\\a", &shared), hooks("C:\\b", &shared)]), shared);
    }
}
