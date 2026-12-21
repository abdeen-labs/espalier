// A stash entry's place (StashScreen): a header with the branch the stash
// came from and its count, its files, a soft card with Restore, Apply and
// Discard…, and the selected file's diff beside them; and the stash
// intents (StashActions).

use std::collections::HashMap;
use std::rc::Rc;

use espalier_git::{apply_stash, create_stash_entry, drop_stash, get_changed_files, get_commit_diff, pop_stash, Changeset, FileDiff, GitError};
use espalier_theme::Dynamic;
use gpui::{div, prelude::*, px, uniform_list, AnyElement, Context, Div};

use crate::branches::{describe_branch_error, Notice, Sheet};
use crate::changes::{tinted_pill, ROW_HEIGHT, ROW_INSET, ROW_PADDING};
use crate::detail::{split_path, HEADER_HEIGHT, HEADER_PADDING, HEADER_TILE_SIZE, TILE_SIZE};
use crate::discarding::Confirmed;
use crate::icons::{icon, Icon};
use crate::repo::RepoSnapshot;
use crate::style::{sans, ThemeExt};
use crate::views::{MainWindow, Place};

const EXPLANATION: &str = "Restore moves these files to the Changes list. Apply copies them there and keeps the stash.";
/// The Branches place's blueberry.
const BRANCHES: Dynamic = Dynamic::fixed(0x4767E0, 0x4A63D6);

#[derive(Default)]
pub struct StashView {
    /// The entry whose files are loaded.
    sha: Option<String>,
    files: Option<Result<Rc<Changeset>, String>>,
    selected: Option<usize>,
    diff: Option<Result<Rc<FileDiff>, String>>,
    /// Each entry's file count; an entry never changes, so it's read once.
    pub counts: HashMap<String, usize>,
}

fn file_count(count: usize) -> String {
    if count == 1 { "1 file".into() } else { format!("{count} files") }
}

impl MainWindow {
    /// Keeps the counts and the place in step with the stash list.
    pub(crate) fn reconcile_stash(&mut self) {
        let (Ok(snapshot), Some(runtime)) = (&self.snapshot, &self.runtime) else { return };
        for entry in &snapshot.stashes {
            if !self.stash.counts.contains_key(&entry.sha) {
                if let Ok(set) = get_changed_files(runtime, &self.path, &entry.sha) {
                    self.stash.counts.insert(entry.sha.clone(), set.files.len());
                }
            }
        }
        let gone = match &self.place {
            Place::Tag(name) => !snapshot.tags.iter().any(|(n, _)| n == name),
            _ => false,
        };
        if gone {
            self.place = Place::History;
        }
    }

    pub(crate) fn load_stash(&mut self, sha: &str) {
        let Some(runtime) = &self.runtime else { return };
        if self.stash.sha.as_deref() == Some(sha) {
            return;
        }
        let files = get_changed_files(runtime, &self.path, sha).map(Rc::new).map_err(|e| e.to_string());
        let has_files = files.as_ref().is_ok_and(|f| !f.files.is_empty());
        self.stash.sha = Some(sha.to_string());
        self.stash.files = Some(files);
        self.stash.selected = None;
        self.stash.diff = None;
        if has_files {
            self.select_stash_file(0);
        }
    }

    fn select_stash_file(&mut self, ix: usize) {
        let (Some(runtime), Some(sha), Some(Ok(files))) = (&self.runtime, &self.stash.sha, &self.stash.files) else { return };
        let Some(file) = files.files.get(ix) else { return };
        self.stash.diff = Some(get_commit_diff(runtime, &self.path, sha, file).map(Rc::new).map_err(|e| e.to_string()));
        self.stash.selected = Some(ix);
    }

    // MARK: Intents

    /// Why a stash can't be restored or applied now.
    pub(crate) fn stash_refusal(&self) -> Option<&'static str> {
        let snapshot = self.snapshot.as_ref().ok()?;
        if self.busy.is_some() || self.changes.committing {
            Some("Wait for the current operation to finish.")
        } else if snapshot.in_progress.is_some() {
            Some("Resolve the conflicts first.")
        } else if snapshot.status.files.iter().any(espalier_git::is_conflicted) {
            Some("Resolve the conflicted files first.")
        } else {
            None
        }
    }

    /// Stashes every change for the current branch. The entry shows in the
    /// sidebar; nothing else confirms it.
    pub(crate) fn stash_all(&mut self, cx: &mut Context<Self>) {
        let Ok(snapshot) = &self.snapshot else { return };
        let Some(branch) = snapshot.status.current_branch.clone().filter(|_| !snapshot.status.files.is_empty()) else { return };
        if let Some(reason) = self.stash_refusal() {
            self.notice = Some(Notice { message: reason.into(), is_error: true });
            cx.notify();
            return;
        }
        self.run("Stashing changes".into(), cx, move |rt, path, opts| create_stash_entry(rt, path, &branch, opts), |this, result| {
            if let Err(error) = result {
                this.notice = Some(Notice { message: describe_branch_error(&error), is_error: true });
            }
        });
    }

    pub(crate) fn restore_stash(&mut self, sha: String, cx: &mut Context<Self>) {
        self.put_back_stash("Restoring stashed changes", sha, pop_stash, cx);
    }

    pub(crate) fn apply_stash_now(&mut self, sha: String, cx: &mut Context<Self>) {
        self.put_back_stash("Applying stashed changes", sha, apply_stash, cx);
    }

    fn put_back_stash(
        &mut self,
        label: &str,
        sha: String,
        job: fn(&espalier_git::GitRuntime, &std::path::Path, &str, &espalier_git::ExecOptions) -> Result<bool, GitError>,
        cx: &mut Context<Self>,
    ) {
        if let Some(reason) = self.stash_refusal() {
            self.notice = Some(Notice { message: reason.into(), is_error: true });
            cx.notify();
            return;
        }
        let place = Place::Stash(sha.clone());
        self.run(label.into(), cx, move |rt, path, opts| job(rt, path, &sha, opts), move |this, result| match result {
            // The files are in the Changes list now, or conflicted there.
            Ok(_) => {
                if this.place == place {
                    this.place = Place::Changes;
                }
            }
            Err(error) => this.notice = Some(Notice { message: describe_branch_error(&error), is_error: true }),
        });
    }

    pub(crate) fn request_discard_stash(&mut self, sha: String, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.sheet = Some(Sheet::Confirm {
            title: "Discard Stash?".into(),
            message: "Are you sure you want to discard these stashed changes?".into(),
            button: "Discard".into(),
            action: Confirmed::DiscardStash { sha },
        });
        cx.notify();
    }

    pub(crate) fn discard_stash_now(&mut self, sha: String, cx: &mut Context<Self>) {
        let place = Place::Stash(sha.clone());
        self.run("Discarding stashed changes".into(), cx, move |rt, path, opts| drop_stash(rt, path, &sha, opts), move |this, result| match result {
            Ok(()) => {
                if this.place == place {
                    this.place = Place::Changes;
                }
            }
            Err(error) => this.notice = Some(Notice { message: describe_branch_error(&error), is_error: true }),
        });
    }

    // MARK: Drawing

    pub(crate) fn stash_place(&self, s: &RepoSnapshot, sha: &str, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let place = div()
            .flex_1()
            .min_w_0()
            .flex()
            .gap(px(crate::views::CARD_GAP))
            .pl(px(crate::views::AFTER_SIDEBAR))
            .pr(px(crate::views::WINDOW_EDGE))
            .pb(px(crate::views::WINDOW_EDGE));
        let Some(entry) = s.stashes.iter().find(|e| e.sha == sha) else {
            return place.child(
                self.card()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(icon(Icon::Stashes, 28., t.col(d.text3)))
                    .child(sans(div(), &t, 15.0, 700).child("No Stashed Changes"))
                    .child(sans(div(), &t, 12.0, 400).text_color(t.col(d.text2)).child("These stashed changes are no longer in the stash list.")),
            );
        };

        let files = self.stash.files.as_ref().filter(|_| self.stash.sha.as_deref() == Some(sha));
        let mut origin = sans(div(), &t, 12.0, 400).flex().items_center().gap(px(6.)).min_w_0().text_color(t.col(d.text2));
        origin = match entry.origin_branch() {
            Some(branch) => origin.child("On").child(
                tinted_pill(&t, "", BRANCHES)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .min_w_0()
                    .child(icon(Icon::Branch, 10., t.col(BRANCHES)))
                    .child(div().min_w_0().truncate().child(branch.to_string())),
            ),
            None => origin.child(div().min_w_0().truncate().child(entry.message.clone())),
        };
        if let Some(Ok(set)) = files {
            origin = origin.child(div().flex_shrink_0().text_color(t.col(d.text3)).child(file_count(set.files.len())));
        }
        let header = div()
            .flex_shrink_0()
            .min_h(px(HEADER_HEIGHT))
            .pl(px(ROW_INSET + ROW_PADDING))
            .pr(px(12.))
            .py(px(9.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(sans(div(), &t, 15.0, 700).child("Stashed Changes"))
            .child(origin);

        let list: AnyElement = match files {
            Some(Ok(set)) => {
                let set = set.clone();
                uniform_list(
                    "stash-files",
                    set.files.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range.map(|ix| this.stash_file_row(&set.files[ix], ix, cx)).collect()
                    }),
                )
                .flex_1()
                .into_any_element()
            }
            Some(Err(e)) => div().flex_1().p(px(HEADER_PADDING)).text_color(t.col(d.text2)).child(e.clone()).into_any_element(),
            None => div().flex_1().into_any_element(),
        };

        let can_apply = self.stash_refusal().is_none();
        let button = |id: &'static str, label: &str, prominent: bool, enabled: bool, action: fn(&mut Self, String, &mut Context<Self>), cx: &mut Context<Self>| {
            let sha = sha.to_string();
            div().when(!enabled, |b| b.opacity(0.45)).child(self.sheet_button(id, label.into(), prominent, cx.listener(move |this, _, _, cx| {
                if enabled {
                    action(this, sha.clone(), cx);
                }
            })))
        };
        let footer = div()
            .flex_shrink_0()
            .mx(px(14.))
            .mt(px(8.))
            .mb(px(14.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.field))
            .child(sans(div(), &t, 12.0, 400).text_color(t.col(d.text2)).child(EXPLANATION))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(button("restore-stash", "Restore", true, can_apply, Self::restore_stash, cx))
                    .child(button("apply-stash", "Apply", false, can_apply, Self::apply_stash_now, cx))
                    .child(div().flex_1())
                    .child(button("discard-stash", "Discard…", false, self.busy.is_none(), Self::request_discard_stash, cx)),
            );

        place
            .child(
                div()
                    .w(px(crate::views::changes_column_width()))
                    .flex_shrink_0()
                    .h_full()
                    .child(self.card().size_full().child(header).child(list).child(footer)),
            )
            .child(self.stash_diff_card(files.and_then(|f| f.as_ref().ok())))
    }

    /// A file's row: the Changes list's, without its checkbox.
    fn stash_file_row(&self, file: &espalier_git::CommittedFile, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let (name, dir) = split_path(&file.path);
        let selected = self.stash.selected == Some(ix);
        let row = div()
            .id(("stash-file", ix))
            .h(px(ROW_HEIGHT))
            .w_full()
            .px(px(ROW_PADDING))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(d.radii.row))
            .when(selected, |r| r.bg(t.col(d.selection)))
            .when(!selected, |r| r.hover(|s| s.bg(t.col(d.hover))))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_stash_file(ix);
                cx.notify();
            }))
            .child(self.status_tile(file.kind, TILE_SIZE))
            .child(sans(div().flex_shrink_0().max_w(px(220.)).truncate(), &t, 13.0, 600).child(name.to_string()))
            .child(sans(div().flex_1().min_w_0().truncate(), &t, 12.0, 400).text_color(t.col(d.text3)).child(dir.to_string()))
            .child(self.row_count_pills(file.added.unwrap_or(0), file.deleted.unwrap_or(0)));
        div().w_full().px(px(ROW_INSET)).child(row).into_any_element()
    }

    fn stash_diff_card(&self, files: Option<&Rc<Changeset>>) -> Div {
        let card = self.card().flex_1().min_w_0();
        let Some(file) = files.zip(self.stash.selected).and_then(|(f, ix)| f.files.get(ix)) else { return card };
        let t = self.theme;
        let d = &t.definition;
        let (name, dir) = split_path(&file.path);
        let header = div()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(HEADER_PADDING))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(self.status_tile(file.kind, HEADER_TILE_SIZE))
            .child(sans(div().flex_shrink_0(), &t, 15.0, 700).child(name.to_string()))
            .child(sans(div().min_w_0().truncate(), &t, 13.0, 400).text_color(t.col(d.text3)).child(dir.to_string()))
            .child(div().flex_1())
            .child(self.count_pills(file.added.unwrap_or(0), file.deleted.unwrap_or(0)));
        card.child(header).children(self.stash.diff.as_ref().map(|diff| self.read_only_diff(diff)))
    }
}
