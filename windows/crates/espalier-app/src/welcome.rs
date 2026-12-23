// The welcome flow (WelcomeView.swift, ConfigureGitStep.swift), which fills
// the window the first time Espalier opens: signing in, or skipping it, then
// the name and email git commits with. It ends with Finish.

use std::path::PathBuf;
use std::sync::Arc;

use espalier_git::{config_lock_file, global_settings, set_global_value, ExecOptions, GlobalSettings};
use espalier_github::{is_dot_com, is_email_of, preferred_email, Account, AvatarUser};
use espalier_theme::{metrics, text_style, Appearance};
use gpui::{div, prelude::*, px, AnimationExt, AnyElement, Context, Div, Entity, Focusable, Image, ImageFormat, Window, WindowControlArea};

use crate::branches::{CapsuleKind, Notice};
use crate::commit_identities::{email_choices, name_problem};
use crate::icons::Icon;
use crate::menu::{MenuAction, MenuEntry};
use crate::repository_settings::RepositoryChoice;
use crate::settings::home;
use crate::style::{card_shadow, hsla, sans, ThemeExt};
use crate::text_field::TextField;
use crate::views::MainWindow;

const CARD_WIDTH: f32 = 580.;
const CARD_RADIUS: f32 = 32.;
const MARGIN: f32 = 24.;
const BAND_HEIGHT: f32 = 132.;
const MARK_SIZE: f32 = 148.;
const TITLE_SIZE: f32 = 36.;
const TEXT_WIDTH: f32 = 440.;
const FORM_WIDTH: f32 = 480.;
const BUTTON_WIDTH: f32 = 300.;
const BUTTON_HEIGHT: f32 = 34.;
const AVATAR: f32 = 28.;
const SECTIONS: f32 = 24.;
const DOT: f32 = 8.;
const CURRENT_DOT: f32 = 24.;

#[derive(Default)]
pub struct Welcome {
    /// The second step's state; the first shows without it.
    git: Option<ConfigureGit>,
    /// The accounts from before the sign-in sheet opened.
    accounts_before: Option<Vec<String>>,
    hero: std::cell::RefCell<Option<(bool, Arc<Image>)>>,
}

struct ConfigureGit {
    /// Whether the signed-in account's name and email are used.
    uses_account: bool,
    name: Entity<TextField>,
    email: Entity<TextField>,
    account_email: String,
    configured: GlobalSettings,
    locked: Option<PathBuf>,
}

/// What Finish writes: what differs from what's configured, but nothing
/// that's empty.
fn changes(configured: &GlobalSettings, name: &str, email: &str) -> Vec<(&'static str, String)> {
    let new = |key, value: &str, old: &Option<String>| (!value.is_empty() && old.as_deref() != Some(value)).then(|| (key, value.to_string()));
    new("user.name", name, &configured.name).into_iter().chain(new("user.email", email, &configured.email)).collect()
}

fn account_name(account: &Account) -> String {
    if account.name.is_empty() { account.login.clone() } else { account.name.clone() }
}

impl MainWindow {
    fn sign_in_from_welcome(&mut self, enterprise: bool, cx: &mut Context<Self>) {
        let before = self.github.accounts.accounts().iter().map(Account::key).collect();
        if let Some(welcome) = &mut self.welcome {
            welcome.accounts_before = Some(before);
        }
        self.open_sign_in(enterprise, None, cx);
    }

    /// Goes on to Configure Git once the sign-in sheet closed with an
    /// account; a cancelled one stays.
    pub(crate) fn follow_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.is_some() || self.welcome.is_none() {
            return;
        }
        let accounts: Vec<String> = self.github.accounts.accounts().iter().map(Account::key).collect();
        let before = self.welcome.as_mut().and_then(|w| w.accounts_before.take());
        if before.is_some_and(|before| accounts.iter().any(|key| !before.contains(key))) {
            self.configure_git(cx);
        }
        if window.focused(cx).is_none() {
            window.focus(&self.sheet_focus, cx);
        }
    }

    fn configure_git(&mut self, cx: &mut Context<Self>) {
        let account = self.github.accounts.accounts().first().cloned();
        let configured = self.runtime.as_ref().and_then(|rt| global_settings(rt, &home(), &ExecOptions::default()).ok()).unwrap_or_default();
        let set = |value: &Option<String>| value.clone().filter(|v| !v.is_empty());
        let preferred = account.as_ref().map(preferred_email).unwrap_or_default();
        let name = set(&configured.name).or(account.as_ref().map(account_name)).unwrap_or_default();
        let email = set(&configured.email).unwrap_or_else(|| preferred.clone());
        let choices = account.as_ref().map(|a| email_choices(std::slice::from_ref(a))).unwrap_or_default();
        let is_offered = choices.is_empty() || choices.iter().any(|(e, _)| *e == preferred);
        let git = ConfigureGit {
            // Finish keeps an author that's configured already.
            uses_account: account.is_some() && !(set(&configured.name).is_some() && set(&configured.email).is_some()),
            name: self.plain_field("Your Name", &name, cx),
            email: self.plain_field("name@example.com", &email, cx),
            account_email: if is_offered { preferred } else { choices[0].0.clone() },
            configured,
            locked: None,
        };
        self.pending_focus = Some(if git.uses_account { self.sheet_focus.clone() } else { git.name.focus_handle(cx) });
        if let Some(welcome) = &mut self.welcome {
            welcome.git = Some(git);
        }
        cx.notify();
    }

    pub(crate) fn choose_welcome_email(&mut self, email: String) {
        if let Some(git) = self.welcome.as_mut().and_then(|w| w.git.as_mut()) {
            git.account_email = email;
        }
    }

    /// Escape: back to the first step.
    pub(crate) fn leave_welcome_step(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(welcome) = &mut self.welcome else { return false };
        welcome.git = None;
        self.pending_focus = Some(self.sheet_focus.clone());
        cx.notify();
        true
    }

    /// The name and email to save.
    fn welcome_author(&self, git: &ConfigureGit, cx: &gpui::App) -> (String, String) {
        match self.github.accounts.accounts().first().filter(|_| git.uses_account) {
            Some(account) => (account_name(account), git.account_email.clone()),
            None => (git.name.read(cx).text().to_string(), git.email.read(cx).text().trim().to_string()),
        }
    }

    /// Return: signs in on the first step, finishes on the second.
    pub(crate) fn confirm_welcome(&mut self, cx: &mut Context<Self>) {
        let Some(git) = self.welcome.as_ref().map(|w| &w.git) else { return };
        let Some(git) = git else { return self.sign_in_from_welcome(false, cx) };
        let (name, email) = self.welcome_author(git, cx);
        if name_problem(&name).is_some() || git.locked.is_some() {
            return;
        }
        let Some(runtime) = self.runtime.clone() else { return };
        for (key, value) in changes(&git.configured, &name, &email) {
            if let Err(error) = set_global_value(&runtime, &home(), key, &value, &ExecOptions::default()) {
                if let (Some(path), Some(git)) = (config_lock_file(&error), self.welcome.as_mut().and_then(|w| w.git.as_mut())) {
                    git.locked = Some(path);
                    return cx.notify();
                }
                // Settings ▸ Git can try again: this never traps anyone.
                self.notice = Some(Notice::error(espalier_git::describe_error(&error)));
                break;
            }
        }
        self.welcome = None;
        self.store.has_shown_welcome = true;
        self.store.save();
        self.focus_before_sheet = None;
        cx.notify();
    }

    fn delete_lock_and_finish(&mut self, cx: &mut Context<Self>) {
        let Some(git) = self.welcome.as_mut().and_then(|w| w.git.as_mut()) else { return };
        let Some(path) = git.locked.take() else { return };
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                git.locked = Some(path);
                self.notice = Some(Notice::error(format!("Couldn't delete the lock file: {error}")));
                cx.notify();
            }
            _ => self.confirm_welcome(cx),
        }
    }

    // MARK: Drawing

    pub(crate) fn welcome_view(&self, welcome: &Welcome, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let is_start = welcome.git.is_none();
        let content = match &welcome.git {
            Some(git) => self.configure_git_step(git, cx),
            None => self.welcome_start(cx),
        };
        let mut dots = div().flex().gap(px(6.));
        for is_current in [is_start, !is_start] {
            dots = dots.child(div().h(px(DOT)).w(px(if is_current { CURRENT_DOT } else { DOT })).rounded_full().bg(t.col(if is_current { d.palette.accent } else { d.line2 })));
        }
        let card = div()
            .w_full()
            .max_w(px(CARD_WIDTH))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .rounded(px(CARD_RADIUS))
            .overflow_hidden()
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .children(is_start.then(|| self.welcome_hero(welcome)))
            .child(
                div()
                    .w_full()
                    .px(px(48.))
                    .pt(px(if is_start { 18. } else { 32. }))
                    .pb(px(32.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(24.))
                    .child(content)
                    .child(dots),
            );
        let bar = div().absolute().top_0().left_0().w_full().h(px(metrics::toolbar::HEIGHT)).flex().child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag)).children(self.caption_buttons());
        let step = if is_start { "welcome-start" } else { "welcome-git" };
        div()
            .size_full()
            .key_context("Sheet")
            .track_focus(&self.sheet_focus)
            .on_action(cx.listener(|this, _: &crate::commands::ConfirmFront, _, cx| this.confirm_welcome(cx)))
            .bg(t.col(d.backdrop))
            .child(
                div().id("welcome").size_full().overflow_y_scroll().child(
                    div().w_full().min_h_full().p(px(MARGIN)).flex().flex_col().items_center().justify_center().child(card.with_animation(
                        step,
                        gpui::Animation::new(std::time::Duration::from_millis(220)).with_easing(gpui::ease_out_quint()),
                        |card, shown| card.opacity(shown),
                    )),
                ),
            )
            .child(bar)
            .into_any_element()
    }

    fn welcome_hero(&self, welcome: &Welcome) -> impl IntoElement + use<> {
        let is_dark = self.theme.appearance == Appearance::Dark;
        let mut hero = welcome.hero.borrow_mut();
        if hero.as_ref().is_none_or(|(dark, _)| *dark != is_dark) {
            let svg = crate::about::hero(&self.theme, CARD_WIDTH, BAND_HEIGHT, MARK_SIZE, CARD_RADIUS);
            *hero = Some((is_dark, Arc::new(Image::from_bytes(ImageFormat::Svg, svg))));
        }
        let image = hero.as_ref().map(|(_, image)| gpui::img(image.clone()).w(px(CARD_WIDTH)).h(px(BAND_HEIGHT + MARK_SIZE * crate::about::DROP)));
        div().w_full().flex_shrink_0().flex().justify_center().overflow_hidden().children(image)
    }

    fn welcome_heading(&self, title: &'static str, message: &'static str) -> Div {
        let t = self.theme;
        let d = &t.definition;
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .child(sans(div().text_center(), &t, TITLE_SIZE, 900).text_color(t.col(d.text)).child(title))
            .child(sans(div().max_w(px(TEXT_WIDTH)).text_center(), &t, text_style::TITLE3, 400).text_color(t.col(d.text2)).child(message))
    }

    fn welcome_start(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let wide = |button: gpui::Stateful<Div>| button.w_full().h(px(BUTTON_HEIGHT)).justify_center();
        let buttons = div()
            .w(px(BUTTON_WIDTH))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(wide(self.capsule_button("welcome-sign-in", "Sign In to GitHub.com".into(), CapsuleKind::Prominent, cx.listener(|this, _, _, cx| this.sign_in_from_welcome(false, cx)))))
            .child(wide(
                self.capsule_button("welcome-enterprise", "Sign In to GitHub Enterprise…".into(), CapsuleKind::Quiet, cx.listener(|this, _, _, cx| this.sign_in_from_welcome(true, cx))),
            ));
        let link = |id: &'static str, label: &'static str| sans(div(), &t, 12., 500).id(id).cursor_pointer().text_color(t.col(d.link)).child(label);
        let links = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(
                sans(div(), &t, 12., 400)
                    .flex()
                    .gap(px(4.))
                    .text_color(t.col(d.text2))
                    .child("New to GitHub?")
                    .child(link("create-account", "Create your free account.").on_click(|_, _, cx| cx.open_url("https://github.com/join"))),
            )
            .child(link("skip-step", "Skip This Step").on_click(cx.listener(|this, _, _, cx| this.configure_git(cx))));
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(SECTIONS))
            .child(self.welcome_heading(
                "Welcome to Espalier",
                "Sign in to GitHub.com or GitHub Enterprise to work with your remotes and pull requests, or skip this step to jump straight into your local repositories.",
            ))
            .child(buttons)
            .child(links)
    }

    fn configure_git_step(&self, git: &ConfigureGit, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let account = self.github.accounts.accounts().first().cloned();
        let (name, email) = self.welcome_author(git, cx);
        let problem = name_problem(&name);

        let locked = git.locked.as_ref().map(|path| {
            let message = format!(
                "Couldn't update your Git configuration because a lock file already exists at {}.\n\nAnother tool may be changing the configuration, or a Git process may have quit without removing the lock file. Delete the lock file and try again?",
                path.display()
            );
            div()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(d.radii.card))
                .bg(hsla(t.c(d.modified.at_alpha(0.14, 0.14))))
                .child(self.icon_line(Icon::StatusWarning, d.modified, d.text2, message))
                .child(div().flex().child(self.small_button("welcome-lock", "Delete Lock File and Try Again").on_click(cx.listener(|this, _, _, cx| this.delete_lock_and_finish(cx)))))
        });

        let uses_account = git.uses_account && account.is_some();
        let mut form = div().flex().flex_col().gap(px(8.));
        if let Some(account) = &account {
            let kind = if is_dot_com(&account.endpoint) { "GitHub" } else { "GitHub Enterprise" };
            let choose = |uses_account: bool| {
                cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                    if let Some(git) = this.welcome.as_mut().and_then(|w| w.git.as_mut()) {
                        git.uses_account = uses_account;
                    }
                    cx.notify();
                })
            };
            let choices = div()
                .flex()
                .flex_col()
                // The label sits beside the first choice.
                .mt(px(-10.))
                .child(self.radio_row("author-account", &format!("Use my {kind} account name and email address"), uses_account, choose(true)))
                .child(self.radio_row("author-manual", "Configure manually", !uses_account, choose(false)));
            form = form.child(self.form_row("Author", choices).items_start());
        }
        let plain = |text: &str| sans(div().min_w_0().truncate(), &t, text_style::BODY, 400).text_color(t.col(d.text)).child(text.to_string());
        form = form
            .child(self.form_row("Name", if uses_account { plain(&name) } else { self.capsule_field(&git.name) }))
            .children(problem.map(|p| self.message_under(Icon::Failed, d.delete, p)));
        let choices = account.as_ref().filter(|_| uses_account).map(|a| email_choices(std::slice::from_ref(a))).unwrap_or_default();
        let control = if !uses_account {
            self.capsule_field(&git.email)
        } else if choices.is_empty() {
            plain(&email)
        } else {
            let entries = choices
                .iter()
                .map(|(e, title)| MenuEntry::choice(title, "", *e == email, MenuAction::ChooseInRepositorySheet(RepositoryChoice::WelcomeEmail(e.clone()))))
                .collect();
            self.sheet_pop_up("welcome-email", email.clone(), entries, cx)
        };
        form = form.child(self.form_row("Email", control));
        if let Some(account) = account.as_ref().filter(|_| !uses_account && !email.is_empty()) {
            let whose = if is_dot_com(&account.endpoint) { "your GitHub account" } else { "your GitHub Enterprise account" };
            form = form.child(if is_email_of(account, &email) {
                self.message_under(Icon::StatusClean, d.add, &format!("This email address matches {whose}."))
            } else {
                self.message_under(Icon::StatusWarning, d.modified, &format!("This email address doesn't match {whose}. Your commits won't be attributed to you."))
            });
        }

        let shown_name = if name.is_empty() { "Your Name" } else { &name };
        let half_an_hour_ago = crate::formatting::relative_time(jiff::Timestamp::now().as_second() - 30 * 60);
        let person = AvatarUser { name: name.clone(), email: email.clone(), url: None, endpoint: account.as_ref().map(|a| a.endpoint.clone()) };
        let commit = div()
            .p(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .child(self.avatar_of(person, AVATAR))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(sans(div().truncate(), &t, text_style::BODY, 500).text_color(t.col(d.text)).child("Fix all the things"))
                    .child(sans(div().truncate(), &t, 11., 400).text_color(t.col(d.text3)).child(format!("{shown_name} committed {half_an_hour_ago}"))),
            );
        let example = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(sans(div().pl(px(4.)), &t, d.section_label_size, d.section_label_weight).text_color(t.col(d.text2)).child("Example Commit"))
            .child(commit);

        let can_finish = problem.is_none() && git.locked.is_none();
        let finish = self.capsule_button("welcome-finish", "Finish".into(), CapsuleKind::Prominent, cx.listener(|this, _, _, cx| this.confirm_welcome(cx)));
        let back = self.capsule_button("welcome-back", "Back".into(), CapsuleKind::Secondary, cx.listener(|this, _, _, cx| _ = this.leave_welcome_step(cx)));
        div()
            .w(px(FORM_WIDTH))
            .max_w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(SECTIONS))
            .child(self.welcome_heading("Configure Git", "This is used to identify the commits you create. Anyone will be able to see this information if you publish commits."))
            .child(div().w_full().flex().flex_col().gap(px(20.)).children(locked).child(form).child(example))
            .child(div().w_full().flex().justify_end().gap(px(8.)).child(back).child(finish.when(!can_finish, |b| b.opacity(0.45))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finish_writes_only_what_changed() {
        let configured = GlobalSettings { name: Some("Amal".into()), email: None, default_branch: "main".into() };
        let cases = [
            ("the same name, a new email", "Amal", "a@b.c", vec![("user.email", "a@b.c")]),
            ("another name, no email", "Dana", "", vec![("user.name", "Dana")]),
            ("nothing", "Amal", "", vec![]),
            ("an emptied name keeps the configured one", "", "a@b.c", vec![("user.email", "a@b.c")]),
        ];
        for (case, name, email, expected) in cases {
            let expected: Vec<(&str, String)> = expected.into_iter().map(|(k, v)| (k, v.to_string())).collect();
            assert_eq!(changes(&configured, name, email), expected, "{case}");
        }
    }
}
