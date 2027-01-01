// The toolbar's sync button (SyncAction, SyncButton.swift): what it does
// now, fetching, pulling and pushing, the tags and other remotes a push
// takes along, stopping one that hangs, and the background fetch's failure.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use espalier_git::{describe_error, pull, push_all, split_upstream, ExecOptions, GitError, GitRuntime, PushRequest, Pushed, Stop, SyncAction};
use espalier_theme::{metrics, text_style};
use gpui::{div, prelude::*, px, AnyElement, Context, Pixels, Point, Window};

use crate::branches::{Notice, Question};
use crate::discarding::Confirmed;
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::store::same_path;
use crate::style::{card_shadow, sans, ThemeExt};
use crate::views::MainWindow;

/// How often a running fetch, pull or push is looked at for hanging.
const LOOKS_EVERY: Duration = Duration::from_secs(1);
/// Metrics.Popover.
const POPOVER_WIDTH: f32 = 320.;
const POPOVER_PADDING: f32 = 16.;
const FORCE_PUSH_WARNING: &str = "Force pushing rewrites the branch's history on the remote. Anyone working on this branch will need to reset their local branch to match it.";

#[derive(Default)]
pub struct Syncing {
    /// The running fetch, pull or push, to stop it.
    pub(crate) stop: Option<Stop>,
    /// Why the last background fetch of a repository failed.
    failure: Option<(PathBuf, String)>,
    /// Where its details were asked for, while they show.
    pub(crate) failure_at: Option<Point<Pixels>>,
}

/// "main to origin, mirror, and backup".
pub(crate) fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    }
}

impl MainWindow {
    // MARK: What it does

    /// "Pull origin", or with Rebase where the repository's set to.
    pub(crate) fn pull_title(&self, remote: &str) -> String {
        let rebases = self.repo.snapshot.as_ref().is_ok_and(|s| s.pull_rebases);
        if rebases { format!("Pull {remote} with Rebase") } else { format!("Pull {remote}") }
    }

    /// The other remotes a push can go to too, and whether it does.
    pub(crate) fn push_destinations(&self) -> Vec<(String, bool)> {
        let Ok(s) = &self.repo.snapshot else { return Vec::new() };
        let upstream = s.status.current_upstream_branch.as_deref().map(|u| split_upstream(u, &s.remotes).0);
        let current = upstream.or_else(|| s.remotes.first().cloned());
        s.push_remotes.iter().filter(|(name, _)| Some(name) != current.as_ref()).cloned().collect()
    }

    /// What follows a push's remote in its title: " and mirror", or
    /// " and 2 More".
    pub(crate) fn also_pushed_to(&self) -> String {
        let names: Vec<String> = self.push_destinations().into_iter().filter(|(_, is_on)| *is_on).map(|(name, _)| name).collect();
        match names.as_slice() {
            [] => String::new(),
            [name] => format!(" and {name}"),
            names => format!(" and {} More", names.len()),
        }
    }

    /// What the sync button does now.
    pub(crate) fn sync_action(&self) -> Option<SyncAction> {
        let snapshot = self.repo.snapshot.as_ref().ok()?;
        let action = SyncAction::for_status(&snapshot.status, &snapshot.remotes);
        // Diverged only because the app rewrote what was pushed.
        if let SyncAction::Pull { remote, ahead: ahead @ 1.., behind } = &action {
            let branch = snapshot.status.current_branch.as_deref().unwrap_or_default();
            if self.rewrite_lease(branch).is_some() {
                return Some(SyncAction::ForcePush { remote: remote.clone(), ahead: *ahead, behind: *behind });
            }
        }
        match action {
            // Only tags to push.
            SyncAction::Fetch { remote } if snapshot.status.ahead_behind == Some((0, 0)) && !self.tags_to_push().is_empty() => {
                Some(SyncAction::Push { remote, ahead: 0 })
            }
            action => Some(action),
        }
    }

    // MARK: Tags waiting to be pushed

    /// The tags made here that aren't on the remote yet.
    pub(crate) fn tags_to_push(&self) -> &[String] {
        self.store.record(&self.repo.path).map_or(&[], |r| &r.tags_to_push)
    }

    pub(crate) fn is_waiting_to_be_pushed(&self, tag: &str) -> bool {
        self.tags_to_push().iter().any(|t| t == tag)
    }

    /// The commit's arrow says what: itself, or its tags.
    pub(crate) fn unpushed_tooltip(&self, sha_is_local: bool, tags: &[String]) -> Option<String> {
        if self.repo.snapshot.as_ref().is_ok_and(|s| s.remotes.is_empty()) {
            return None;
        }
        if sha_is_local {
            return Some("This commit has not been pushed to the remote repository".into());
        }
        match tags.iter().filter(|t| self.is_waiting_to_be_pushed(t)).count() {
            0 => None,
            1 => Some("This commit has 1 tag to push".into()),
            n => Some(format!("This commit has {} tags to push", crate::formatting::count(n))),
        }
    }

    pub(crate) fn queue_tag(&mut self, name: String) {
        if self.is_waiting_to_be_pushed(&name) {
            return;
        }
        if let Some(record) = self.store.record_mut(&self.repo.path.clone()) {
            record.tags_to_push.push(name);
            self.store.save();
        }
    }

    /// Takes tags off those waiting: pushed, or deleted.
    pub(crate) fn unqueue_tags(&mut self, path: &std::path::Path, tags: &[String]) {
        if tags.is_empty() {
            return;
        }
        if let Some(record) = self.store.record_mut(path) {
            record.tags_to_push.retain(|t| !tags.contains(t));
            self.store.save();
        }
    }

    /// Forgets waiting tags the repository no longer has.
    pub(crate) fn reconcile_tags(&mut self) {
        let Ok(s) = &self.repo.snapshot else { return };
        let gone: Vec<String> = self.tags_to_push().iter().filter(|t| !s.tags.iter().any(|(name, _)| name == *t)).cloned().collect();
        self.unqueue_tags(&self.repo.path.clone(), &gone);
    }

    /// Forgets the rewritten branches that are gone, or whose upstream
    /// moved since: forcing would no longer replace just what was rewritten.
    pub(crate) fn reconcile_rewrites(&mut self) {
        let Ok(s) = self.repo.snapshot.clone() else { return };
        let Some(record) = self.store.record_mut(&self.repo.path).filter(|r| !r.rewritten.is_empty() && !s.branches.is_empty()) else { return };
        let before = record.rewritten.len();
        record.rewritten.retain(|name, tip| s.upstream_tips.get(name) == Some(tip));
        if record.rewritten.len() != before {
            self.store.save();
        }
    }

    // MARK: Running it

    /// Runs `job` like `run`, and offers Stop once git says nothing for a
    /// while. Stopping it is no error.
    fn run_sync_job<T: Send + 'static>(
        &mut self,
        label: String,
        cx: &mut Context<Self>,
        job: impl FnOnce(&GitRuntime, &std::path::Path, &ExecOptions) -> Result<T, GitError> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, GitError>) + 'static,
    ) {
        if self.repo.busy.is_some() || self.runtime.is_none() {
            return;
        }
        let stop = Stop::default();
        self.repo.syncing.stop = Some(stop.clone());
        let watched = self.repo.path.clone();
        cx.spawn({
            let stop = stop.clone();
            async move |this, cx| loop {
                cx.background_executor().timer(LOOKS_EVERY).await;
                let hanging = {
                    let stop = stop.clone();
                    cx.background_executor().spawn(async move { stop.is_hanging() }).await
                };
                let goes_on = this.update(cx, |this, cx| this.in_repository(&watched, cx, |this, cx| {
                    let is_running = this.repo.busy.is_some() && this.repo.syncing.stop.is_some();
                    if is_running && this.repo.offers_stop != hanging {
                        this.repo.offers_stop = hanging;
                        cx.notify();
                    }
                    is_running
                }));
                if !goes_on.ok().flatten().unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
        self.run(
            label,
            cx,
            move |rt, path, opts| job(rt, path, &ExecOptions { stop: Some(stop), ..opts.clone() }),
            move |this, result| {
                this.repo.syncing.stop = None;
                this.repo.offers_stop = false;
                let was_stopped = matches!(result, Err(GitError::Stopped));
                done(this, result);
                if was_stopped {
                    this.repo.notice.take_if(|n| n.is_error());
                }
            },
        );
    }

    pub(crate) fn stop_sync(&mut self, cx: &mut Context<Self>) {
        if let Some(stop) = &self.repo.syncing.stop {
            stop.stop();
            self.repo.offers_stop = false;
            cx.notify();
        }
    }

    /// Stops the fetch or push of every repository, as the app quits.
    pub(crate) fn stop_every_sync(&mut self, cx: &mut Context<Self>) {
        self.stop_sync(cx);
        for stop in self.parked_stops() {
            stop.stop();
        }
    }

    /// Fetches the current branch's remote, or the default one.
    pub(crate) fn fetch_now(&mut self, cx: &mut Context<Self>) {
        let Ok(s) = &self.repo.snapshot else { return };
        let remotes = espalier_git::remotes_to_fetch(s.status.current_upstream_branch.as_deref(), &s.remotes, false);
        let Some(remote) = remotes.first().cloned() else { return };
        self.run_sync_job(format!("Fetching {remote}"), cx, move |rt, path, opts| espalier_git::fetch_and_fast_forward(rt, path, &remotes, opts), |this, result| match result {
            Ok(()) => this.repo.syncing.failure = None,
            Err(error) => this.fail(&error, Some(Rc::new(Self::fetch_now))),
        });
    }

    /// The push of the current branch to its upstream, or to publish it.
    pub(crate) fn push_request(&self) -> Option<PushRequest> {
        let s = self.repo.snapshot.as_ref().ok()?;
        let branch = s.status.current_branch.clone()?;
        // An upstream that's gone from its remote is pushed there again,
        // under the same name.
        let upstream = s.status.current_upstream_branch.as_deref().map(|u| split_upstream(u, &s.remotes));
        let (remote, remote_branch) = match upstream.filter(|(remote, name)| s.remotes.contains(remote) && !name.is_empty()) {
            Some((remote, name)) => (remote, Some(name)),
            None => (s.remotes.first()?.clone(), None),
        };
        Some(PushRequest { remote, branch, remote_branch, tags: self.tags_to_push().to_vec(), ..Default::default() })
    }

    /// Pushes, then hands what came of it to `done` once what the push took
    /// along is noted.
    pub(crate) fn push_with(&mut self, request: PushRequest, cx: &mut Context<Self>, done: impl FnOnce(&mut Self, Result<(), GitError>) + 'static) {
        let label = match request.remote_branch {
            Some(_) => format!("Pushing to {}", request.remote),
            None => format!("Publishing {}", request.branch),
        };
        let (path, sent) = (self.repo.path.clone(), request.clone());
        self.run_sync_job(label, cx, move |rt, path, opts| push_all(rt, path, &request, opts), move |this, result| {
            let result = result.map(|pushed| {
                this.unqueue_tags(&path, &sent.tags);
                this.tell_pushed(&sent.branch, &sent.remote, pushed);
            });
            done(this, result);
        });
    }

    /// Says where else a push went, and what failed after it.
    pub(crate) fn tell_pushed(&mut self, branch: &str, remote: &str, pushed: Pushed) {
        let taken: Vec<String> = pushed.others.iter().filter(|(_, failure)| failure.is_none()).map(|(name, _)| name.clone()).collect();
        if !taken.is_empty() {
            let names: Vec<String> = [remote.to_string()].into_iter().chain(taken).collect();
            self.repo.notice = Some(Notice::done(format!("Pushed {branch} to {}", listed(&names))));
        }
        let failures = pushed.others.into_iter().filter_map(|(name, failure)| Some(format!("Couldn't push to {name}. {}", describe_error(&failure?))));
        let failed_fetch = pushed.fetch_failure.filter(|e| !matches!(e, GitError::Stopped)).map(|e| describe_error(&e));
        let problems: Vec<String> = failures.chain(failed_fetch).collect();
        if !problems.is_empty() {
            self.repo.notice = Some(Notice::error(problems.join("\n\n")));
        }
    }

    fn push_failed(&mut self, error: GitError, retry: crate::failures::Retry) {
        self.repo.creates_pull_request = false;
        if !self.offer_bypass(&error) && !self.offer_fork(&error) {
            self.fail(&error, Some(retry));
        }
    }

    /// Pushes the current branch after a commit, publishing one that isn't
    /// on a remote yet.
    pub(crate) fn push_commits(&mut self, cx: &mut Context<Self>) {
        if self.repo.snapshot.as_ref().map_or(true, |s| s.status.current_branch.is_none()) {
            return;
        }
        match self.push_request() {
            Some(request) => self.push_with(request, cx, |this, result| {
                if let Err(error) = result {
                    this.push_failed(error, Rc::new(Self::push_commits));
                }
            }),
            None => self.repo.notice = Some(Notice::error("The commit wasn't pushed: this repository has no remote.".into())),
        }
    }

    /// Runs the sync button's action.
    pub(crate) fn run_sync(&mut self, cx: &mut Context<Self>) {
        match self.sync_action() {
            Some(SyncAction::NoRemote) => self.open_publish_sheet(cx),
            Some(SyncAction::ForcePush { .. }) => self.request_force_push(cx),
            Some(SyncAction::Fetch { .. }) => self.fetch_now(cx),
            Some(SyncAction::PublishBranch { .. } | SyncAction::Push { .. }) => self.push_commits(cx),
            Some(SyncAction::Pull { .. }) => {
                let Some(request) = self.push_request() else { return };
                self.run_sync_job(format!("Pulling {}", request.remote), cx, move |rt, path, opts| pull(rt, path, &request.remote, opts), |this, result| {
                    if let Err(error) = result {
                        this.repo.creates_pull_request = false;
                        this.fail(&error, Some(Rc::new(Self::run_sync)));
                    }
                });
            }
            Some(SyncAction::DetachedHead) | None => {}
        }
    }

    pub(crate) fn request_force_push(&mut self, cx: &mut Context<Self>) {
        let Ok(s) = &self.repo.snapshot else { return };
        let (Some(upstream), Some(branch)) = (s.status.current_upstream_branch.clone(), s.status.current_branch.clone()) else { return };
        // Where the upstream was when the app rewrote the branch, else where
        // it's shown to be as this is asked: never a commit fetched since.
        let recorded = self.store.record(&self.repo.path).and_then(|r| r.rewritten.get(&branch).cloned());
        let lease = recorded.or_else(|| self.upstream_tip(&branch));
        self.ask(Question {
            title: "Force Push?".into(),
            message: format!("Force pushing rewrites the history of {upstream}. Anyone working on this branch will need to reset their local branch to match it."),
            button: "Force Push".into(),
            action: Confirmed::ForcePush { branch, lease },
        }, cx);
    }

    pub(crate) fn force_push_now(&mut self, branch: String, lease: Option<String>, cx: &mut Context<Self>) {
        let Some(request) = self.push_request().filter(|r| r.remote_branch.is_some()) else { return };
        if request.branch != branch {
            self.repo.notice = Some(Notice::error("The current branch changed, so nothing was pushed.".into()));
            return;
        }
        let path = self.repo.path.clone();
        let again = (branch.clone(), lease.clone());
        self.push_with(PushRequest { force: true, lease, ..request }, cx, move |this, result| match result {
            Ok(()) => {
                if let Some(record) = this.store.record_mut(&path) {
                    record.rewritten.remove(&branch);
                }
                this.store.save();
            }
            Err(error) => this.push_failed(error, Rc::new(move |this: &mut Self, cx: &mut Context<Self>| this.force_push_now(again.0.clone(), again.1.clone(), cx))),
        });
    }

    pub(crate) fn toggle_push_destination(&mut self, name: String, is_on: bool, cx: &mut Context<Self>) {
        self.run(format!("Changing {name}"), cx, move |rt, path, opts| espalier_git::set_push_destination(rt, path, &name, is_on, opts), |this, result| {
            if let Err(error) = result {
                this.fail(&error, None);
            }
        });
    }

    // MARK: Its words

    /// The button's tooltip and its menu's heading; while something runs,
    /// what it is and git's step.
    pub(crate) fn sync_detail(&self) -> String {
        if let Some(label) = &self.repo.busy {
            let step = self.repo.syncing.stop.as_ref().and_then(|s| s.says());
            return format!("{label}\n{}", step.as_deref().unwrap_or("Hang on…"));
        }
        match self.sync_action() {
            Some(SyncAction::NoRemote) => "Publish this repository to GitHub".into(),
            Some(SyncAction::DetachedHead) => {
                let rebases = self.repo.snapshot.as_ref().is_ok_and(|s| matches!(s.in_progress, Some(espalier_git::InProgress::Rebase { .. })));
                if rebases { "Rebase in progress".into() } else { "Can't publish a detached HEAD".into() }
            }
            Some(SyncAction::PublishBranch { .. }) if self.github.link.is_some() => "Publish this branch to GitHub".into(),
            Some(SyncAction::PublishBranch { .. }) => "Publish this branch to the remote".into(),
            Some(_) => match self.repo.snapshot.as_ref().ok().and_then(|s| crate::views::last_fetched(&s.git_dir)) {
                Some(seconds) => format!("Last fetched {}", crate::formatting::relative_time(seconds)),
                None => "Never fetched".into(),
            },
            None => String::new(),
        }
    }

    /// The arrow beside the sync button: what else it can do, the other
    /// remotes a push goes to, and the background fetch's failure.
    pub(crate) fn sync_menu(&self) -> Vec<MenuEntry> {
        let action = self.sync_action();
        let mut entries = Vec::new();
        if let Some(SyncAction::PublishBranch { remote } | SyncAction::Push { remote, .. } | SyncAction::Pull { remote, .. } | SyncAction::ForcePush { remote, .. }) = &action {
            entries.push(MenuEntry::Alternative {
                glyph: Icon::Fetch,
                label: format!("Fetch {remote}"),
                description: format!("Fetch the latest changes from {remote}"),
                action: MenuAction::Fetch,
            });
        }
        if let Some(SyncAction::Pull { remote, ahead: 1.., .. }) = &action {
            let asks = self.store.preferences.confirm.force_push;
            let description = format!("Overwrite any changes on {remote} with your local changes");
            entries.push(MenuEntry::Alternative {
                glyph: Icon::ForcePush,
                label: format!("Force Push {remote}{}", if asks { "…" } else { "" }),
                description: if asks { description } else { format!("{description}\nWarning: {FORCE_PUSH_WARNING}") },
                action: MenuAction::ForcePush,
            });
        }
        let pushes = !matches!(action, Some(SyncAction::NoRemote | SyncAction::DetachedHead) | None);
        let destinations = if pushes { self.push_destinations() } else { Vec::new() };
        let has_failure = self.fetch_failure().is_some();
        if entries.is_empty() && destinations.is_empty() && !has_failure {
            return entries;
        }
        if !entries.is_empty() {
            entries.insert(0, MenuEntry::Header(self.sync_detail()));
        }
        if !destinations.is_empty() {
            if !entries.is_empty() {
                entries.push(MenuEntry::Separator);
            }
            entries.push(MenuEntry::Header("Also Push To".into()));
            entries.extend(destinations.into_iter().map(|(name, is_on)| MenuEntry::choice(&name, "", is_on, MenuAction::PushAlsoTo(name.clone(), !is_on))));
        }
        if has_failure {
            if !entries.is_empty() {
                entries.push(MenuEntry::Separator);
            }
            entries.push(MenuEntry::item("Background Fetch Failed — Show Details…", MenuAction::ShowFetchFailure));
        }
        entries
    }

    // MARK: The background fetch

    /// Why this repository's last background fetch failed.
    pub(crate) fn fetch_failure(&self) -> Option<&str> {
        self.repo.syncing.failure.as_ref().filter(|(path, _)| same_path(path, &self.repo.path)).map(|(_, why)| why.as_str())
    }

    pub(crate) fn background_fetch_ended(&mut self, path: PathBuf, result: Result<(), GitError>) {
        self.repo.syncing.failure = result.err().map(|error| (path, describe_error(&error)));
    }

    pub(crate) fn show_fetch_failure(&mut self, window: &Window) {
        // Under the button, at the toolbar's end.
        self.repo.syncing.failure_at = Some(gpui::point(window.viewport_size().width - px(120.), px(metrics::toolbar::HEIGHT)));
    }

    pub(crate) fn close_fetch_failure(&mut self) -> bool {
        self.repo.syncing.failure_at.take().is_some()
    }

    pub(crate) fn fetch_failure_card(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, why) = (self.repo.syncing.failure_at?, self.fetch_failure()?.to_string());
        let t = self.theme;
        let d = &t.definition;
        let left = (at.x - px(POPOVER_WIDTH)).min(window.viewport_size().width - px(POPOVER_WIDTH + 12.)).max(px(12.));
        let card = div()
            .id("fetch-failure")
            .absolute()
            .left(left)
            .top(at.y)
            .w(px(POPOVER_WIDTH))
            .p(px(POPOVER_PADDING))
            .flex()
            .flex_col()
            .gap(px(metrics::INSET_SMALL))
            .rounded(px(22.))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(metrics::INSET_SMALL))
                    .child(icon(Icon::StatusWarning, 14., t.col(d.modified)))
                    .child(sans(div(), &t, 15., if d.is_frost() { 600 } else { 700 }).text_color(t.col(d.text)).child("Background Fetch Failed")),
            )
            .child(sans(div(), &t, text_style::CAPTION, 400).text_color(t.col(d.text2)).child(why))
            .child(
                div().pt(px(4.)).flex().justify_end().child(self.small_button("retry-fetch", "Retry").on_click(cx.listener(|this, _, _, cx| {
                    this.close_fetch_failure();
                    this.fetch_now(cx);
                    cx.notify();
                }))),
            );
        let close = cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
            this.close_fetch_failure();
            cx.notify();
        });
        Some(div().id("fetch-failure-layer").absolute().inset_0().occlude().on_mouse_down(gpui::MouseButton::Left, close).child(card).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::listed;

    #[test]
    fn names_are_listed_with_and() {
        let names: Vec<String> = ["origin", "mirror", "backup"].map(String::from).to_vec();
        assert_eq!(listed(&names[..2]), "origin and mirror");
        assert_eq!(listed(&names), "origin, mirror, and backup");
    }
}
