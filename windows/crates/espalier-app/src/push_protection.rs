// The sheet for a push GitHub refused over secrets in its commits: what
// exposing one allows, each secret and where it is, and Bypass…, which asks
// why and tells GitHub (PushProtectionSheet.swift, BypassReasonSheet.swift).

use crate::motion::Washed;
use std::collections::HashSet;

use espalier_git::{blocked_secrets, DetectedSecret, GitError, SecretLocation};
use espalier_github::{html_url, Api, BypassReason};
use espalier_theme::{metrics, text_style};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, SharedString};

use crate::branches::{Notice, Sheet, SHEET_STANDARD_WIDTH, SHEET_TERMINAL_WIDTH};
use crate::icons::{icon, Icon};
use crate::style::{mono, sans, ThemeExt};
use crate::views::MainWindow;

const TITLE: &str = "Push Blocked: Secret Detected";
const LIST_HEIGHT: f32 = 280.;
const RISKS: [&str; 4] = [
    "Verify the identity of the secrets",
    "Know which resources the secrets can access",
    "Act on behalf of the secret's owner",
    "Push the secrets to this repository without being blocked",
];

/// The reasons, with their titles and descriptions.
const REASONS: [(BypassReason, &str, &str); 3] = [
    (
        BypassReason::UsedInTests,
        "It's used in tests",
        "The secret poses no risk. If anyone finds it, they cannot do any damage or gain access to sensitive information.",
    ),
    (BypassReason::FalsePositive, "It's a false positive", "The detected string is not a secret."),
    (
        BypassReason::WillFixLater,
        "I'll fix it later",
        "The secret is real, I understand the risk, and I will need to revoke it. This will open a security alert and notify admins of this repository.",
    ),
];

#[derive(Clone)]
pub struct PushProtection {
    secrets: Vec<DetectedSecret>,
    /// The IDs GitHub lets through now.
    bypassed: HashSet<String>,
    /// The secrets showing all their locations.
    expanded: HashSet<usize>,
    /// The secret being bypassed, and why.
    asking: Option<(usize, BypassReason)>,
    is_bypassing: bool,
}

impl PushProtection {
    /// Whether it asks why a secret is bypassed.
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }
}

impl MainWindow {
    /// Shows the secrets a push was refused for; false when it was refused
    /// for something else.
    pub(crate) fn offer_bypass(&mut self, error: &GitError) -> bool {
        let Some(secrets) = blocked_secrets(error) else { return false };
        self.repo.sheet = Some(Sheet::PushProtection(Box::new(PushProtection {
            secrets,
            bypassed: HashSet::new(),
            expanded: HashSet::new(),
            asking: None,
            is_bypassing: false,
        })));
        true
    }

    fn push_protection(&mut self) -> Option<&mut PushProtection> {
        match &mut self.repo.sheet {
            Some(Sheet::PushProtection(sheet)) => Some(sheet),
            _ => None,
        }
    }

    /// Return and Escape: leaves the question for the secrets, and the
    /// secrets for the window.
    pub(crate) fn dismiss_push_protection(&mut self, mut sheet: Box<PushProtection>) {
        if sheet.asking.is_some() {
            if !sheet.is_bypassing {
                sheet.asking = None;
            }
            self.repo.sheet = Some(Sheet::PushProtection(sheet));
        }
    }

    fn bypass_now(&mut self, cx: &mut Context<Self>) {
        let link = self.github.link.clone();
        let Some(sheet) = self.push_protection().filter(|s| !s.is_bypassing) else { return };
        let Some((ix, reason)) = sheet.asking else { return };
        let secret = sheet.secrets[ix].clone();
        let Some(link) = link else {
            return self.bypass_failed("Only repositories on GitHub can bypass push protection.".into(), cx);
        };
        let Some(account) = link.account else {
            return self.bypass_failed(format!("Sign in to {} to bypass push protection.", link.web.split('/').take(3).collect::<Vec<_>>().join("/")), cx);
        };
        sheet.is_bypassing = true;
        cx.notify();
        let (transport, path, id) = (self.github.transport.clone(), self.repo.path.clone(), secret.id.clone());
        let task = cx.background_executor().spawn(async move {
            let api = Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport };
            api.bypass_push_protection(&link.own.0, &link.own.1, reason, &secret.id, &secret.bypass_url)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.repo.path != path {
                    return;
                }
                if let Some(sheet) = this.push_protection() {
                    sheet.is_bypassing = false;
                    if result.is_ok() {
                        sheet.bypassed.insert(id);
                        sheet.asking = None;
                    }
                }
                if let Err(message) = result {
                    this.bypass_failed(message, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Says why, over the sheet, which comes back once that's closed.
    fn bypass_failed(&mut self, message: String, cx: &mut Context<Self>) {
        if matches!(self.repo.sheet, Some(Sheet::PushProtection(_))) {
            self.repo.sheet_behind = self.repo.sheet.take();
            self.repo.sheet = Some(Sheet::Report { title: "Error".into(), message });
        } else {
            self.repo.notice = Some(Notice::error(message));
        }
        cx.notify();
    }

    pub(crate) fn push_protection_layer(&self, sheet: &PushProtection, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some((ix, reason)) = sheet.asking {
            return self.bypass_reason_layer(sheet, ix, reason, cx);
        }
        let t = self.theme;
        let d = &t.definition;
        let body = || sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text2));
        let bullet = |text: &'static str| {
            div().flex().gap(px(6.)).child(body().text_color(t.col(d.text3)).child("•")).child(body().flex_1().min_w_0().child(text))
        };
        let risks = div()
            .flex()
            .flex_col()
            .gap(px(metrics::INSET_SMALL))
            .child(body().child("Secret scanning found one or more secrets in the commits you tried to push."))
            .child(body().child("Allowing a secret risks exposing it. Consider removing it from your commits and their history."))
            .child(body().child("Exposing this secret can allow someone to:"))
            .child(div().pl(px(4.)).flex().flex_col().gap(px(2.)).children(RISKS.map(bullet)));
        let server = self.github.link.as_ref().and_then(|l| Some(html_url(&l.account.as_ref()?.endpoint)).or_else(|| Some(l.web.clone())));
        let mut list = div().id("secrets").max_h(px(LIST_HEIGHT)).overflow_y_scroll().rounded(px(d.radii.card)).bg(t.col(d.quiet)).shadow(crate::style::card_shadow(&t)).border_1().border_color(t.col(d.line)).flex().flex_col();
        for (ix, secret) in sheet.secrets.iter().enumerate() {
            list = list.child(self.secret_row(sheet, ix, secret, server.as_deref(), cx).when(ix > 0, |r| r.border_t_1().border_color(t.col(d.line))));
        }
        let content = div().flex().flex_col().gap(px(metrics::INSET_MEDIUM)).child(risks).when(!sheet.secrets.is_empty(), |c| c.child(list));
        let close = cx.listener(|this, _: &ClickEvent, _, cx| this.confirm_sheet(cx));
        self.modal_card(TITLE.into(), None, SHEET_TERMINAL_WIDTH, Some(content), None, Some("Close".into()), true, close, cx)
    }

    /// A secret: what it is, its first location, and Bypass….
    fn secret_row(&self, sheet: &PushProtection, ix: usize, secret: &DetectedSecret, server: Option<&str>, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let d = &t.definition;
        // Its ID tells it from another of the same kind.
        let is_shared = sheet.secrets.iter().filter(|s| s.description == secret.description).count() > 1;
        let title = if is_shared { format!("{} ({})", secret.description, secret.id) } else { secret.description.clone() };
        let page = secret.bypass_page(server).filter(|_| secret.requires_approval);
        let bypass = if sheet.bypassed.contains(&secret.id) {
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(5.))
                .child(icon(Icon::StatusClean, 13., t.col(d.add)))
                .child(sans(div(), &t, 12., 400).text_color(t.col(d.add)).child("Bypassed"))
                .into_any_element()
        } else {
            let asks_github = page.is_some();
            let click = cx.listener(move |this, _: &ClickEvent, _, cx| match &page {
                Some(url) => cx.open_url(url),
                None => {
                    if let Some(sheet) = this.push_protection() {
                        sheet.asking = Some((ix, BypassReason::FalsePositive));
                    }
                    cx.notify();
                }
            });
            let button = self.small_button("bypass", "Bypass…").on_click(click);
            let button = if asks_github { button.tooltip(crate::tooltip::tooltip(&t, "Ask for a bypass on GitHub")) } else { button };
            // Each row's button is its own.
            div().id(("bypass-row", ix)).flex_shrink_0().child(button).into_any_element()
        };
        let mut row = div().p(px(metrics::INSET_MEDIUM)).flex().flex_col().gap(px(6.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(metrics::INSET_SMALL))
                .child(icon(Icon::Key, 14., t.col(d.text2)))
                .child(sans(div().flex_1().min_w_0(), &t, text_style::BODY, 600).text_color(t.col(d.text)).child(title))
                .child(bypass),
        );
        let is_expanded = sheet.expanded.contains(&ix);
        for (n, location) in secret.locations.iter().enumerate().take(if is_expanded { usize::MAX } else { 1 }) {
            let more = (n == 0 && secret.locations.len() > 1).then(|| {
                div()
                    .id(("more-locations", ix))
                    .flex_shrink_0()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .button_wash(t.col(d.hover))
                    .tooltip(crate::tooltip::tooltip(&t, "Show More Locations"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(sheet) = this.push_protection() {
                            if !sheet.expanded.remove(&ix) {
                                sheet.expanded.insert(ix);
                            }
                        }
                        cx.notify();
                    }))
                    .child(icon(Icon::More, 13., t.col(d.text2)))
            });
            row = row.child(div().flex().items_center().gap(px(metrics::INSET_SMALL)).child(self.secret_location(ix, n, location, cx)).children(more));
        }
        row
    }

    fn secret_location(&self, ix: usize, n: usize, location: &SecretLocation, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let d = &t.definition;
        let sha = location.sha.clone();
        let button = SharedString::from(format!("copy-secret-sha-{ix}-{n}"));
        let glyph = self.copy_glyph(&button);
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(icon(Icon::DetachedHead, 12., t.col(d.text3)))
            .child(mono(div().flex_shrink_0(), &t, 11.5, 400).text_color(t.col(d.text2)).child(crate::selectable::selectable(&t, SharedString::from(format!("secret-sha-{ix}-{n}")), sha.chars().take(7).collect::<String>())))
            .child(
                div()
                    .id(button.clone())
                    .flex_shrink_0()
                    .p(px(2.))
                    .cursor_pointer().dims()
                    .tooltip(crate::tooltip::tooltip(&t, "Copy the full SHA"))
                    .on_click(cx.listener(move |this, _, _, cx| this.copy_and_check(button.clone(), &sha, cx)))
                    .child(icon(glyph, 11., t.col(d.text3))),
            )
            .child(
                sans(div().id(SharedString::from(format!("secret-at-{ix}-{n}"))).min_w_0().truncate(), &t, 12., 400)
                    .text_color(t.col(d.text3))
                    .tooltip(crate::tooltip::tooltip(&t, location.path.clone()))
                    .child(crate::selectable::selectable(&t, "place", format!("{} at line {}", location.path, location.line))),
            )
    }

    fn bypass_reason_layer(&self, sheet: &PushProtection, ix: usize, reason: BypassReason, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut choices = div().flex().flex_col().gap(px(6.)).when(sheet.is_bypassing, |c| c.opacity(0.45));
        for (n, (value, title, description)) in REASONS.into_iter().enumerate() {
            let choose = cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(sheet) = this.push_protection().filter(|s| !s.is_bypassing) {
                    sheet.asking = Some((ix, value));
                }
                cx.notify();
            });
            choices = choices.child(self.choice_row(["bypass-tests", "bypass-false", "bypass-later"][n], title.into(), description, value == reason, choose));
        }
        let message = format!("Why are you bypassing this {}?", sheet.secrets[ix].description);
        let cancel = cx.listener(|this, _: &ClickEvent, _, cx| this.confirm_sheet(cx));
        self.modal_card("Bypass Push Protection".into(), Some(message), SHEET_STANDARD_WIDTH, Some(choices), None, Some("Cancel".into()), true, cancel, cx)
    }

    /// Exposing a secret is never the default: it's the quiet button beside
    /// Cancel.
    pub(crate) fn expose_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Sheet::PushProtection(sheet)) = &self.repo.sheet else { return None };
        sheet.asking?;
        let expose = cx.listener(|this, _: &ClickEvent, _, cx| this.bypass_now(cx));
        let button = self.sheet_button("alternative-sheet", "Allow Me to Expose This Secret".into(), false, expose);
        Some(div().when(sheet.is_bypassing, |b| b.opacity(0.45)).child(button).into_any_element())
    }

    pub(crate) fn is_bypassing_secret(&self) -> bool {
        matches!(&self.repo.sheet, Some(Sheet::PushProtection(sheet)) if sheet.is_bypassing)
    }
}
