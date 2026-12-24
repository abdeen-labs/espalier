// Notifications about the open repository's pull requests: the loop that
// looks for what's new (NotificationsPoller.swift), Windows' toasts, what a
// click on one does (NotificationRouter.swift), and the sheet that shows a
// review or a comment (ReviewNotificationSheet.swift).

use std::path::PathBuf;
use std::time::Duration;

use espalier_git::ExecOptions;
use espalier_github::{Api, Notification, PullRequestEvent, Verdict, Watcher};
use espalier_theme::text_style;
use gpui::{div, prelude::*, px, AnyElement, Context, Task, Window};
use windows::core::{IInspectable, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{NotificationSetting, ToastNotification, ToastNotificationManager, ToastTemplateType};

use crate::branches::{Sheet, SHEET_STANDARD_WIDTH};
use crate::icons::{icon, Icon};
use crate::store::same_path;
use crate::style::{card_shadow, sans, ThemeExt};
use crate::views::{MainWindow, Place};

const INTERVAL: Duration = Duration::from_secs(2 * 60);
/// The toasts a click still opens.
const MAXIMUM_KEPT: usize = 200;
/// How Windows knows the app that shows a toast.
const APP_ID: &str = "abdeen-labs.Espalier";

type Watched = (PathBuf, String, (String, String));

pub struct Notifying {
    /// The repository, account and target the loop is for.
    watched: Option<Watched>,
    upkeep: Option<Task<()>>,
    shown: Vec<(u64, PathBuf, Notification, Option<ToastNotification>)>,
    next: u64,
    clicked: async_channel::Sender<u64>,
}

/// A review or comment, as its sheet shows it.
pub struct EventSheet {
    number: u64,
    title: String,
    event: PullRequestEvent,
}

/// Tells Windows the app's name and icon, which a program without a
/// package keeps in the registry.
fn register() -> windows::core::Result<()> {
    let key = windows_registry::CURRENT_USER.create(format!("Software\\Classes\\AppUserModelId\\{APP_ID}"))?;
    key.set_string("DisplayName", "Espalier")?;
    if let Some(folder) = crate::store::data_dir() {
        let file = folder.join("espalier.ico");
        let bytes = include_bytes!("../assets/app/espalier.ico");
        let is_there = std::fs::metadata(&file).is_ok_and(|m| m.len() == bytes.len() as u64);
        if is_there || std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, bytes)).is_ok() {
            key.set_string("IconUri", file.to_string_lossy())?;
        }
    }
    Ok(())
}

/// A test run writes its notifications to a file and opens each at once: a
/// toast shows on the main screen.
fn is_test() -> bool {
    cfg!(test) || crate::is_test_run()
}

/// Whether Windows shows the app's notifications; None when it can't say.
pub fn is_allowed() -> Option<bool> {
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID)).ok()?;
    Some(notifier.Setting().ok()? == NotificationSetting::Enabled)
}

fn toast(notification: &Notification) -> windows::core::Result<ToastNotification> {
    // Text nodes, so what GitHub sends is never read as markup.
    let xml: XmlDocument = ToastNotificationManager::GetTemplateContent(ToastTemplateType::ToastText02)?;
    let lines = xml.GetElementsByTagName(&HSTRING::from("text"))?;
    for (ix, text) in [&notification.title, &notification.body].into_iter().enumerate() {
        // XML has no way to write other control characters.
        let text: String = text.chars().filter(|c| !c.is_control() || *c == '\n').collect();
        lines.Item(ix as u32)?.AppendChild(&xml.CreateTextNode(&HSTRING::from(text))?)?;
    }
    ToastNotification::CreateToastNotification(&xml)
}

impl Notifying {
    /// Clicks on toasts come to the window as long as it's open.
    pub fn new(window: &mut Window, cx: &mut Context<MainWindow>) -> Self {
        let (clicked, clicks) = async_channel::unbounded();
        if !is_test() {
            // Toasts from an earlier run open nothing any more.
            let cleared = register().and_then(|()| ToastNotificationManager::History()?.ClearWithId(&HSTRING::from(APP_ID)));
            if let Err(error) = cleared {
                eprintln!("Couldn't set up notifications: {error}");
            }
        }
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(id) = clicks.recv().await {
                let shown = this.update_in(cx, |this, window, cx| {
                    if !is_test() {
                        window.activate_window();
                    }
                    this.open_notification(id, cx);
                });
                if shown.is_err() {
                    return;
                }
            }
        })
        .detach();
        Self { watched: None, upkeep: None, shown: Vec::new(), next: 0, clicked }
    }
}

impl MainWindow {
    /// Starts, stops or restarts the loop when what it's for changed.
    pub(crate) fn follow_notifications(&mut self, cx: &mut Context<Self>) {
        let link = self.github.link.as_ref().filter(|_| self.store.preferences.notifies && self.github.pulls.is_some());
        let watched = link.and_then(|l| Some((self.repo.path.clone(), l.account.as_ref()?.key(), l.target.clone())));
        if watched == self.notifying.watched {
            return;
        }
        self.notifying.watched = watched.clone();
        self.notifying.upkeep = watched.map(|(path, _, target)| {
            cx.spawn(async move |this, cx| {
                let mut watcher = Watcher::default();
                loop {
                    let asked = this.update(cx, |this, _| {
                        let account = this.github.link.as_ref()?.account.clone()?;
                        // The pull requests the user opened, and the current
                        // branch's.
                        let current = this.current_pull_request().map(|p| p.number);
                        let mut pulls = this.github.pulls.clone().unwrap_or_default();
                        pulls.retain(|p| p.user.login.eq_ignore_ascii_case(&account.login) || Some(p.number) == current);
                        Some((this.runtime.clone()?, this.github.transport.clone(), account, pulls))
                    });
                    let Ok(asked) = asked else { return };
                    if let Some((runtime, transport, account, pulls)) = asked {
                        let (path, target) = (path.clone(), target.clone());
                        let look = cx.background_executor().spawn(async move {
                            let api = Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport };
                            let author = |sha: &str| {
                                let args = ["log", "-1", "--no-show-signature", "--format=%ae", "--end-of-options", sha, "--"];
                                let output = runtime.git(&args, &path, "getCommitAuthor", &ExecOptions::default()).ok()?;
                                Some(output.stdout_text().trim().to_string())
                            };
                            let found = watcher.look(&api, (&target.0, &target.1), &account, &pulls, &author);
                            (watcher, found)
                        });
                        let found;
                        (watcher, found) = look.await;
                        let told = this.update(cx, |this, _| found.into_iter().for_each(|n| this.notify_of(n)));
                        if told.is_err() {
                            return;
                        }
                    }
                    cx.background_executor().timer(if is_test() { INTERVAL / 20 } else { INTERVAL }).await;
                }
            })
        });
    }

    fn notify_of(&mut self, notification: Notification) {
        let id = self.notifying.next;
        self.notifying.next += 1;
        let toast = if is_test() {
            if let Some(folder) = crate::store::data_dir() {
                use std::io::Write;
                let file = std::fs::OpenOptions::new().create(true).append(true).open(folder.join("notifications.txt"));
                let _ = file.and_then(|mut f| writeln!(f, "{}\n{}\n", notification.title, notification.body));
            }
            let _ = self.notifying.clicked.try_send(id);
            None
        } else {
            let clicked = self.notifying.clicked.clone();
            let shown = toast(&notification).and_then(|toast| {
                toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
                    let _ = clicked.try_send(id);
                    Ok(())
                }))?;
                ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)?;
                Ok(toast)
            });
            if let Err(error) = &shown {
                eprintln!("Couldn't show a notification: {error}");
            }
            shown.ok()
        };
        self.notifying.shown.push((id, self.repo.path.clone(), notification, toast));
        if self.notifying.shown.len() > MAXIMUM_KEPT {
            self.notifying.shown.remove(0);
        }
    }

    /// Shows a notification's repository and pull request; a review or a
    /// comment opens over it.
    fn open_notification(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((_, path, notification, _)) = self.notifying.shown.iter().find(|(shown, ..)| *shown == id) else { return };
        let (path, notification) = (path.clone(), notification.clone());
        if !self.store.repositories.iter().any(|r| same_path(&r.path, &path)) {
            return;
        }
        // A sheet being filled in stays in front.
        let is_free = self.repo.sheet.is_none();
        if (!same_path(&self.repo.path, &path) || self.work.is_home) && !self.open_repository(&path, cx) {
            return;
        }
        let number = notification.number;
        let title = notification.body.split(&format!(" #{number}\n")).next().unwrap_or_default().to_string();
        self.when_loaded(cx, move |this, cx| this.show_place(Place::PullRequest(number), cx));
        if let Some(event) = notification.event.filter(|_| is_free) {
            self.repo.sheet = Some(Sheet::PullRequestEvent(Box::new(EventSheet { number, title, event })));
        }
        cx.notify();
    }

    /// The sheet's default button: Check Out, or Close on the pull
    /// request's own branch.
    pub(crate) fn finish_event_sheet(&mut self, sheet: Box<EventSheet>, cx: &mut Context<Self>) {
        if !self.is_checked_out(sheet.number) {
            self.check_out_pull_request(sheet.number, false, cx);
        }
    }

    fn is_checked_out(&self, number: u64) -> bool {
        self.current_pull_request().is_some_and(|p| p.number == number)
    }

    pub(crate) fn event_layer(&self, sheet: &EventSheet, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let event = &sheet.event;
        let (glyph, color) = match event.verdict {
            Verdict::Approved => (Icon::StatusClean, d.add),
            Verdict::ChangesRequested => (Icon::Changes, d.delete),
            _ => (Icon::Prompts, d.text2),
        };
        let big = |text: String| sans(div(), &t, 17., 600).child(text);
        let title = div()
            .flex()
            .items_start()
            .gap(px(8.))
            .child(div().pt(px(3.)).flex_shrink_0().child(icon(Icon::PullRequest, 17., t.col(d.text2))))
            .child(big(sheet.title.clone()).min_w_0().text_color(t.col(d.text)))
            .child(big(format!("#{}", sheet.number)).flex_shrink_0().text_color(t.col(d.text3)));
        let faint = |text: String| sans(div().flex_shrink_0(), &t, text_style::CALLOUT, 400).text_color(t.col(d.text3)).child(text);
        let headline = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.github_avatar(&event.author, &event.avatar_url, 24.))
            .child(icon(glyph, 13., t.col(color)))
            .child(sans(div().min_w_0(), &t, text_style::CALLOUT, 400).text_color(t.col(d.text)).child(format!("@{} {} your pull request", event.author, event.verb)))
            .children(event.at.map(|_| faint("·".into())))
            .children(event.at.map(|at| faint(crate::formatting::relative_time(at))));
        let body = if event.body.trim().is_empty() {
            sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text3)).child("No description provided.")
        } else {
            crate::markdown::document(&t, &event.body)
        };
        let url = event.url.clone();
        let is_current = self.is_checked_out(sheet.number);
        let close = self.sheet_button("cancel-sheet", "Close".into(), is_current, cx.listener(|this, _, _, cx| this.cancel_sheet(cx)));
        let buttons = div()
            .pt(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .children((!url.is_empty()).then(|| self.small_button("event-on-github", "View on GitHub").on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))))
            .child(div().flex_1())
            .child(close)
            .children((!is_current).then(|| self.sheet_button("confirm-sheet", "Check Out".into(), true, cx.listener(|this, _, _, cx| this.confirm_sheet(cx)))));
        let card = div()
            .id("sheet")
            .w(px(SHEET_STANDARD_WIDTH))
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(22.))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(title)
            .child(headline)
            .child(div().h(px(1.)).bg(t.col(d.line)))
            .child(div().id("event-body").max_h(px(320.)).overflow_y_scroll().child(body))
            .child(buttons);
        self.over_scrim("Pull Request Event", card, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toasts_text_is_never_markup() {
        let notification = Notification { title: "@a <b> & \"c\"\u{1}".into(), body: "</text> #1\nline".into(), number: 1, event: None };
        let xml = toast(&notification).unwrap().Content().unwrap();
        let lines = xml.GetElementsByTagName(&HSTRING::from("text")).unwrap();
        assert_eq!(lines.Length().unwrap(), 2);
        assert_eq!(lines.Item(0).unwrap().InnerText().unwrap(), "@a <b> & \"c\"");
        assert_eq!(lines.Item(1).unwrap().InnerText().unwrap(), "</text> #1\nline");
    }
}
