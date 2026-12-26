// The hooks git runs while Espalier waits for it (HookActivityView.swift,
// HookLinePresence.swift, HookFailedPrompt): the composer's line about the
// commit's hook, with its output and Stop, and the sheet about a hook that
// failed.

use std::time::{Duration, Instant};

use espalier_git::{HookRun, HookState};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, Pixels, Point, ScrollHandle, Window};

use crate::icons::{icon, Icon};
use crate::store::same_path;
use crate::style::{card_shadow, hsla, mono, sans, ThemeExt};
use crate::views::MainWindow;

/// How long a hook runs before the line shows, and then shows at least.
const DELAY: Duration = Duration::from_millis(300);
const MINIMUM: Duration = Duration::from_secs(1);
const OUTPUT_WIDTH: f32 = 520.;
const OUTPUT_HEIGHT: f32 = 260.;
/// The most of the output's end that's drawn.
const LONGEST_SHOWN: usize = 60_000;

#[derive(Default)]
pub struct HookLine {
    hook: Option<HookRun>,
    /// When the line started to show.
    since: Option<Instant>,
    is_waiting: bool,
    /// Where Show Output was clicked, while its popover is open.
    pub(crate) output_at: Option<Point<Pixels>>,
    scroll: ScrollHandle,
    /// The user ended the operation by its hook, so its error needs no
    /// telling.
    was_aborted: bool,
}

/// The end of a long text, from a line's start.
fn tail(text: &str) -> &str {
    if text.len() <= LONGEST_SHOWN {
        return text;
    }
    let mut start = text.len() - LONGEST_SHOWN;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    let rest = &text[start..];
    rest.find('\n').map_or(rest, |at| &rest[at + 1..])
}

impl MainWindow {
    /// Whether the commit, or an operation going on after conflicts, runs.
    fn shows_hooks(&self) -> bool {
        self.repo.changes.committing || (self.repo.busy.is_some() && self.repo.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_some()))
    }

    /// Follows a hook that started, wrote something, or ended.
    pub(crate) fn hook_changed(&mut self, hook: HookRun, cx: &mut Context<Self>) {
        if !same_path(&hook.repository, &self.repo.path) {
            return;
        }
        let is_running = hook.state() == HookState::Running;
        self.repo.hook.hook = Some(hook);
        self.repo.hook.scroll.scroll_to_bottom();
        if is_running && self.repo.hook.since.is_none() && !self.repo.hook.is_waiting {
            self.repo.hook.is_waiting = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DELAY).await;
                let shows = this.update(cx, |this, cx| {
                    this.repo.hook.is_waiting = false;
                    let runs = this.repo.hook.hook.as_ref().is_some_and(|h| h.state() == HookState::Running);
                    if runs && this.shows_hooks() {
                        this.repo.hook.since = Some(Instant::now());
                        cx.notify();
                    }
                    this.repo.hook.since.is_some()
                });
                if shows.is_ok_and(|shows| shows) {
                    cx.background_executor().timer(MINIMUM).await;
                    this.update(cx, |_, cx| cx.notify()).ok();
                }
            })
            .detach();
        }
        if self.repo.hook.since.is_some() {
            cx.notify();
        }
    }

    /// Takes the line away once its operation is over and it showed for its
    /// shortest time.
    pub(crate) fn settle_hook_line(&mut self) {
        let is_over = self.repo.hook.hook.as_ref().is_none_or(|h| !same_path(&h.repository, &self.repo.path))
            || (!self.shows_hooks() && self.repo.hook.since.is_some_and(|since| since.elapsed() >= MINIMUM));
        if is_over {
            self.repo.hook.since = None;
            self.repo.hook.output_at = None;
        }
    }

    pub(crate) fn hook_was_aborted(&mut self) {
        self.repo.hook.was_aborted = true;
    }

    /// Whether the user ended the last operation by its hook.
    pub(crate) fn take_hook_abort(&mut self) -> bool {
        std::mem::take(&mut self.repo.hook.was_aborted)
    }

    pub(crate) fn close_hook_output(&mut self) -> bool {
        self.repo.hook.output_at.take().is_some()
    }

    // MARK: Drawing

    /// The composer's hook line: a banner in the status's color, or in
    /// Frost the glyph and the text in a row.
    pub(crate) fn hook_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.repo.hook.since?;
        let hook = self.repo.hook.hook.as_ref()?;
        let t = self.theme;
        let d = &t.definition;
        let is_inline = d.is_frost();
        let (name, state) = (&hook.name, hook.state());
        let (text, color, glyph) = match state {
            HookState::Running => (format!("{name} hook running…"), d.palette.accent, None),
            HookState::Finished if name == "pre-auto-gc" => ("Optimizing repository…".to_string(), d.add, Some(Icon::StatusClean)),
            HookState::Finished => (format!("{name} hook finished"), d.add, Some(Icon::StatusClean)),
            HookState::Failed => (format!("{name} hook failed"), d.delete, Some(if is_inline { Icon::Failed } else { Icon::StatusInvalid })),
        };
        let glyph = match glyph {
            Some(image) => icon(image, 14., t.col(color)).into_any_element(),
            None => self.spinner_in(14., if is_inline { t.col(d.text2) } else { t.col(d.palette.accent) }),
        };
        let can_stop = state == HookState::Running;
        let stopped = hook.clone();
        let buttons = div()
            .flex_shrink_0()
            .ml_auto()
            .flex()
            .gap(px(8.))
            .child(self.small_button("hook-output", "Show Output").on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                this.repo.hook.output_at = Some(event.position());
                this.repo.hook.scroll.scroll_to_bottom();
                cx.notify();
            })))
            .child(
                self.small_button("stop-hook", "Stop")
                    .tooltip(crate::tooltip::tooltip(&t, format!("Stop the {name} hook")))
                    .when(!can_stop, |b| b.opacity(0.45))
                    .when(can_stop, |b| {
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            this.hook_was_aborted();
                            stopped.stop();
                            cx.notify();
                        }))
                    }),
            );
        // The buttons go under the text where both don't fit.
        let line = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(sans(div().max_w_full().truncate(), &t, 12., if is_inline { 400 } else { 500 }).text_color(t.col(d.text)).child(text))
            .child(buttons);
        let mark = div().size(px(18.)).flex_shrink_0().flex().items_center().justify_center().child(glyph);
        let row = div().flex().items_center().child(mark).child(line);
        Some(if is_inline {
            row.gap(px(8.)).into_any_element()
        } else {
            row.min_h(px(40.))
                .pl(px(9.))
                .pr(px(8.))
                .py(px(7.))
                .gap(px(10.))
                .rounded(px(d.radii.card))
                .bg(hsla(t.c(color.at_alpha(0.12, 0.2))))
                .into_any_element()
        })
    }

    /// What a hook wrote, in the code font, kept at its end.
    fn terminal(&self, id: &'static str, text: &str, padding: f32) -> gpui::Stateful<Div> {
        let t = self.theme;
        mono(div(), &t, 11., 400)
            .id(id)
            .max_h(px(OUTPUT_HEIGHT))
            .overflow_y_scroll()
            .track_scroll(&self.repo.hook.scroll)
            .p(px(padding))
            .text_color(t.col(t.definition.text))
            .child(crate::selectable::selectable(&t, "output", tail(text).trim_end().to_string()))
    }

    /// The Hook Output popover, over Show Output.
    pub(crate) fn hook_output(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.repo.hook.output_at?;
        let text = self.repo.hook.hook.as_ref()?.output();
        let t = self.theme;
        let d = &t.definition;
        let viewport = window.viewport_size();
        let content = if text.is_empty() {
            self.terminal("hook-transcript", "No output yet.", 12.).text_color(t.col(d.text2))
        } else {
            self.terminal("hook-transcript", &text, 12.)
        };
        let card = div()
            .id("hook-output-card")
            .absolute()
            .left((at.x - px(OUTPUT_WIDTH / 2.)).min(viewport.width - px(OUTPUT_WIDTH + 12.)).max(px(12.)))
            .bottom((viewport.height - at.y + px(20.)).max(px(12.)))
            .w(px(OUTPUT_WIDTH))
            .rounded(px(22.))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(sans(div().px(px(16.)).pt(px(14.)), &t, 15., if d.is_frost() { 600 } else { 700 }).text_color(t.col(d.text)).child("Hook Output"))
            .child(content);
        let close = cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
            this.close_hook_output();
            cx.notify();
        });
        Some(div().id("hook-output-layer").absolute().inset_0().occlude().on_mouse_down(gpui::MouseButton::Left, close).child(card).into_any_element())
    }

    /// What a failed hook wrote, in its sheet.
    pub(crate) fn hook_failure_output(&self, output: &str) -> Div {
        let d = &self.theme.definition;
        div().child(self.terminal("failed-hook-output", output, 12.).rounded(px(d.radii.card)).bg(self.theme.col(d.field)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_output_shows_its_last_whole_lines() {
        let text = format!("{}\nfé\nlast\n", "é".repeat(LONGEST_SHOWN));
        assert_eq!(tail(&text), "fé\nlast\n");
        assert_eq!(tail("short\n"), "short\n");
    }
}
