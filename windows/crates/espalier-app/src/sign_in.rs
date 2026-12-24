// Signing in to GitHub: a code to enter on GitHub's page, which Espalier
// waits for (SignInSheet, EnterpriseAddressStep). The password is only ever
// typed in the browser.

use crate::motion::Washed;
use std::time::{Duration, SystemTime};

use espalier_github::{is_dot_com, is_dot_com_address, Account, DeviceAuthorization, DeviceFlow, Endpoint, Poll, Poller};
use espalier_theme::text_style;
use gpui::{div, prelude::*, px, AnyElement, Context, Div, Entity};

use crate::branches::{Sheet, SHEET_COMPACT_WIDTH};
use crate::icons::{icon, Icon};
use crate::style::{mono, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::MainWindow;

/// How long "Signed in as" shows.
const DONE_SHOWS: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct SignInSheet {
    /// Tells this attempt from one that was cancelled.
    id: u64,
    /// The server; None while its address is being typed.
    endpoint: Option<Endpoint>,
    address: Entity<TextField>,
    client_id: Entity<TextField>,
    is_enterprise: bool,
    /// Asks a new account's repositories after: signing in from Settings.
    offers_repositories: bool,
    step: Step,
}

#[derive(Clone)]
enum Step {
    Address { error: Option<String>, is_checking: bool },
    GettingCode,
    Code(DeviceAuthorization),
    Expired,
    Failed(String),
    /// The login and its avatar.
    Done(String, String),
}

impl MainWindow {
    /// Opens the sheet: for GitHub.com, or an Enterprise server, whose
    /// address and client ID are filled in when signing in again.
    pub(crate) fn open_sign_in(&mut self, enterprise: bool, again: Option<&Account>, cx: &mut Context<Self>) {
        self.repo.retry_after_sign_in = None;
        let look = FieldLook::body(&self.theme);
        let field = |placeholder: &'static str, text: String, cx: &mut Context<Self>| {
            let field = cx.new(|cx| TextField::new(cx, placeholder, false, look.clone()));
            field.update(cx, |f, cx| f.set_text(&text, cx));
            cx.subscribe(&field, |this, _, event, cx| match event {
                FieldEvent::DeleteBeforeStart | FieldEvent::Key(_) => {}
                FieldEvent::Submit | FieldEvent::Next => this.confirm_sheet(cx),
                FieldEvent::Changed => cx.notify(),
            })
            .detach();
            field
        };
        let known = again.filter(|_| enterprise);
        let address = field("https://example.ghe.com", known.map(|a| espalier_github::html_url(&a.endpoint)).unwrap_or_default(), cx);
        let client_id = field("", known.and_then(|a| a.client_id.clone()).unwrap_or_default(), cx);
        if enterprise {
            let first = if known.is_some() { &client_id } else { &address };
            self.pending_focus = Some(gpui::Focusable::focus_handle(first.read(cx), cx));
        }
        self.sign_ins += 1;
        self.repo.sheet = Some(Sheet::SignIn(SignInSheet {
            id: self.sign_ins,
            endpoint: (!enterprise).then(Endpoint::dot_com),
            address,
            client_id,
            is_enterprise: enterprise,
            offers_repositories: false,
            step: if enterprise { Step::Address { error: None, is_checking: false } } else { Step::GettingCode },
        }));
        if !enterprise {
            self.request_sign_in_code(cx);
        }
        cx.notify();
    }

    fn sign_in_sheet(&mut self, id: u64) -> Option<&mut SignInSheet> {
        match &mut self.repo.sheet {
            Some(Sheet::SignIn(sheet)) if sheet.id == id => Some(sheet),
            _ => None,
        }
    }

    /// The sheet's button: checks the address, or gets another code.
    pub(crate) fn confirm_sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(Sheet::SignIn(sheet)) = &mut self.repo.sheet else { return };
        match &mut sheet.step {
            Step::Address { is_checking: true, .. } | Step::GettingCode | Step::Code(_) | Step::Done(..) => return,
            Step::Address { error, is_checking } => {
                let typed = sheet.address.read(cx).text().trim().to_string();
                if typed.is_empty() {
                    return;
                }
                if is_dot_com_address(&typed) {
                    sheet.endpoint = Some(Endpoint::dot_com());
                    sheet.is_enterprise = false;
                    sheet.step = Step::GettingCode;
                } else {
                    match Endpoint::enterprise(&typed, sheet.client_id.read(cx).text().trim()) {
                        Ok(endpoint) => {
                            sheet.endpoint = Some(endpoint);
                            *error = None;
                            *is_checking = true;
                        }
                        Err(problem) => {
                            *error = Some(problem.to_string());
                            cx.notify();
                            return;
                        }
                    }
                }
            }
            Step::Expired | Step::Failed(_) => sheet.step = Step::GettingCode,
        }
        self.request_sign_in_code(cx);
        cx.notify();
    }

    /// Gets a code, then asks the server every few seconds whether it was
    /// entered, until it was, it expired, or the sheet closed.
    fn request_sign_in_code(&mut self, cx: &mut Context<Self>) {
        let Some(Sheet::SignIn(sheet)) = &self.repo.sheet else { return };
        let (id, Some(endpoint)) = (sheet.id, sheet.endpoint.clone()) else { return };
        let transport = self.github.transport.clone();
        cx.spawn(async move |this, cx| {
            let asked = {
                let (endpoint, transport) = (endpoint.clone(), transport.clone());
                cx.background_executor().spawn(async move { DeviceFlow { endpoint, transport: &*transport }.request_code(SystemTime::now()) }).await
            };
            // Moves the sheet on; false once it's closed.
            let fail = |cx: &mut gpui::AsyncApp, message: String| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(sheet) = this.sign_in_sheet(id) {
                        sheet.step = match sheet.step {
                            Step::Address { .. } => Step::Address { error: Some(message), is_checking: false },
                            _ => Step::Failed(message),
                        };
                        cx.notify();
                    }
                });
            };
            let authorization = match asked {
                Ok(authorization) => authorization,
                Err(error) => return fail(cx, error.to_string()),
            };
            let mut poller = Poller::new(&authorization);
            let shown = this.update(cx, |this, cx| {
                cx.notify();
                this.sign_in_sheet(id).map(|sheet| sheet.step = Step::Code(authorization.clone())).is_some()
            });
            if !shown.unwrap_or(false) {
                return;
            }
            let token = loop {
                // A second at a time, for the countdown.
                let until = std::time::Instant::now() + poller.wait();
                while std::time::Instant::now() < until {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let expired = poller.is_expired(SystemTime::now());
                    let goes_on = this.update(cx, |this, cx| {
                        let Some(sheet) = this.sign_in_sheet(id) else { return false };
                        if expired {
                            sheet.step = Step::Expired;
                        }
                        cx.notify();
                        !expired
                    });
                    if !goes_on.unwrap_or(false) {
                        return;
                    }
                }
                let polled = {
                    let (endpoint, transport, authorization) = (endpoint.clone(), transport.clone(), authorization.clone());
                    cx.background_executor()
                        .spawn(async move { DeviceFlow { endpoint, transport: &*transport }.poll(&authorization, SystemTime::now()) })
                        .await
                };
                match polled {
                    Ok(Poll::Token(token)) => break token,
                    Ok(Poll::Pending) => {}
                    Ok(Poll::SlowDown(server)) => poller.slow_down(server),
                    Err(espalier_github::SignInError::ExpiredToken) => {
                        let _ = this.update(cx, |this, cx| {
                            if let Some(sheet) = this.sign_in_sheet(id) {
                                sheet.step = Step::Expired;
                                cx.notify();
                            }
                        });
                        return;
                    }
                    Err(error) => return fail(cx, error.to_string()),
                }
            };
            let account = cx.background_executor().spawn(async move { DeviceFlow { endpoint, transport: &*transport }.account(token) }).await;
            let account = match account {
                Ok(account) => account,
                Err(error) => return fail(cx, format!("Couldn't load your account. {error}")),
            };
            let (login, avatar) = (account.login.clone(), account.avatar_url.clone());
            let added = this.update(cx, |this, cx| {
                // A sheet closed meanwhile was a sign-in cancelled.
                let offers = this.sign_in_sheet(id)?.offers_repositories;
                let key = account.key();
                let is_new = !this.github.accounts.accounts().iter().any(|a| a.key() == key);
                let result = this.add_account(account, cx);
                if result.is_ok() && offers && is_new {
                    this.offer_repositories(&key);
                }
                if let (Ok(()), Some(sheet)) = (&result, this.sign_in_sheet(id)) {
                    sheet.step = Step::Done(login, avatar);
                }
                Some(result)
            });
            match added {
                Ok(Some(Ok(()))) => {
                    cx.background_executor().timer(DONE_SHOWS).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.sign_in_sheet(id).is_some() {
                            this.cancel_sheet(cx);
                            if let Some(retry) = this.repo.retry_after_sign_in.take() {
                                retry(this, cx);
                            }
                        }
                    });
                }
                Ok(Some(Err(message))) => fail(cx, message),
                _ => {}
            }
        })
        .detach();
    }

    /// Asks which repositories use the account, once it's signed in.
    pub(crate) fn offer_repositories_after_sign_in(&mut self) {
        if let Some(Sheet::SignIn(sheet)) = &mut self.repo.sheet {
            sheet.offers_repositories = true;
        }
    }

    // MARK: Drawing

    pub(crate) fn sign_in_layer(&self, sheet: &SignInSheet, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let title = if sheet.is_enterprise { "Sign In to GitHub Enterprise" } else { "Sign In to GitHub.com" };
        let quiet = |text: String| sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(text);
        let waiting = |text: &str| div().flex().items_center().gap(px(8.)).child(self.spinner(14.)).child(quiet(text.into()));
        let error = |text: &str| self.icon_line(Icon::StatusInvalid, d.delete, d.text2, text.into());
        let (content, confirm, can_confirm): (Div, Option<&str>, bool) = match &sheet.step {
            Step::Address { error: problem, is_checking } => {
                let typed = sheet.address.read(cx).text().trim().to_string();
                let host = typed.split_once("://").map(|(_, r)| r.split(['/', ':']).next().unwrap_or_default().to_string()).filter(|h| !h.is_empty());
                let help = format!("Your administrator can register an OAuth app with device flow enabled on {}.", host.as_deref().unwrap_or("your server"));
                let field = |label: &str, field: &Entity<TextField>| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(sans(div().w(px(140.)).flex_shrink_0().text_right(), &t, text_style::BODY, 400).child(format!("{label}:")))
                        .child(div().flex_1().min_w_0().h(px(28.)).px(px(12.)).flex().items_center().rounded_full().bg(t.col(d.field)).child(div().flex_1().min_w_0().child(field.clone())))
                };
                let content = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .when(*is_checking, |c| c.opacity(0.6))
                    .child(field("Enterprise address", &sheet.address))
                    .child(field("OAuth App Client ID", &sheet.client_id))
                    .child(sans(div(), &t, 11., 400).text_color(t.col(d.text3)).child(help))
                    .children(problem.as_deref().map(error))
                    .children(is_checking.then(|| waiting("Checking the server…")));
                (content, Some("Continue"), !*is_checking && !typed.is_empty())
            }
            Step::GettingCode => (waiting("Getting a code…"), None, false),
            Step::Code(authorization) => (self.code_step(authorization, cx), None, false),
            Step::Expired => (error("This code has expired."), Some("Get a New Code"), true),
            Step::Failed(message) => (error(message), Some("Try Again"), true),
            Step::Done(login, avatar) => (
                div().py(px(12.)).flex().items_center().justify_center().gap(px(12.)).child(self.github_avatar(login, avatar, 32.)).child(sans(div(), &t, text_style::HEADLINE, 600).child(format!("Signed in as @{login}"))),
                None,
                false,
            ),
        };
        let content = div().child(crate::motion::swapped("step", format!("{:?}", std::mem::discriminant(&sheet.step)), crate::motion::ARRIVE, content));
        let cancel = (!matches!(sheet.step, Step::Done(..))).then(|| "Cancel".to_string());
        self.modal_card(title.into(), None, SHEET_COMPACT_WIDTH, Some(content), cancel, confirm.map(Into::into), can_confirm, cx.listener(|this, _, _, cx| this.confirm_sign_in(cx)), cx)
    }

    /// The code to enter, and the button that copies it and opens the page.
    fn code_step(&self, authorization: &DeviceAuthorization, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let address = authorization.verification_url.trim_start_matches("https://").to_string();
        let left = authorization.expires_at.duration_since(SystemTime::now()).map_or(0, |l| l.as_secs());
        let copied = authorization.user_code.clone();
        let (code, url) = (authorization.user_code.clone(), authorization.verification_url.clone());
        let lip = crate::style::lip(&t, t.c(d.palette.prominent));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(format!("Enter this code at {address}:")))
            .child(
                div()
                    .p(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .rounded(px(d.radii.card))
                    .bg(t.col(d.field))
                    .child(mono(div(), &t, 26., 600).child(crate::selectable::selectable(&t, "sign-in-code", code.clone())))
                    .child(
                        self.small_button("copy-code", "Copy Code")
                            // The symbol leads.
                            .flex_row_reverse()
                            .bg(t.col(d.background))
                            .on_click(cx.listener(move |this, _, _, cx| this.copy_and_check("copy-code", &copied, cx)))
                            .child(icon(self.copy_glyph("copy-code"), 11., t.col(d.text))),
                    ),
            )
            .child(
                sans(div(), &t, text_style::BODY, d.prominent_button_weight)
                    .id("open-verification")
                    .h(px(32.))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer().dims()
                    .bg(t.col(d.palette.prominent))
                    .border_b(px(d.control_lip))
                    .border_color(lip)
                    .text_color(t.col(d.palette.prominent_text))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(code.clone()));
                        cx.open_url(&url);
                    }))
                    .child(format!("Open {address}")),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(self.spinner(14.))
                            .child(sans(div().flex_1().min_w_0(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child("Waiting for you to authorize Espalier…")),
                    )
                    .child(sans(div(), &t, 12., 400).text_color(t.col(d.text3)).child(format!("The code expires in {}:{:02}.", left / 60, left % 60))),
            )
    }
}

/// Where an account is, as sign-in names it.
pub(crate) fn is_enterprise(account: &Account) -> bool {
    !is_dot_com(&account.endpoint)
}
