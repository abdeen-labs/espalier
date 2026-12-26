// A stash entry's place (StashScreen): a header with the branch the stash
// came from and its count, its files, a soft card with Restore, Apply and
// Discard…, and the selected file's diff beside them; and the stash
// intents (StashActions).

use crate::motion::Washed;
use std::collections::HashMap;
use std::rc::Rc;

use espalier_git::{apply_stash, conflicted_restore, create_stash_entry, drop_stash, get_changed_files, pop_stash, Changeset, ConflictedRestore, DiffSource};
use espalier_theme::Dynamic;
use gpui::{div, prelude::*, px, uniform_list, AnyElement, Context, Div};

use crate::branches::Notice;
use crate::changes::{tinted_pill, ROW_PADDING};
use crate::detail::{split_path, HEADER_PADDING, TILE_SIZE};
use crate::discarding::Confirmed;
use crate::diff_view::DiffPlace;
use crate::icons::{icon, Icon};
use crate::repo::RepoSnapshot;
use crate::style::{sans, ThemeExt};
use crate::views::{MainWindow, Place};

const EXPLANATION: &str = "Restore moves these files to the Changes list. Apply copies them there and keeps the stash.";
/// The Branches place's blueberry.
const BRANCHES: Dynamic = Dynamic::fixed(0x4767E0, 0x4A63D6);

/// The label of dropping a restored entry once its conflicts are resolved,
/// which the toolbar doesn't show.
pub(crate) const SETTLING: &str = "Finishing the restore";

#[derive(Default)]
pub struct StashView {
    /// The entry whose files are loaded.
    sha: Option<String>,
    pub files: Option<Result<Rc<Changeset>, String>>,
    pub selected: Option<usize>,
    pub(crate) diff: crate::diff_view::DiffPane,
    /// Each entry's file count; an entry never changes, so it's read once.
    pub counts: HashMap<String, usize>,
}

fn file_count(count: usize) -> String {
    if count == 1 { "1 file".into() } else { format!("{count} files") }
}

impl MainWindow {
    /// Keeps the counts and the place in step with the stash list.
    pub(crate) fn reconcile_stash(&mut self) {
        let Ok(snapshot) = self.repo.snapshot.clone() else { return };
        let uncounted: Vec<String> = snapshot.stashes.iter().map(|s| &s.sha).filter(|sha| !self.repo.stash.counts.contains_key(*sha)).cloned().collect();
        if !uncounted.is_empty() {
            self.read(
                move |runtime, path| uncounted.into_iter().filter_map(|sha| Some((get_changed_files(runtime, path, &sha).ok()?.files.len(), sha))).collect::<Vec<_>>(),
                |this, counts, _| this.repo.stash.counts.extend(counts.into_iter().map(|(count, sha)| (sha, count))),
            );
        }
        let gone = match &self.repo.place {
            Place::Tag(name) => !snapshot.tags.iter().any(|(n, _)| n == name),
            _ => false,
        };
        if gone {
            self.repo.place = Place::History;
        }
    }

    pub(crate) fn load_stash(&mut self, sha: &str) {
        if self.repo.stash.sha.as_deref() == Some(sha) {
            return;
        }
        self.repo.stash.sha = Some(sha.to_string());
        self.repo.stash.files = None;
        self.repo.stash.selected = None;
        self.repo.stash.diff.clear();
        let (sha, asked) = (sha.to_string(), sha.to_string());
        self.read(
            move |runtime, path| get_changed_files(runtime, path, &asked).map_err(|e| e.to_string()),
            move |this, files, _| {
                if this.repo.stash.sha != Some(sha) || this.repo.stash.files.is_some() {
                    return;
                }
                let has_files = files.as_ref().is_ok_and(|f| !f.files.is_empty());
                this.repo.stash.files = Some(files.map(Rc::new));
                if has_files {
                    this.select_stash_file(0);
                }
            },
        );
    }

    pub(crate) fn select_stash_file(&mut self, ix: usize) {
        let (Some(sha), Some(Ok(files))) = (&self.repo.stash.sha, &self.repo.stash.files) else { return };
        let Some(file) = files.files.get(ix) else { return };
        let source = DiffSource::Commit { sha: sha.clone(), file: file.clone() };
        self.repo.stash.selected = Some(ix);
        self.load_diff(DiffPlace::Stash, source);
    }

    // MARK: Intents

    /// Why a stash can't be restored or applied now.
    pub(crate) fn stash_refusal(&self) -> Option<&'static str> {
        let snapshot = self.repo.snapshot.as_ref().ok()?;
        if self.repo.busy.is_some() || self.repo.changes.committing {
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
        let Ok(snapshot) = &self.repo.snapshot else { return };
        let Some(branch) = snapshot.status.current_branch.clone().filter(|_| !snapshot.status.files.is_empty()) else { return };
        if let Some(reason) = self.stash_refusal() {
            self.repo.notice = Some(Notice::error(reason.into()));
            cx.notify();
            return;
        }
        self.run("Stashing changes".into(), cx, move |rt, path, opts| create_stash_entry(rt, path, &branch, opts), |this, result| {
            if let Err(error) = result {
                this.fail(&error, None);
            }
        });
    }

    pub(crate) fn restore_stash(&mut self, sha: String, cx: &mut Context<Self>) {
        self.put_back_stash("Restoring stashed changes", sha, true, cx);
    }

    pub(crate) fn apply_stash_now(&mut self, sha: String, cx: &mut Context<Self>) {
        self.put_back_stash("Applying stashed changes", sha, false, cx);
    }

    fn put_back_stash(
        &mut self,
        label: &str,
        sha: String,
        drops: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(reason) = self.stash_refusal() {
            self.repo.notice = Some(Notice::error(reason.into()));
            cx.notify();
            return;
        }
        let place = Place::Stash(sha.clone());
        self.run(label.into(), cx, move |rt, path, opts| {
            let is_clean = if drops { pop_stash(rt, path, &sha, opts)? } else { apply_stash(rt, path, &sha, opts)? };
            Ok(if is_clean { None } else { conflicted_restore(rt, path, &sha, drops, opts).unwrap_or_default() })
        }, move |this, result| match result {
            // The files are in the Changes list now, or conflicted there.
            Ok(restore) => {
                if let Some(restore) = restore {
                    this.note_conflicted_restore(restore);
                }
                if this.repo.place == place {
                    this.repo.place = Place::Changes;
                }
            }
            Err(error) => this.fail(&error, None),
        });
    }

    pub(crate) fn note_conflicted_restore(&mut self, restore: ConflictedRestore) {
        self.conflicted_restore = Some((self.repo.path.clone(), restore));
    }

    /// The restore whose conflicts are being resolved here.
    pub(crate) fn conflicted_restore(&self) -> Option<&ConflictedRestore> {
        self.conflicted_restore.as_ref().filter(|(path, _)| crate::store::same_path(path, &self.repo.path)).map(|(_, restore)| restore)
    }

    /// Once the restore's files are resolved, drops its entry if the
    /// stash's changes were kept.
    pub(crate) fn settle_stash_restore(&mut self, cx: &mut Context<Self>) {
        let (Some(restore), Ok(s)) = (self.conflicted_restore().cloned(), &self.repo.snapshot) else { return };
        let is_conflicted = |path: &String| s.status.files.iter().any(|f| f.path == *path && espalier_git::is_conflicted(f));
        if self.repo.busy.is_some() || restore.paths.iter().any(is_conflicted) {
            return;
        }
        if !restore.drops {
            self.conflicted_restore = None;
            return;
        }
        // What was being said stays said.
        let notice = self.repo.notice.take();
        self.run(SETTLING.into(), cx, move |rt, path, opts| espalier_git::settle_restore(rt, path, &restore, opts), |this, result| match result {
            Ok(espalier_git::Settled::StillConflicted) => {}
            Ok(_) => this.conflicted_restore = None,
            Err(_) => {
                log::error!("Settling a conflicted stash restore failed; its entry is kept");
                this.conflicted_restore = None;
            }
        });
        self.repo.notice = notice;
    }

    pub(crate) fn request_discard_stash(&mut self, sha: String, cx: &mut Context<Self>) {
        if self.repo.busy.is_some() {
            return;
        }
        self.ask(crate::branches::Question {
            title: "Discard Stash?".into(),
            message: "Are you sure you want to discard these stashed changes?".into(),
            button: "Discard".into(),
            action: Confirmed::DiscardStash { sha },
        }, cx);
    }

    pub(crate) fn discard_stash_now(&mut self, sha: String, cx: &mut Context<Self>) {
        let place = Place::Stash(sha.clone());
        self.run("Discarding stashed changes".into(), cx, move |rt, path, opts| drop_stash(rt, path, &sha, opts), move |this, result| match result {
            Ok(()) => {
                this.conflicted_restore.take_if(|(_, restore)| place == Place::Stash(restore.entry.sha.clone()));
                if this.repo.place == place {
                    this.repo.place = Place::Changes;
                }
            }
            Err(error) => this.fail(&error, None),
        });
    }

    // MARK: Drawing

    pub(crate) fn stash_place(&self, s: &RepoSnapshot, sha: &str, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let Some(entry) = s.stashes.iter().find(|e| e.sha == sha) else {
            return self.panes(vec![
                self.card()
                    .flex_1()
                    .child(self.plain_message(Icon::Stashes, "No Stashed Changes", Some("These stashed changes are no longer in the stash list."), None, None)),
            ]);
        };

        let files = self.repo.stash.files.as_ref().filter(|_| self.repo.stash.sha.as_deref() == Some(sha));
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
            .min_h(px(t.definition.pane_header_height()))
            .pl(px(crate::changes::row_inset(&t) + ROW_PADDING))
            .pr(px(12.))
            .py(px(9.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(sans(div(), &t, 15.0, 700).child("Stashed Changes"))
            .child(origin);

        let shown = self.shown_stash_files();
        let list: AnyElement = match files {
            Some(Ok(set)) if shown.is_empty() && !set.files.is_empty() => {
                self.no_matching_files(format!("No stashed files match \u{201c}{}\u{201d}.", self.repo.search.text), cx).into_any_element()
            }
            Some(Ok(set)) => {
                let (set, shown) = (set.clone(), shown);
                uniform_list(
                    "stash-files",
                    shown.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range.map(|at| this.stash_file_row(&set.files[shown[at]], shown[at], cx)).collect()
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
                    .child(button("discard-stash", "Discard…", false, self.repo.busy.is_none(), Self::request_discard_stash, cx)),
            );

        let column = div()
            .w(px(crate::views::changes_column_width()))
            .flex_shrink_0()
            .h_full()
            .child(self.card().size_full().child(header).child(list).child(footer));
        self.panes(vec![column, self.stash_diff_card(files.and_then(|f| f.as_ref().ok()), cx)])
    }

    /// A file's row: the Changes list's, without its checkbox.
    fn stash_file_row(&self, file: &espalier_git::CommittedFile, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let (name, dir) = split_path(&file.path);
        let selected = self.repo.stash.selected == Some(ix);
        let row = div()
            .id(("stash-file", ix))
            .h(px(crate::changes::row_height(&t)))
            .w_full()
            .px(px(ROW_PADDING))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(d.radii.row))
            .when(selected, |r| r.bg(t.col(d.selection)))
            .when(!selected, |r| r.row_wash(t.col(d.hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_stash_file(ix);
                cx.notify();
            }))
            .child(self.status_tile(file.kind, TILE_SIZE))
            .child(sans(div().flex_shrink_0().max_w(px(220.)).truncate(), &t, 13.0, crate::changes::row_name_weight(&t)).child(name.to_string()))
            .child(sans(div().flex_1().min_w_0().truncate(), &t, 12.0, 400).text_color(t.col(d.text3)).child(dir.to_string()))
            .child(self.row_count_pills(file.added.unwrap_or(0), file.deleted.unwrap_or(0)));
        div().w_full().px(px(crate::changes::row_inset(&t))).child(row).into_any_element()
    }

    fn stash_diff_card(&self, files: Option<&Rc<Changeset>>, cx: &mut Context<Self>) -> Div {
        let card = self.card().flex_1().min_w_0();
        let Some(file) = files.zip(self.repo.stash.selected).and_then(|(f, ix)| f.files.get(ix)) else { return card };
        let counts = self.count_pills(file.added.unwrap_or(0), file.deleted.unwrap_or(0)).into_any_element();
        let header = self.diff_header(DiffPlace::Stash, (&file.path, file.old_path.as_deref(), file.kind), counts, None, cx);
        card.child(header).child(self.diff_body(DiffPlace::Stash, None, cx))
    }
}
