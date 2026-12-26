// `@` and `#` completions in the commit message's fields: the word at the
// caret is looked up among the repository's people or its open issues, and
// the matches show in a list under it until the caret leaves the word.
// Ported from EspalierUI's ComposerCompletions, SuggestionList and
// ComposerCompletionSession.

use std::ops::Range;
use std::time::{Duration, Instant};

use espalier_github::{matching_people, Api, OpenIssues};
use gpui::{div, prelude::*, px, AnyElement, Context, Entity, Focusable, Window};

use crate::style::{sans, ThemeExt};
use crate::text_field::{ListKey, TextField};
use crate::views::MainWindow;

/// The issues are read again at most this often.
const ISSUES_LAST: Duration = Duration::from_secs(60);
const ROW_HEIGHT: f32 = 24.;
/// From the list's edge to its text.
const TEXT_INSET: f32 = 12.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trigger {
    User,
    Issue,
}

/// The `@` or `#` word that ends at the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Token {
    trigger: Trigger,
    query: String,
    range: Range<usize>,
}

impl Token {
    pub(crate) fn at(caret: usize, text: &str) -> Option<Self> {
        let before = text.get(..caret)?;
        let start = before.rfind(['@', '#'])?;
        let trigger = if before[start..].starts_with('@') { Trigger::User } else { Trigger::Issue };
        // It starts a word.
        if start > 0 && !before[..start].ends_with([' ', '\n']) {
            return None;
        }
        let starts = |c: char| c.is_ascii_alphanumeric() || matches!(c, '\\' | '+' | '-');
        let continues = |c: char| c.is_ascii_alphanumeric() || c == '_' || (c == '-' && trigger == Trigger::User);
        let is_word = |(i, c): (usize, char)| if i == 0 { starts(c) } else { continues(c) };
        let query = &before[start + 1..];
        if !query.chars().enumerate().all(is_word) {
            return None;
        }
        // The caret is at the word's end.
        let next = text[caret..].chars().next();
        if next.is_some_and(|c| is_word((query.chars().count(), c))) {
            return None;
        }
        Some(Self { trigger, query: query.into(), range: start..caret })
    }
}

/// A row of a list of suggestions: what it inserts, and more about it.
pub(crate) type Suggestion = (String, Option<String>);

#[derive(Default)]
pub(crate) struct Completions {
    /// The list that's open: in the summary or the description, and where
    /// its word starts.
    open: Option<(bool, usize)>,
    suggestions: Vec<Suggestion>,
    highlighted: usize,
    /// Set while a suggestion goes into the text, which isn't typing.
    is_inserting: bool,
    /// The repository's open issues, and when they were asked for.
    issues: Option<((String, String), Instant, OpenIssues)>,
}

impl MainWindow {
    fn message_field(&self, is_summary: bool) -> Entity<TextField> {
        if is_summary { self.repo.changes.summary.clone() } else { self.repo.changes.description.clone() }
    }

    fn message_token(&self, is_summary: bool, cx: &Context<Self>) -> Option<Token> {
        let field = self.message_field(is_summary);
        let field = field.read(cx);
        Token::at(field.caret()?, field.text())
    }

    /// Looks up the word at the caret after typing.
    pub(crate) fn message_typed(&mut self, is_summary: bool, cx: &mut Context<Self>) {
        if self.repo.changes.completions.is_inserting {
            return;
        }
        let Some(token) = self.message_token(is_summary, cx) else { return self.close_completions(cx) };
        let path = self.repo.path.clone();
        let still = move |this: &Self, token: &Token, cx: &Context<Self>| this.repo.path == path && this.message_token(is_summary, cx).as_ref() == Some(token);
        match token.trigger {
            Trigger::User => self.with_people(cx, move |this, people, cx| {
                if !still(this, &token, cx) {
                    return;
                }
                let own = this.github.link.as_ref().and_then(|l| l.account.as_ref()).map(|a| a.login.clone());
                let found = matching_people(people, &token.query)
                    .into_iter()
                    .filter(|p| Some(&p.login) != own.as_ref())
                    .map(|p| (format!("@{}", p.login), p.name.clone()))
                    .collect();
                this.show_completions(is_summary, &token, found, cx);
            }),
            Trigger::Issue => {
                self.show_issues(is_summary, &token, cx);
                self.read_issues(cx, move |this, cx| {
                    if still(this, &token, cx) {
                        this.show_issues(is_summary, &token, cx);
                    }
                });
            }
        }
    }

    fn show_issues(&mut self, is_summary: bool, token: &Token, cx: &mut Context<Self>) {
        let target = self.github.link.as_ref().map(|l| &l.target);
        let found = match &self.repo.changes.completions.issues {
            Some((of, _, issues)) if Some(of) == target => {
                issues.matching(&token.query).into_iter().map(|i| (format!("#{}", i.number), Some(i.title.clone()))).collect()
            }
            _ => Vec::new(),
        };
        self.show_completions(is_summary, token, found, cx);
    }

    /// Reads the issues that changed, unless they were just read.
    fn read_issues(&mut self, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) {
        let Some((target, account)) = self.github.link.as_ref().and_then(|l| Some((l.target.clone(), l.account.clone()?))) else { return };
        let known = match &self.repo.changes.completions.issues {
            Some((of, at, _)) if *of == target && at.elapsed() < ISSUES_LAST => return,
            Some((of, _, issues)) if *of == target => issues.clone(),
            _ => OpenIssues::default(),
        };
        let since = known.latest().map(str::to_string);
        self.repo.changes.completions.issues = Some((target.clone(), Instant::now(), known));
        let transport = self.github.transport.clone();
        let of = target.clone();
        let read = cx.background_executor().spawn(async move {
            Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport }.issues(&of.0, &of.1, since.as_deref())
        });
        cx.spawn(async move |this, cx| {
            let Ok(read) = read.await else { return };
            this.update(cx, |this, cx| {
                if let Some((_, _, issues)) = this.repo.changes.completions.issues.as_mut().filter(|(of, ..)| *of == target) {
                    issues.update(read);
                    then(this, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_completions(&mut self, is_summary: bool, token: &Token, suggestions: Vec<Suggestion>, cx: &mut Context<Self>) {
        if suggestions.is_empty() {
            return self.close_completions(cx);
        }
        let c = &mut self.repo.changes.completions;
        // The highlight stays with its suggestion.
        let old = c.open.and(c.suggestions.get(c.highlighted)).map(|(title, _)| title.clone());
        c.highlighted = suggestions.iter().position(|(title, _)| Some(title) == old.as_ref()).unwrap_or(0);
        c.suggestions = suggestions;
        c.open = Some((is_summary, token.range.start));
        self.message_field(is_summary).update(cx, |f, _| f.set_completing(true));
        cx.notify();
    }

    pub(crate) fn close_completions(&mut self, cx: &mut Context<Self>) {
        if let Some((is_summary, _)) = self.repo.changes.completions.open.take() {
            self.repo.changes.completions.suggestions.clear();
            self.message_field(is_summary).update(cx, |f, _| f.set_completing(false));
            cx.notify();
        }
    }

    /// Closes the list once the caret leaves its word or the field loses
    /// focus.
    pub(crate) fn follow_completions(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some((is_summary, start)) = self.repo.changes.completions.open else { return };
        let is_focused = self.message_field(is_summary).read(cx).focus_handle(cx).is_focused(window);
        if !is_focused || self.message_token(is_summary, cx).is_none_or(|t| t.range.start != start) {
            self.close_completions(cx);
        } else if self.message_field(is_summary).read(cx).origin_below(start).is_none() {
            window.request_animation_frame();
        }
    }

    pub(crate) fn completions_key(&mut self, key: ListKey, cx: &mut Context<Self>) {
        let c = &mut self.repo.changes.completions;
        match key {
            ListKey::Down => c.highlighted = (c.highlighted + 1).min(c.suggestions.len().saturating_sub(1)),
            ListKey::Up => c.highlighted = c.highlighted.saturating_sub(1),
            ListKey::Close => self.close_completions(cx),
            ListKey::Accept | ListKey::Tab => self.accept_completion(self.repo.changes.completions.highlighted, cx),
        }
        cx.notify();
    }

    fn accept_completion(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some((is_summary, _)) = self.repo.changes.completions.open else { return };
        let Some((title, _)) = self.repo.changes.completions.suggestions.get(ix).cloned() else { return };
        if let Some(token) = self.message_token(is_summary, cx) {
            self.message_field(is_summary).update(cx, |f, cx| f.replace(token.range, &title, cx));
            // Its change arrives after this returns.
            self.repo.changes.completions.is_inserting = true;
            let this = cx.entity();
            cx.defer(move |cx| this.update(cx, |this, _| this.repo.changes.completions.is_inserting = false));
        }
        self.close_completions(cx);
    }

    /// The list, under its word.
    pub(crate) fn completions_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = &self.repo.changes.completions;
        let (is_summary, start) = c.open?;
        let origin = self.message_field(is_summary).read(cx).origin_below(start)?;
        let card = self.suggestions_card(
            "message-completions",
            &c.suggestions,
            c.highlighted,
            |this, ix| std::mem::replace(&mut this.repo.changes.completions.highlighted, ix) != ix,
            |this, ix, cx| this.accept_completion(ix, cx),
            cx,
        );
        let at = gpui::anchored().position(gpui::point(origin.x - px(TEXT_INSET), origin.y)).snap_to_window_with_margin(px(8.)).child(card);
        Some(gpui::deferred(at).with_priority(1).into_any_element())
    }

    /// A list of suggestions in a menu's card: each with more about it
    /// after it, the highlighted one filled.
    pub(crate) fn suggestions_card(
        &self,
        id: &'static str,
        suggestions: &[Suggestion],
        highlighted: usize,
        highlight: fn(&mut Self, usize) -> bool,
        accept: fn(&mut Self, usize, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let mut list = div().id(id).max_h(px(ROW_HEIGHT * 8.)).overflow_y_scroll().flex().flex_col();
        for (ix, (title, detail)) in suggestions.iter().enumerate() {
            let row = div()
                .id(ix)
                .h(px(ROW_HEIGHT))
                .flex_shrink_0()
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(d.radii.small))
                .when(ix == highlighted, |r| r.bg(t.col(d.selection)))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if highlight(this, ix) {
                        cx.notify();
                    }
                }))
                // Focus stays in the field.
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    accept(this, ix, cx);
                }))
                .child(title.clone())
                .children(detail.clone().map(|detail| div().min_w_0().truncate().text_color(t.col(d.text3)).child(detail)));
            list = list.child(row);
        }
        sans(div(), &t, 13., 400)
            .mt(px(4.))
            .p(px(4.))
            .max_w(px(420.))
            .occlude()
            .whitespace_nowrap()
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .text_color(t.col(d.text))
            .border_1()
            .border_color(t.col(d.raised_ring))
            .shadow(crate::style::card_shadow(&t))
            .child(list)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_word_that_ends_at_the_caret() {
        let at = |text: &str, caret: usize| Token::at(caret, text).map(|t| (t.trigger, t.query, t.range));
        assert_eq!(at("@", 1), Some((Trigger::User, "".into(), 0..1)));
        assert_eq!(at("Thanks @am-r_1", 14), Some((Trigger::User, "am-r_1".into(), 7..14)));
        assert_eq!(at("é\n#14 more", 6), Some((Trigger::Issue, "14".into(), 3..6)));
        // Inside a word, after another character, or across punctuation.
        assert_eq!(at("@amal", 3), None);
        assert_eq!(at("me@example", 10), None);
        assert_eq!(at("#1-2", 4), None);
        assert_eq!(at("@amal ", 6), None);
        assert_eq!(at("no word", 7), None);
    }
}
