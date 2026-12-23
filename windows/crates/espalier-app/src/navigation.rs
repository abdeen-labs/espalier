// Go ▸ Back, Forward and Go to Commit… (StubNavigator.swift,
// GoToCommitSheet.swift): the commits jumped from in each repository, and
// the sheet that finds one by its SHA.

use std::collections::HashMap;
use std::path::PathBuf;

use espalier_git::ExecOptions;
use gpui::{prelude::*, px, Context, Div, Entity, Window};

use crate::branches::Sheet;
use crate::icons::Icon;
use crate::text_field::TextField;
use crate::views::{MainWindow, Place};

const TRAIL_LIMIT: usize = 100;

/// The commits jumped from, and the ones gone back from, by SHA.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trail {
    back: Vec<String>,
    forward: Vec<String>,
}

impl Trail {
    fn record(&mut self, origin: String) {
        if self.back.last() != Some(&origin) {
            self.back.push(origin);
            let extra = self.back.len().saturating_sub(TRAIL_LIMIT);
            self.back.drain(..extra);
        }
        self.forward.clear();
    }

    fn step(&mut self, forward: bool, current: Option<String>) -> Option<String> {
        let (from, to) = if forward { (&mut self.forward, &mut self.back) } else { (&mut self.back, &mut self.forward) };
        let target = from.pop()?;
        to.extend(current);
        Some(target)
    }
}

pub type Trails = HashMap<PathBuf, Trail>;

/// The sheet's commit SHA, and what came of the last one: whether that's an
/// error, and what it says.
pub struct GoToCommitSheet {
    field: Entity<TextField>,
    problem: Option<(bool, String)>,
}

impl GoToCommitSheet {
    pub fn can_go(&self, cx: &gpui::App) -> bool {
        is_commit_id(self.field.read(cx).text())
    }
}

fn is_commit_id(text: &str) -> bool {
    let text = text.trim();
    (4..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

impl MainWindow {
    /// Whether the place shown lists commits, as Go's commands need.
    pub(crate) fn shows_commits(&self) -> bool {
        self.snapshot.is_ok() && matches!(self.place, Place::History | Place::Branch(_) | Place::Tag(_))
    }

    pub(crate) fn can_step_trail(&self, forward: bool) -> bool {
        self.shows_commits() && self.trails.get(&self.path).is_some_and(|t| !if forward { &t.forward } else { &t.back }.is_empty())
    }

    pub(crate) fn step_trail(&mut self, forward: bool) {
        let current = self.selected_sha();
        let Some(target) = self.trails.get_mut(&self.path).and_then(|t| t.step(forward, current)) else { return };
        let name = target.get(..7).unwrap_or(&target).to_string();
        self.reveal(&target, &name);
    }

    pub(crate) fn record_jump(&mut self, origin: Option<String>) {
        if let Some(origin) = origin {
            self.trails.entry(self.path.clone()).or_default().record(origin);
        }
    }

    /// Goes from the selected commit to another listed one.
    pub(crate) fn go_to_commit(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some((sha, name)) = self.snapshot.as_ref().ok().and_then(|s| self.listed_commits(s).get(ix)).map(|c| (c.sha.clone(), c.summary.clone())) else { return };
        self.record_jump(self.selected_sha());
        self.reveal(&sha, &name);
        cx.notify();
    }

    pub(crate) fn open_go_to_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.name_field("Commit SHA", window, cx) {
            let family = self.theme.definition.fonts.code_family;
            field.update(cx, |field, _| field.set_family(family));
            self.sheet = Some(Sheet::GoToCommit(GoToCommitSheet { field, problem: None }));
            cx.notify();
        }
    }

    /// Shows the sheet's commit, or says in the sheet why it can't.
    pub(crate) fn go_to_typed_commit(&mut self, mut sheet: GoToCommitSheet, cx: &mut Context<Self>) {
        let typed = sheet.field.read(cx).text().trim().to_string();
        let origin = self.selected_sha();
        sheet.problem = match self.find_commit(&typed) {
            None => Some((true, format!("No commit matches “{typed}”."))),
            Some(sha) => {
                self.reveal(&sha, &typed);
                if !self.forget_unreached() {
                    self.record_jump(origin);
                    return cx.notify();
                }
                Some((false, "That commit isn't on the branches the history shows. Choose All Branches to see more.".into()))
            }
        };
        self.sheet = Some(Sheet::GoToCommit(sheet));
        cx.notify();
    }

    fn find_commit(&self, typed: &str) -> Option<String> {
        let args = ["rev-parse", "--verify", "--quiet", &format!("{typed}^{{commit}}")];
        let output = self.runtime.as_ref()?.git(&args, &self.path, "findCommit", &ExecOptions::default()).ok()?;
        let sha = output.stdout_text().trim().to_string();
        // A branch or tag named like a SHA isn't one.
        sha.starts_with(&typed.to_lowercase()).then_some(sha)
    }

    pub(crate) fn go_to_commit_content(&self, sheet: &GoToCommitSheet) -> Div {
        let d = &self.theme.definition;
        let message = sheet.problem.as_ref().map(|(is_error, text)| {
            let (glyph, tint, color) = if *is_error { (Icon::StatusInvalid, d.delete, d.delete) } else { (Icon::Info, d.text3, d.text2) };
            self.icon_line(glyph, tint, color, text.clone())
        });
        gpui::div().flex().flex_col().gap(px(8.)).child(self.name_sheet_content(&sheet.field, None)).children(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn going_back_and_forward_retraces_the_jumps_until_a_new_one() {
        let mut trail = Trail::default();
        let sha = |s: &str| Some(s.to_string());
        trail.record("a".into());
        trail.record("a".into());
        trail.record("b".into());
        assert_eq!(trail.step(false, sha("c")), sha("b"));
        assert_eq!(trail.step(false, sha("b")), sha("a"));
        assert_eq!(trail.step(false, sha("a")), None);
        assert_eq!(trail.step(true, sha("a")), sha("b"));
        trail.record("b".into());
        assert_eq!(trail.step(true, sha("d")), None);
        assert_eq!(trail.back, ["a", "b"]);
        (0..150).for_each(|n| trail.record(n.to_string()));
        assert_eq!((trail.back.len(), trail.back[0].as_str()), (TRAIL_LIMIT, "50"));
    }

    #[test]
    fn a_commit_id_is_4_to_64_hexadecimal_digits() {
        assert!(is_commit_id(" 1aBc ") && is_commit_id(&"f".repeat(64)));
        assert!(!is_commit_id("abc") && !is_commit_id("main") && !is_commit_id(&"f".repeat(65)) && !is_commit_id("HEAD~1"));
    }
}
