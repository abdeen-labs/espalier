// How a failed operation is told (ErrorHost.swift, RawOutputSheet.swift,
// Recovery.swift): its title and message, git's raw output in a code card,
// and a button for what gets past it.

use std::rc::Rc;

use espalier_git::{clear_leftover_rebase, create_stash_entry, failure, git_dir, leftover_rebase, ExecOptions, LeftoverRebase, raw_output, signing_failure, Failure, GitError};
use espalier_theme::metrics;
use gpui::{div, prelude::*, px, AnyElement, Context, Div, ScrollHandle};

use crate::branches::{describe_branch_error, Notice, Tone, SHEET_COMPACT_WIDTH};
use crate::icons::icon;
use crate::settings::Pane;
use crate::style::{mono, ThemeExt};
use crate::views::MainWindow;

const OUTPUT_WIDTH: f32 = 620.;
const OUTPUT_HEIGHT: f32 = 260.;
const COPY: &str = "copy-output";
/// More files than this are only counted.
const MAXIMUM_FILES: usize = 10;

/// The operation to run again.
pub type Retry = Rc<dyn Fn(&mut MainWindow, &mut Context<MainWindow>)>;

#[derive(Clone)]
pub enum Recovery {
    Fetch,
    StashAndRetry(Retry),
    ClearRebaseAndRetry(Retry),
    /// Signs in to the server again, then runs the operation again.
    SignIn { endpoint: String, retry: Option<Retry> },
    OpenAccounts,
    RequestAccess(String),
}

impl Recovery {
    fn title(&self) -> &'static str {
        match self {
            Recovery::Fetch => "Fetch",
            Recovery::StashAndRetry(_) => "Stash Changes and Continue",
            Recovery::ClearRebaseAndRetry(_) => "Clear Old Rebase and Continue",
            Recovery::SignIn { .. } => "Continue in Browser",
            Recovery::OpenAccounts => "Open Settings",
            Recovery::RequestAccess(_) => "Request Access on GitHub",
        }
    }
}

/// What an error's alert shows besides its message.
#[derive(Clone, Default)]
pub struct Details {
    pub title: Option<&'static str>,
    /// Git's output, shown as it is.
    pub output: Option<String>,
    pub recovery: Option<Recovery>,
    scroll: ScrollHandle,
}

/// Lines of files, and how many more there are.
pub(crate) fn listed_files(files: &[String]) -> String {
    let mut lines: Vec<String> = files.iter().take(MAXIMUM_FILES).map(|f| format!("• {f}")).collect();
    if files.len() > MAXIMUM_FILES {
        lines.push(format!("and {} more", crate::formatting::count(files.len() - MAXIMUM_FILES)));
    }
    lines.join("\n")
}

impl MainWindow {
    /// Shows why git failed. `retry` runs the operation again, for the ways
    /// out that go on with it.
    pub(crate) fn fail(&mut self, error: &GitError, retry: Option<Retry>) {
        let name = match error {
            GitError::Failed { name, .. } => name.as_str(),
            _ => "",
        };
        let title = if name.starts_with("push") {
            Some("Push Failed")
        } else if name.starts_with("createCommit") || name.starts_with("commit") {
            Some("Commit Failed")
        } else {
            None
        };
        let mut details = Details { title, ..Default::default() };
        let mut message = describe_branch_error(error);
        let account = self.github.link.as_ref().and_then(|l| l.account.as_ref());
        match failure(error) {
            Failure::WorkflowScope(path) => {
                if let Some(account) = account {
                    details.title = Some("Push Rejected");
                    message = format!("The server rejected the push because it changes the workflow file {path}. To push changes to workflow files, Espalier needs more permissions.\n\nOpen your browser to give Espalier permission to update workflow files?");
                    details.recovery = Some(Recovery::SignIn { endpoint: account.endpoint.clone(), retry });
                }
            }
            Failure::SamlSignIn(organization) => {
                if let Some(account) = account {
                    details.title = Some("Re-authorization Required");
                    message = format!("The \u{201C}{organization}\u{201D} organization requires SAML single sign-on. To access this repository, sign in again and give Espalier permission to access the organization's repositories.\n\nOpen your browser to give Espalier permission?");
                    details.recovery = Some(Recovery::SignIn { endpoint: account.endpoint.clone(), retry });
                }
            }
            Failure::OAuthRestricted(organization) => {
                details.title = Some("Organization Access Restricted");
                message = format!("The \"{organization}\" organization has enabled OAuth App access restrictions, so Espalier can't access its repositories until an organization owner approves Espalier. Signing in again won't change that.\n\nYou can ask for approval on Espalier's page in your GitHub settings.");
                details.recovery = account.map(|account| Recovery::RequestAccess(espalier_github::application_settings_url(account)));
            }
            Failure::PushRejected => {
                details.title = Some("Newer Commits on Remote");
                message = "The remote branch has commits that your local branch doesn't, so Espalier can't push yet. Fetch them first, then combine them with your commits.".into();
                details.recovery = Some(Recovery::Fetch);
            }
            Failure::FileTooLarge(files) => {
                details.title = Some("File Size Limit Exceeded");
                if !files.is_empty() {
                    message += &format!("\n\nFiles over the limit:\n{}", listed_files(&files));
                }
            }
            Failure::LocalChanges(_) => {
                let has_branch = self.repo.snapshot.as_ref().is_ok_and(|s| s.status.current_branch.is_some() && s.status.current_tip.is_some());
                details.title = None;
                if let Some(retry) = retry.filter(|_| has_branch) {
                    message += "\n\nYou can stash your changes now and restore them afterward.";
                    details.recovery = Some(Recovery::StashAndRetry(retry));
                }
            }
            Failure::SignIn => details.recovery = Some(Recovery::OpenAccounts),
            Failure::Other if let Some((leftover, retry)) = self.leftover_rebase(error).zip(retry.clone()) => {
                message = "An earlier rebase didn't finish, and Git won't start another until it's cleared. Some of its files are missing, so Espalier can't continue or abort it. Clearing it leaves your branch and your changes as they are.".into();
                if leftover.has_autostash {
                    message += "\n\nThe changes it set aside will be saved in Git's stash list as \u{201C}autostash\u{201D}.";
                }
                details.recovery = Some(Recovery::ClearRebaseAndRetry(retry));
            }
            Failure::Other => {
                details.output = raw_output(error);
                if details.output.is_some() {
                    message = String::new();
                }
                if let Some(why) = signing_failure(error, if name.contains("Tag") { "tag" } else { "commit" }) {
                    details.title = details.title.or(Some("Signing Failed"));
                    message = why;
                }
            }
        }
        details.scroll.scroll_to_bottom();
        self.repo.notice = Some(Notice { message, tone: Tone::Error, details: Box::new(details) });
    }

    /// The rebase git refused to start another over, when it can't go on.
    fn leftover_rebase(&self, error: &GitError) -> Option<LeftoverRebase> {
        let GitError::Failed { stderr, .. } = error else { return None };
        let runtime = self.runtime.as_ref().filter(|_| stderr.contains("there is already a rebase-"))?;
        leftover_rebase(&git_dir(runtime, &self.repo.path, &ExecOptions::default()).ok()?)
    }

    /// The error's button, or closing it when there's no way out.
    pub(crate) fn confirm_error(&mut self, cx: &mut Context<Self>) {
        let Some(notice) = self.repo.notice.take_if(|n| n.is_error()) else { return };
        match notice.details.recovery {
            None => {}
            Some(Recovery::Fetch) => self.fetch_now(cx),
            Some(Recovery::OpenAccounts) => self.open_settings(Some(Pane::Accounts), cx),
            Some(Recovery::RequestAccess(url)) => cx.open_url(&url),
            Some(Recovery::SignIn { endpoint, retry }) => {
                let account = self.github.accounts.accounts().iter().find(|a| a.endpoint == endpoint).cloned();
                self.open_sign_in(!espalier_github::is_dot_com(&endpoint), account.as_ref(), cx);
                self.repo.retry_after_sign_in = retry;
            }
            Some(Recovery::ClearRebaseAndRetry(retry)) => {
                self.run("Clearing the old rebase".into(), cx, clear_leftover_rebase, move |this, result| match result {
                    Ok(()) => this.repo.next_retry = Some(retry),
                    Err(error) => this.fail(&error, None),
                });
            }
            Some(Recovery::StashAndRetry(retry)) => {
                let Some(branch) = self.repo.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone()) else { return };
                self.run("Stashing changes".into(), cx, move |rt, path, opts| create_stash_entry(rt, path, &branch, opts).map(|_| ()), move |this, result| match result {
                    Ok(()) => this.repo.next_retry = Some(retry),
                    Err(error) => this.fail(&error, None),
                });
            }
        }
        cx.notify();
    }

    pub(crate) fn alert_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.repo.sheet.is_some() {
            return None;
        }
        let notice = self.repo.notice.as_ref().filter(|n| n.is_error())?;
        let details = &notice.details;
        let (cancel, confirm) = match &details.recovery {
            Some(recovery) => {
                let is_question = matches!(recovery, Recovery::SignIn { .. } | Recovery::Fetch);
                (Some(if is_question { "Cancel" } else { "Close" }.to_string()), recovery.title())
            }
            None => (None, "Close"),
        };
        self.modal_card(
            details.title.unwrap_or("Error").into(),
            Some(notice.message.clone()).filter(|m| !m.is_empty()),
            if details.output.is_some() { OUTPUT_WIDTH } else { SHEET_COMPACT_WIDTH },
            details.output.as_ref().map(|output| self.output_card(output, &details.scroll)),
            cancel,
            Some(confirm.into()),
            true,
            cx.listener(|this, _, _, cx| this.confirm_error(cx)),
            cx,
        )
    }

    fn output_card(&self, output: &str, scroll: &ScrollHandle) -> Div {
        let t = self.theme;
        let d = &t.definition;
        div().rounded(px(d.radii.card)).bg(t.col(d.field)).overflow_hidden().child(
            mono(div(), &t, 11., 400)
                .id("raw-output")
                .max_h(px(OUTPUT_HEIGHT))
                .overflow_y_scroll()
                .track_scroll(scroll)
                .p(px(14.))
                .text_color(t.col(d.text))
                .child(crate::selectable::selectable(&t, "output", output.to_string())),
        )
    }

    /// Copy, at the start of the buttons under git's output.
    pub(crate) fn copy_output(&self, cx: &mut Context<Self>) -> Option<Div> {
        let output = self.repo.notice.as_ref().filter(|n| n.is_error() && self.repo.sheet.is_none())?.details.output.clone()?;
        let t = self.theme;
        Some(
            div().mr_auto().child(
                self.capsule_button(COPY, "Copy".into(), crate::branches::CapsuleKind::Quiet, cx.listener(move |this, _, _, cx| this.copy_and_check(COPY, &output, cx)))
                    .flex_row_reverse()
                    .gap(px(metrics::INSET_SMALL))
                    .child(icon(self.copy_glyph(COPY), 12., t.col(t.definition.text))),
            ),
        )
    }
}
