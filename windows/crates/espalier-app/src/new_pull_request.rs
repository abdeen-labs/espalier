// Create Pull Request: the branch to merge into and the one it comes from,
// the title and description as GitHub's form seeds them, and "Create as
// draft". GitHub's refusals show in the sheet, so the pull request can be
// changed and created again (CreatePullRequestSheet).

use crate::motion::Washed;
use espalier_git::{branches_on_remote, GitRuntime, pull_request_seed, urls_match, ExecOptions, PullRequestSeed};
use espalier_github::{Api, NewPullRequest};
use espalier_theme::{metrics, text_style};
use gpui::{div, prelude::*, px, AnyElement, Context, Entity, Focusable, MouseButton, SharedString};

use crate::branches::Sheet;
use crate::changes::{checkbox, Check};
use crate::icons::{icon, Icon};
use crate::style::{card_shadow, mono, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::{MainWindow, Place};

const WIDTH: f32 = 600.;
const DESCRIPTION_HEIGHT: f32 = 200.;
const PICKER_WIDTH: f32 = 320.;
const PICKER_HEIGHT: f32 = 360.;

/// The branch to merge into, and the ones to choose from.
#[derive(Clone)]
pub struct BasePick {
    /// The branches it can merge into, and their commits.
    pub bases: Vec<(String, String)>,
    pub base: Option<String>,
    pub default_base: Option<String>,
    pub is_picking: bool,
    filter: Entity<TextField>,
}

impl BasePick {
    pub fn sha_of(&self, base: Option<&String>) -> Option<&str> {
        self.bases.iter().find(|(name, _)| Some(name) == base).map(|(_, sha)| sha.as_str())
    }

    /// Closes the list of branches; false when it isn't open.
    pub fn close(&mut self) -> bool {
        std::mem::take(&mut self.is_picking)
    }
}

#[derive(Clone)]
pub struct PullRequestSheet {
    title: Entity<TextField>,
    body: Entity<TextField>,
    pub(crate) pick: BasePick,
    is_draft: bool,
    /// The branch it comes from: its name on GitHub, with its owner when
    /// it's on a fork, and its commit there.
    branch: String,
    head: String,
    head_sha: String,
    /// What the fields were last filled with: what the user wrote stays.
    seed: PullRequestSeed,
    problem: Option<String>,
    is_creating: bool,
}

impl PullRequestSheet {
    pub fn is_creating(&self) -> bool {
        self.is_creating
    }

    pub fn can_create(&self, cx: &gpui::App) -> bool {
        !self.title.read(cx).text().trim().is_empty() && self.pick.base.is_some() && !self.is_creating
    }
}

impl MainWindow {
    /// The sheet for the current branch, or GitHub's form in the browser
    /// when nobody is signed in to the repository's server.
    pub(crate) fn open_new_pull_request(&mut self, cx: &mut Context<Self>) {
        let (Some(link), Some(runtime), Ok(s)) = (self.github.link.clone(), self.runtime.clone(), &self.repo.snapshot) else { return };
        if link.account.is_none() {
            return self.open_new_pull_request_page(cx);
        }
        let (Some(current), Some(tip)) = (s.status.current_branch.clone(), s.status.current_tip.clone()) else { return };
        let branch = match s.status.current_upstream_branch.as_deref() {
            Some(upstream) => espalier_git::split_upstream(upstream, &s.remotes).1,
            None => current.clone(),
        };
        let is_fork = link.target_web != link.web;
        let head_sha = s.upstream_tips.get(&current).cloned().unwrap_or(tip);
        let chosen = self.github.next_base.take();
        let Some(mut pick) = self.base_pick(&runtime, cx) else { return };
        if chosen.as_ref().is_some_and(|c| pick.bases.iter().any(|(name, _)| name == c)) {
            pick.base = chosen;
        }
        let title = self.pull_request_field("Add a title", None, cx);
        self.pending_focus = Some(title.focus_handle(cx));
        self.repo.sheet = Some(Sheet::PullRequest(Box::new(PullRequestSheet {
            title,
            body: self.pull_request_field("Add a description", Some(10), cx),
            pick,
            is_draft: false,
            head: if is_fork { format!("{}:{branch}", link.owner) } else { branch.clone() },
            branch,
            head_sha,
            seed: PullRequestSeed::default(),
            problem: None,
            is_creating: false,
        })));
        self.seed_pull_request(cx);
        cx.notify();
    }

    /// The branches on the remote pull requests go to (a fork's parent), and
    /// the default one chosen.
    pub(crate) fn base_pick(&self, runtime: &GitRuntime, cx: &mut Context<Self>) -> Option<BasePick> {
        let (link, s) = (self.github.link.as_ref()?, self.repo.snapshot.as_ref().ok()?);
        let is_fork = link.target_web != link.web;
        let target_url = format!("{}.git", link.target_web);
        let parent = self.github.remotes.iter().find(|(_, url)| is_fork && urls_match(url, &target_url)).map(|(name, _)| name.clone());
        let remote = parent.or_else(|| s.remotes.first().cloned())?;
        let bases = branches_on_remote(runtime, &self.repo.path, &remote, &ExecOptions::default()).unwrap_or_default();
        let default = s.default_ref.as_deref().and_then(|r| r.strip_prefix("refs/heads/").or_else(|| r.strip_prefix("refs/remotes/")?.split_once('/').map(|(_, n)| n)));
        let default_base = default.filter(|d| bases.iter().any(|(name, _)| name == d)).map(String::from);
        Some(BasePick { bases, base: default_base.clone(), default_base, is_picking: false, filter: self.pull_request_field("Filter", None, cx) })
    }

    /// The open sheet's choice of base branch.
    fn base_pick_mut(&mut self) -> Option<&mut BasePick> {
        match &mut self.repo.sheet {
            Some(Sheet::PullRequest(sheet)) if !sheet.is_creating => Some(&mut sheet.pick),
            Some(Sheet::PreviewPullRequest(sheet)) => Some(&mut sheet.pick),
            _ => None,
        }
    }

    fn pull_request_field(&self, placeholder: &'static str, lines: Option<usize>, cx: &mut Context<Self>) -> Entity<TextField> {
        let look = FieldLook::body(&self.theme);
        let field = cx.new(|cx| {
            let field = TextField::new(cx, placeholder, lines.is_some(), look);
            match lines {
                Some(lines) => field.showing_lines(lines),
                None => field,
            }
        });
        cx.subscribe(&field, |this, field, event, cx| match event {
            FieldEvent::DeleteBeforeStart | FieldEvent::Key(_) => {}
            FieldEvent::Submit | FieldEvent::Next => {
                // Enter in the list of branches takes the first one.
                let pick = match &this.repo.sheet {
                    Some(Sheet::PullRequest(sheet)) => Some(&sheet.pick),
                    Some(Sheet::PreviewPullRequest(sheet)) => Some(&sheet.pick),
                    _ => None,
                };
                let first = match pick {
                    Some(pick) if pick.is_picking && pick.filter == field => Some(this.base_groups(pick, cx).into_iter().flat_map(|(_, names)| names).next()),
                    _ => None,
                };
                match first {
                    Some(name) => {
                        if let Some(name) = name {
                            this.choose_base(name, cx);
                        }
                    }
                    None => this.confirm_sheet(cx),
                }
            }
            FieldEvent::Changed => cx.notify(),
        })
        .detach();
        field
    }

    /// Fills in the title and description for the base chosen, off the main
    /// thread.
    fn seed_pull_request(&mut self, cx: &mut Context<Self>) {
        let (Some(runtime), Some(Sheet::PullRequest(sheet))) = (self.runtime.clone(), &self.repo.sheet) else { return };
        let (path, branch, head) = (self.repo.path.clone(), sheet.branch.clone(), sheet.head_sha.clone());
        let base = sheet.pick.sha_of(sheet.pick.base.as_ref()).map(String::from);
        let template_at = sheet.pick.sha_of(sheet.pick.default_base.as_ref()).map(String::from).or_else(|| base.clone()).unwrap_or_else(|| head.clone());
        let (asked, title) = (sheet.pick.base.clone(), sheet.title.clone());
        let task = cx
            .background_executor()
            .spawn(async move { pull_request_seed(&runtime, &path, &branch, &head, base.as_deref(), &template_at, &ExecOptions::default()) });
        cx.spawn(async move |this, cx| {
            let seed = task.await;
            this.update(cx, |this, cx| {
                let Some(Sheet::PullRequest(sheet)) = &mut this.repo.sheet else { return };
                if sheet.pick.base != asked || sheet.title != title || sheet.is_creating {
                    return;
                }
                let old = std::mem::replace(&mut sheet.seed, seed.clone());
                for (field, old, new) in [(&sheet.title, old.title, seed.title), (&sheet.body, old.body, seed.body)] {
                    if field.read(cx).text() == old {
                        field.update(cx, |f, cx| f.set_text(&new, cx));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn choose_base(&mut self, name: String, cx: &mut Context<Self>) {
        if let Some(pick) = self.base_pick_mut() {
            pick.base = Some(name);
            pick.is_picking = false;
        }
        match &self.repo.sheet {
            Some(Sheet::PullRequest(sheet)) => {
                self.pending_focus = Some(sheet.title.focus_handle(cx));
                self.seed_pull_request(cx);
            }
            Some(Sheet::PreviewPullRequest(_)) => {
                self.pending_focus = Some(self.sheet_focus.clone());
                self.load_preview(cx);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Creates the pull request, then shows its place. The sheet stays open
    /// until GitHub has it.
    pub(crate) fn create_pull_request_now(&mut self, mut sheet: Box<PullRequestSheet>, cx: &mut Context<Self>) {
        let link = self.github.link.clone();
        let account = link.as_ref().and_then(|l| l.account.clone());
        let (Some(link), Some(account), Some(base), true) = (link, account, sheet.pick.base.clone(), sheet.can_create(cx)) else {
            self.repo.sheet = Some(Sheet::PullRequest(sheet));
            return;
        };
        let new = NewPullRequest {
            title: sheet.title.read(cx).text().trim().to_string(),
            body: sheet.body.read(cx).text().to_string(),
            head: sheet.head.clone(),
            base,
            is_draft: sheet.is_draft,
        };
        sheet.problem = None;
        sheet.is_creating = true;
        sheet.pick.close();
        self.set_pull_request_read_only(&sheet, true, cx);
        self.repo.sheet = Some(Sheet::PullRequest(sheet));
        let (transport, path) = (self.github.transport.clone(), self.repo.path.clone());
        let task = cx.background_executor().spawn(async move {
            let api = Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport };
            api.create_pull_request(&link.target.0, &link.target.1, &new)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                // Another repository may be open by now.
                if this.repo.path != path {
                    return;
                }
                let Some(Sheet::PullRequest(mut sheet)) = this.repo.sheet.take() else { return };
                match result {
                    Ok(pull) => {
                        let number = pull.number;
                        let pulls = this.github.pulls.get_or_insert_default();
                        pulls.retain(|p| p.number != number);
                        pulls.insert(0, pull);
                        this.refresh_pull_requests(cx);
                        this.show_place(Place::PullRequest(number), cx);
                    }
                    Err(problem) => {
                        sheet.problem = Some(problem);
                        sheet.is_creating = false;
                        this.set_pull_request_read_only(&sheet, false, cx);
                        this.repo.sheet = Some(Sheet::PullRequest(sheet));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn set_pull_request_read_only(&self, sheet: &PullRequestSheet, read_only: bool, cx: &mut Context<Self>) {
        for field in [&sheet.title, &sheet.body] {
            field.update(cx, |f, cx| f.set_read_only(read_only, cx));
        }
    }

    // MARK: - Drawing

    pub(crate) fn pull_request_sheet(&self, sheet: &PullRequestSheet, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let label = |text: &str| sans(div(), &t, text_style::CALLOUT, 600).text_color(t.col(d.text2)).child(text.to_string());
        let group = || div().flex().flex_col().gap(px(8.));
        let word = |text: &str| sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(text.to_string());

        let picker = self.base_button(&sheet.pick, cx);
        let head = self.head_capsule(&sheet.head);
        let branches = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(word("Merge into"))
            .child(picker)
            .child(word("from"))
            .child(div().min_w_0().flex().items_center().child(head).child(word(".")));

        let title = div().h(px(metrics::control::REGULAR)).px(px(12.)).flex().items_center().rounded_full().bg(t.col(d.field));
        let title = title.child(div().flex_1().min_w_0().child(sheet.title.clone()));
        let body = div().h(px(DESCRIPTION_HEIGHT)).px(px(12.)).py(px(6.)).overflow_hidden().rounded(px(d.radii.row)).bg(t.col(d.field)).child(sheet.body.clone());
        let is_draft = sheet.is_draft;
        let draft = sans(div(), &t, text_style::BODY, 400)
            .id("create-as-draft")
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer().dims()
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(Sheet::PullRequest(sheet)) = &mut this.repo.sheet {
                    sheet.is_draft ^= !sheet.is_creating;
                }
                cx.notify();
            }))
            .child(checkbox(&t, if is_draft { Check::On } else { Check::Off }, !sheet.is_creating))
            .child("Create as draft");
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(branches)
            .child(group().child(label("Title")).child(title))
            .child(group().child(label("Description")).child(body))
            .child(div().flex().child(draft))
            .children(sheet.problem.clone().map(|p| self.icon_line(Icon::StatusInvalid, d.delete, d.delete, p)));
        let repository = self.github.link.as_ref().map(|l| format!("{}/{}", l.target.0, l.target.1));
        let confirm = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.confirm_sheet(cx));
        self.modal_card(
            "Create Pull Request".into(),
            repository,
            WIDTH,
            Some(content),
            Some("Cancel".into()),
            Some("Create Pull Request".into()),
            sheet.can_create(cx),
            confirm,
            cx,
        )
    }

    /// "base: main", which opens the list of branches.
    pub(crate) fn base_button(&self, pick: &BasePick, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let d = &t.definition;
        let base = pick.base.as_deref().map_or("base: Choose…".to_string(), |b| format!("base: {b}"));
        let picker = mono(self.small_button("pull-request-base", ""), &t, 11.5, 500)
            .gap(px(4.))
            .child(base)
            .child(icon(Icon::ChevronDown, 9., t.col(d.text2)))
            .on_click(cx.listener(|this, _, _, cx| {
                let filter = this.base_pick_mut().and_then(|pick| {
                    pick.is_picking = !pick.is_picking;
                    pick.is_picking.then(|| pick.filter.clone())
                });
                if let Some(filter) = filter {
                    filter.update(cx, |f, cx| f.set_text("", cx));
                    this.pending_focus = Some(filter.focus_handle(cx));
                }
                cx.notify();
            }));
        div().relative().child(picker).children(pick.is_picking.then(|| self.base_picker(pick, cx)))
    }

    /// The branch it comes from, on a pill.
    pub(crate) fn head_capsule(&self, name: &str) -> gpui::Div {
        let t = self.theme;
        let d = &t.definition;
        sans(div().h(px(18.)).px(px(7.)).flex().items_center().min_w_0().rounded_full().bg(t.col(d.field)), &t, 11., 600)
            .text_color(t.col(d.text2))
            .child(div().truncate().child(name.to_string()))
    }

    /// The branches it can merge into: the default one, the ones checked
    /// out last, then the rest, best matches of the filter first.
    fn base_groups(&self, pick: &BasePick, cx: &gpui::App) -> Vec<(Option<&'static str>, Vec<String>)> {
        let filter = pick.filter.read(cx).text().trim().to_lowercase();
        let recent = self.repo.snapshot.as_ref().map(|s| s.recent.as_slice()).unwrap_or_default();
        let is_default = |name: &str| pick.default_base.as_deref() == Some(name);
        let is_recent = |name: &str| !is_default(name) && recent.iter().any(|r| r == name);
        let all = || pick.bases.iter().map(|(name, _)| name.clone());
        let groups: [(Option<&str>, Vec<String>); 3] = [
            (None, all().filter(|n| is_default(n)).collect()),
            (None, all().filter(|n| is_recent(n)).collect()),
            (Some("Remote Branches"), all().filter(|n| !is_default(n) && !is_recent(n)).collect()),
        ];
        let ranked = groups.into_iter().map(|(title, names)| {
            let mut names: Vec<(i32, String)> = names.into_iter().filter_map(|n| Some((branch_score(&n, &filter)?, n))).collect();
            names.sort_by_key(|(score, _)| -score);
            (title, names.into_iter().map(|(_, n)| n).collect::<Vec<_>>())
        });
        ranked.filter(|(_, names)| !names.is_empty()).collect()
    }

    fn base_picker(&self, pick: &BasePick, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let mut list = div().id("base-branches").flex_1().min_h_0().overflow_y_scroll().flex().flex_col();
        let groups = self.base_groups(pick, cx);
        if groups.is_empty() {
            let text = if pick.bases.is_empty() { "No Branches" } else { "No Matching Branches" };
            list = list.child(sans(div().p(px(16.)).flex().justify_center(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(text));
        }
        for (title, names) in groups {
            list = list.children(title.map(|title| {
                let label = sans(div(), &t, text_style::SUBHEADLINE, 600).text_color(t.col(d.text3)).child(title);
                div().px(px(10.)).pt(px(8.)).pb(px(4.)).flex().items_center().gap(px(8.)).child(icon(Icon::RemoteBranches, 11., t.col(d.text3))).child(label)
            }));
            for name in names {
                let is_chosen = pick.base.as_ref() == Some(&name);
                let color = self.repo.snapshot.as_ref().ok().and_then(|s| s.branch_color(&name)).unwrap_or(d.trunk());
                let row = div()
                    .id(SharedString::from(format!("base-{name}")))
                    .h(px(30.))
                    .flex_shrink_0()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(d.radii.row))
                    .cursor_pointer()
                    .when(is_chosen, |r| r.bg(t.col(d.selection)))
                    .when(!is_chosen, |r| r.row_wash(t.col(t.definition.hover)));
                let label = sans(div().flex_1().min_w_0().truncate(), &t, text_style::BODY, 500).text_color(t.col(d.text)).child(name.clone());
                let choose = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| this.choose_base(name.clone(), cx));
                list = list.child(row.on_click(choose).child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(t.col(color))).child(label));
            }
        }
        let filter = div()
            .h(px(metrics::control::REGULAR))
            .flex_shrink_0()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded_full()
            .bg(t.col(d.field))
            .child(icon(Icon::Search, 12., t.col(d.text3)))
            .child(div().flex_1().min_w_0().child(pick.filter.clone()));
        let card = div()
            .id("base-picker")
            .occlude()
            .mt(px(4.))
            .w(px(PICKER_WIDTH))
            .h(px(PICKER_HEIGHT))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if let Some(pick) = this.base_pick_mut() {
                    pick.close();
                }
                cx.notify();
            }))
            .child(sans(div(), &t, text_style::HEADLINE, 700).text_color(t.col(d.text)).child("Base Branch"))
            .child(filter)
            .child(list);
        let below = div().absolute().top_full().left_0();
        below.child(gpui::deferred(gpui::anchored().snap_to_window_with_margin(px(8.)).child(card))).into_any_element()
    }
}

/// How well a branch's name matches a lowercase filter: at its start, at a
/// word's, anywhere, or its letters in order. None when it doesn't.
pub(crate) fn branch_score(name: &str, filter: &str) -> Option<i32> {
    let name = name.to_lowercase();
    if name.starts_with(filter) {
        return Some(4);
    }
    if let Some(at) = name.find(filter) {
        return Some(if name[..at].ends_with(['/', '-', '_', '.']) { 3 } else { 2 });
    }
    let mut letters = name.chars();
    filter.chars().all(|wanted| letters.any(|c| c == wanted)).then_some(1)
}
