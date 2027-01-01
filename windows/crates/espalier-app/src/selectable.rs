// Text that can be selected and copied: commit messages, errors, what git
// and hooks wrote, and descriptions. A drag selects characters, a
// double-click words and a triple-click lines; one text at a time has a
// selection. Its links open on a click.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use espalier_theme::Theme;
use gpui::{
    div, prelude::*, AnyElement, App, Bounds, ClipboardItem, CursorStyle, Element, ElementId, FocusHandle, Global, GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, SharedString, StyledText, TextLayout, Window,
};

use crate::diff_select::{CopyText, SelectAllText};
use crate::style::ThemeExt;

pub const CONTEXT: &str = "SelectableText";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Unit {
    #[default]
    Character,
    Word,
    Line,
}

impl Unit {
    fn of(clicks: usize) -> Self {
        match clicks {
            0 | 1 => Unit::Character,
            2 => Unit::Word,
            _ => Unit::Line,
        }
    }

    /// What of `text` a press at `ix` selects.
    fn at(self, text: &str, ix: usize) -> Range<usize> {
        let ix = boundary(text, ix);
        match self {
            Unit::Character => ix..ix,
            Unit::Line => {
                let start = text[..ix].rfind('\n').map_or(0, |at| at + 1);
                let end = text[ix..].find('\n').map_or(text.len(), |at| ix + at + 1);
                start..end
            }
            Unit::Word => {
                let is_word = |c: char| c.is_alphanumeric() || c == '_';
                let Some(first) = text[ix..].chars().next().or_else(|| text[..ix].chars().next_back()) else { return ix..ix };
                if !is_word(first) {
                    return ix..text[ix..].chars().next().map_or(ix, |c| ix + c.len_utf8());
                }
                let start = text[..ix].char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(ix, |(at, _)| at);
                let end = text[ix..].char_indices().find(|(_, c)| !is_word(*c)).map_or(text.len(), |(at, _)| ix + at);
                start..end
            }
        }
    }
}

/// The nearest place at or before `ix` between two characters.
fn boundary(text: &str, ix: usize) -> usize {
    (0..=ix.min(text.len())).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0)
}

struct Selected {
    owner: GlobalElementId,
    text: SharedString,
    unit: Unit,
    /// What the press selected, which a drag extends.
    pressed: Range<usize>,
    range: Range<usize>,
    is_dragging: bool,
}

/// The app's one selection of text.
#[derive(Default)]
struct Selection {
    focus: Option<FocusHandle>,
    selected: Option<Selected>,
}

impl Global for Selection {}

impl Selection {
    /// The selected range of the text `id` draws. More text at its end
    /// leaves a selection be; other text drops it.
    fn range_of(&mut self, id: &GlobalElementId, text: &SharedString) -> Option<Range<usize>> {
        let selected = self.selected.as_mut().filter(|s| s.owner == *id)?;
        if selected.text != *text {
            if !text.starts_with(selected.text.as_ref()) {
                self.selected = None;
                return None;
            }
            selected.text = text.clone();
        }
        Some(selected.range.clone())
    }

    fn drag_to(&mut self, ix: usize) {
        let Some(s) = &mut self.selected else { return };
        let here = s.unit.at(&s.text, ix);
        s.range = s.pressed.start.min(here.start)..s.pressed.end.max(here.end);
    }
}

pub struct Selectable {
    id: ElementId,
    text: SharedString,
    color: Hsla,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    links: Rc<Vec<(Range<usize>, String)>>,
}

pub fn selectable(t: &Theme, id: impl Into<ElementId>, text: impl Into<SharedString>) -> Selectable {
    let d = &t.definition;
    let color = t.col(d.palette.accent.at_alpha(d.text_selection_alpha.0, d.text_selection_alpha.1));
    Selectable { id: id.into(), text: text.into(), color, highlights: Vec::new(), links: Rc::default() }
}

impl Selectable {
    pub fn highlights(mut self, highlights: Vec<(Range<usize>, HighlightStyle)>) -> Self {
        self.highlights = highlights;
        self
    }

    pub fn links(mut self, links: Vec<(Range<usize>, String)>) -> Self {
        self.links = Rc::new(links);
        self
    }
}

pub struct Shown {
    child: AnyElement,
    layout: TextLayout,
}

impl Element for Selectable {
    type RequestLayoutState = Shown;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Shown) {
        let selection = cx.default_global::<Selection>();
        let range = id.and_then(|id| selection.range_of(id, &self.text));
        let focus = selection.focus.clone().filter(|_| range.is_some());
        let mark = HighlightStyle { background_color: Some(self.color), ..Default::default() };
        let marked = range.filter(|r| !r.is_empty()).map(|r| (r, mark));
        let highlights: Vec<_> = gpui::combine_highlights(std::mem::take(&mut self.highlights), marked).collect();
        let styled = StyledText::new(self.text.clone()).with_highlights(highlights);
        let layout = styled.layout().clone();
        let mut child = div()
            .max_w_full()
            .when_some(focus, |text, focus| {
                text.track_focus(&focus)
                    .key_context(CONTEXT)
                    .on_action(|_: &CopyText, _, cx| {
                        let Some(s) = &cx.default_global::<Selection>().selected else { return };
                        let copied = s.text.get(s.range.clone()).unwrap_or_default().to_string();
                        if !copied.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(copied));
                        }
                    })
                    .on_action(|_: &SelectAllText, window, cx| {
                        if let Some(s) = &mut cx.default_global::<Selection>().selected {
                            s.range = 0..s.text.len();
                        }
                        window.refresh();
                    })
            })
            .child(styled)
            .into_any_element();
        (child.request_layout(window, cx), Shown { child, layout })
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, shown: &mut Shown, window: &mut Window, cx: &mut App) -> Hitbox {
        shown.child.prepaint(window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, shown: &mut Shown, hitbox: &mut Hitbox, window: &mut Window, cx: &mut App) {
        shown.child.paint(window, cx);
        let Some(id) = id.cloned() else { return };
        let (layout, links, text) = (shown.layout.clone(), self.links.clone(), self.text.clone());
        let link_at = {
            let (layout, links) = (layout.clone(), links.clone());
            move |position| layout.index_for_position(position).ok().and_then(|ix| links.iter().position(|(range, _)| range.contains(&ix)))
        };
        let over = link_at(window.mouse_position());
        let shown_over = window.with_element_state(&id, |state: Option<Rc<Cell<Option<usize>>>>, _| {
            let state = state.unwrap_or_default();
            state.set(over);
            (state.clone(), state)
        });
        window.set_cursor_style(if over.is_some() { CursorStyle::PointingHand } else { CursorStyle::IBeam }, hitbox);

        window.on_mouse_event({
            let (id, layout, hitbox) = (id.clone(), layout.clone(), hitbox.clone());
            move |event: &MouseDownEvent, phase, window, cx| {
                if event.button != MouseButton::Left {
                    return;
                }
                if !phase.bubble() || !hitbox.is_hovered(window) {
                    // A press anywhere else drops the selection.
                    if phase.capture() && !hitbox.is_hovered(window) && cx.default_global::<Selection>().selected.take_if(|s| s.owner == id).is_some() {
                        window.refresh();
                    }
                    return;
                }
                let focus = match &cx.default_global::<Selection>().focus {
                    Some(focus) => focus.clone(),
                    None => cx.focus_handle(),
                };
                let ix = layout.index_for_position(event.position).unwrap_or_else(|nearest| nearest);
                let unit = Unit::of(event.click_count);
                let pressed = unit.at(&text, ix);
                let selection = cx.default_global::<Selection>();
                selection.focus = Some(focus.clone());
                selection.selected = Some(Selected { owner: id.clone(), text: text.clone(), unit, range: pressed.clone(), pressed, is_dragging: true });
                window.focus(&focus, cx);
                window.prevent_default();
                window.refresh();
            }
        });
        window.on_mouse_event({
            let (id, layout, hitbox) = (id.clone(), layout.clone(), hitbox.clone());
            let link_at = link_at.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                if !phase.bubble() {
                    return;
                }
                let selection = cx.default_global::<Selection>();
                if selection.selected.as_ref().is_some_and(|s| s.is_dragging && s.owner == id) {
                    selection.drag_to(layout.index_for_position(event.position).unwrap_or_else(|nearest| nearest));
                    window.refresh();
                } else if hitbox.is_hovered(window) && link_at(event.position) != shown_over.get() {
                    window.refresh();
                }
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if !phase.bubble() || event.button != MouseButton::Left {
                return;
            }
            let Some(s) = cx.default_global::<Selection>().selected.as_mut().filter(|s| s.is_dragging && s.owner == id) else { return };
            s.is_dragging = false;
            let is_click = s.range.is_empty();
            if let Some(link) = link_at(event.position).filter(|_| is_click) {
                cx.open_url(&links[link].1);
            }
            window.refresh();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_select_characters_words_and_lines() {
        let text = "Größe of_it,\nnext line";
        let selected = |clicks, ix| &text[Unit::of(clicks).at(text, ix)];
        // Inside "ö", which is two bytes.
        assert_eq!(selected(1, 3), "");
        assert_eq!(selected(2, 3), "Größe");
        assert_eq!(selected(2, 9), "of_it");
        assert_eq!(selected(2, text.find(',').unwrap()), ",");
        assert_eq!(selected(3, 2), "Größe of_it,\n");
        assert_eq!(selected(3, text.len()), "next line");
        assert_eq!(selected(2, text.len() + 9), "line");
        assert_eq!(Unit::Word.at("", 0), 0..0);
    }

    struct Page(&'static str);

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let theme = Theme::default_look(espalier_theme::Appearance::Light);
            div().size_full().text_size(gpui::px(16.)).child(selectable(&theme, "message", self.0)).child(div().h(gpui::px(200.)))
        }
    }

    #[gpui::test]
    fn a_drag_selects_what_copy_copies_until_a_press_elsewhere(cx: &mut gpui::TestAppContext) {
        let (page, cx) = cx.add_window_view(|_, _| Page("one two three"));
        let none = gpui::Modifiers::none();
        let at = |x: f32, y: f32| gpui::point(gpui::px(x), gpui::px(y));
        let copied = |cx: &mut gpui::VisualTestContext| {
            cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
            cx.dispatch_action(CopyText);
            cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default()
        };
        cx.simulate_mouse_down(at(1., 8.), MouseButton::Left, none);
        cx.simulate_mouse_move(at(500., 8.), MouseButton::Left, none);
        cx.simulate_mouse_up(at(500., 8.), MouseButton::Left, none);
        assert_eq!(copied(cx), "one two three");
        // More of the same text leaves the selection, and other text drops it.
        page.update(cx, |page, cx| {
            page.0 = "one two three\nfour";
            cx.notify();
        });
        cx.run_until_parked();
        assert_eq!(copied(cx), "one two three");
        cx.simulate_mouse_down(at(20., 150.), MouseButton::Left, none);
        cx.simulate_mouse_up(at(20., 150.), MouseButton::Left, none);
        assert_eq!(copied(cx), "before");
    }
}
