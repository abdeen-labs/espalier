// A text field drawn in the theme's fonts: one line (the commit summary)
// or several that wrap (the description), with a placeholder, the caret
// and selection, the mouse, the clipboard, and input methods. Adapted
// from GPUI's input example.

use std::ops::Range;

use gpui::{
    actions, div, fill, point, prelude::*, px, relative, size, App, Bounds, ClipboardItem, Context, CursorStyle, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla, KeyBinding, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, SharedString, Style, TextRun, UTF16Selection,
    UnderlineStyle, Window, WrappedLine,
};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    text_field,
    [Backspace, Delete, Left, Right, Up, Down, SelectLeft, SelectRight, SelectUp, SelectDown, SelectAll, Home, End, Paste, Cut, Copy, Enter, WordLeft, WordRight, Submit, Clear, FocusNext, FocusPrevious, Undo, Redo, DeleteWord, DeleteWordAfter, SelectWordLeft, SelectWordRight, SelectHome, SelectEnd, Start, Finish]
);

/// The Edit menu's commands for whatever has the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl Edit {
    pub fn title(self) -> &'static str {
        match self {
            Edit::Undo => "Undo",
            Edit::Redo => "Redo",
            Edit::Cut => "Cut",
            Edit::Copy => "Copy",
            Edit::Paste => "Paste",
            Edit::SelectAll => "Select All",
        }
    }

    pub fn dispatch(self, window: &mut Window, cx: &mut App) {
        let actions: [Option<Box<dyn gpui::Action>>; 2] = match self {
            Edit::Undo => [Some(Box::new(Undo)), None],
            Edit::Redo => [Some(Box::new(Redo)), None],
            Edit::Cut => [Some(Box::new(Cut)), None],
            Edit::Copy => [Some(Box::new(Copy)), Some(Box::new(crate::diff_select::CopyText))],
            Edit::Paste => [Some(Box::new(Paste)), None],
            Edit::SelectAll => [Some(Box::new(SelectAll)), Some(Box::new(crate::diff_select::SelectAllText))],
        };
        if let Some(action) = actions.into_iter().flatten().find(|a| window.is_action_available(a.as_ref(), cx)) {
            window.dispatch_action(action, cx);
        }
    }
}

/// The keys a text field takes (the platform's: Ctrl on Windows).
pub fn bind_keys(cx: &mut App) {
    let context = Some("TextField");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("ctrl-left", WordLeft, context),
        KeyBinding::new("ctrl-right", WordRight, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("enter", Enter, context),
        KeyBinding::new("ctrl-enter", Submit, context),
        KeyBinding::new("escape", Clear, context),
        KeyBinding::new("tab", FocusNext, context),
        KeyBinding::new("shift-tab", FocusPrevious, context),
        KeyBinding::new("ctrl-z", Undo, context),
        KeyBinding::new("ctrl-y", Redo, context),
        KeyBinding::new("ctrl-shift-z", Redo, context),
        KeyBinding::new("ctrl-backspace", DeleteWord, context),
        KeyBinding::new("ctrl-delete", DeleteWordAfter, context),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, context),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("ctrl-home", Start, context),
        KeyBinding::new("ctrl-end", Finish, context),
    ]);
}

/// A field's text before each edit, and after those undone.
#[derive(Default)]
struct Edits {
    undo: Vec<(String, Range<usize>)>,
    redo: Vec<(String, Range<usize>)>,
    /// Where the next letter goes on with the word being typed, or the next
    /// deletion with the one before.
    typing: Option<usize>,
    deleting: Option<usize>,
}

const MAXIMUM_EDITS: usize = 200;

impl Edits {
    /// Keeps the text as it is before `text` replaces `range`, unless that
    /// goes on with the last edit: a word typed, or letters deleted, is
    /// undone at once.
    fn remember(&mut self, content: &str, selected: &Range<usize>, range: &Range<usize>, text: &str) {
        let types = range.is_empty() && text.graphemes(true).count() == 1;
        let deletes = text.is_empty() && content[range.clone()].graphemes(true).count() == 1;
        let goes_on = (types && self.typing == Some(range.start) && !text.starts_with(char::is_whitespace))
            || (deletes && (self.deleting == Some(range.end) || self.deleting == Some(range.start)));
        if !goes_on {
            self.undo.push((content.to_string(), selected.clone()));
            if self.undo.len() > MAXIMUM_EDITS {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = types.then_some(range.start + text.len());
        self.deleting = deletes.then_some(range.start);
    }

    /// The text to go back to, or forward to, from `now`.
    fn step(&mut self, now: (String, Range<usize>), forward: bool) -> Option<(String, Range<usize>)> {
        let (from, to) = if forward { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let next = from.pop()?;
        to.push(now);
        (self.typing, self.deleting) = (None, None);
        Some(next)
    }
}

/// What a field tells its owner.
pub enum FieldEvent {
    /// The text changed.
    Changed,
    /// Enter in a one-line field.
    Next,
    /// Ctrl+Enter: commit.
    Submit,
    /// Backspace with nothing before the caret.
    DeleteBeforeStart,
    /// A key for the list of completions that's open.
    Key(ListKey),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKey {
    Up,
    Down,
    Accept,
    Tab,
    Close,
}

/// What a secret's characters are drawn as.
const DOT: &str = "\u{2022}";

/// How a field draws its text.
#[derive(Clone)]
pub struct FieldLook {
    pub font: gpui::Font,
    pub size: Pixels,
    pub line_height: Pixels,
    pub color: Hsla,
    pub placeholder: Hsla,
    pub caret: Hsla,
    pub selection: Hsla,
}

impl FieldLook {
    /// A plain field's text: the body size in the text face.
    pub fn body(theme: &espalier_theme::Theme) -> Self {
        use crate::style::ThemeExt;
        let d = &theme.definition;
        FieldLook {
            font: gpui::Font { family: d.fonts.text_family.into(), weight: gpui::FontWeight(crate::style::drawn_weight(theme, 400)), ..gpui::font(d.fonts.text_family) },
            size: gpui::px(13.0 * d.fonts.text_scale),
            line_height: gpui::px(18.),
            color: theme.col(d.text),
            placeholder: theme.col(d.text3),
            caret: theme.col(d.palette.accent),
            selection: theme.col(d.palette.accent.at_alpha(d.text_selection_alpha.0, d.text_selection_alpha.1)),
        }
    }
}

pub struct TextField {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    multiline: bool,
    /// The lines a multi-line field shows at least, and at most before it
    /// scrolls.
    lines: (usize, usize),
    look: FieldLook,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// The last layout: each paragraph's start and lines, and the bounds.
    layout: Vec<(usize, WrappedLine, Pixels)>,
    last_bounds: Option<Bounds<Pixels>>,
    /// The height the text took at the last layout, and how far it's
    /// scrolled.
    text_height: Pixels,
    scroll_y: Pixels,
    is_selecting: bool,
    read_only: bool,
    /// A search field, which Escape empties.
    is_search: bool,
    /// A key: drawn as dots, and never copied.
    is_secret: bool,
    /// A list of completions is open, which takes the arrows, Tab, and
    /// Escape.
    is_completing: bool,
    /// How far a one-line field is scrolled sideways.
    scroll_x: Pixels,
    edits: Edits,
}

impl EventEmitter<FieldEvent> for TextField {}

impl TextField {
    pub fn new(cx: &mut Context<Self>, placeholder: impl Into<SharedString>, multiline: bool, look: FieldLook) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            content: String::new(),
            placeholder: placeholder.into(),
            multiline,
            lines: (3, 8),
            text_height: look.line_height,
            look,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            layout: Vec::new(),
            last_bounds: None,
            scroll_y: px(0.),
            is_selecting: false,
            read_only: false,
            is_search: false,
            is_secret: false,
            is_completing: false,
            scroll_x: px(0.),
            edits: Edits::default(),
        }
    }

    /// Shows this many lines, whatever the text.
    pub fn showing_lines(mut self, lines: usize) -> Self {
        self.lines = (lines, lines);
        self
    }

    pub fn set_completing(&mut self, is_completing: bool) {
        self.is_completing = is_completing;
    }

    /// Draws dots for the text and keeps it off the clipboard.
    pub fn secret(mut self) -> Self {
        self.is_secret = true;
        self
    }

    pub fn set_secret(&mut self, is_secret: bool, cx: &mut Context<Self>) {
        self.is_secret = is_secret;
        cx.notify();
    }

    /// Where an index of the text is in what's drawn.
    fn shown_index(&self, index: usize) -> usize {
        if self.is_secret { self.content[..index].chars().count() * DOT.len() } else { index }
    }

    /// Where an index of what's drawn is in the text.
    fn index_of_shown(&self, index: usize) -> usize {
        if !self.is_secret {
            return index;
        }
        self.content.char_indices().nth(index / DOT.len()).map_or(self.content.len(), |(i, _)| i)
    }

    /// Makes Escape empty the field.
    pub fn searching(mut self) -> Self {
        self.is_search = true;
        self
    }

    fn clear(&mut self, _: &Clear, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_completing {
            cx.emit(FieldEvent::Key(ListKey::Close));
        } else if self.is_search && !self.content.is_empty() {
            self.set_text("", cx);
        } else {
            cx.propagate();
        }
    }

    pub fn set_look(&mut self, look: FieldLook, cx: &mut Context<Self>) {
        self.look = look;
        cx.notify();
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// Where the caret is, with nothing selected.
    pub fn caret(&self) -> Option<usize> {
        self.selected_range.is_empty().then_some(self.selected_range.end)
    }

    /// The window's point under the start of the character at `index`; None
    /// until the text has been laid out.
    pub fn origin_below(&self, index: usize) -> Option<Point<Pixels>> {
        let bounds = self.last_bounds?;
        let (start, line, _) = self.layout.last()?;
        if start + line.len() < self.shown_index(index) {
            return None;
        }
        let at = self.position_for_index(self.shown_index(index));
        Some(point(bounds.left() + at.x - self.scroll_x, bounds.top() + at.y - self.scroll_y + self.look.line_height))
    }

    /// Puts `text` in place of `range`, with the caret after it.
    pub fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let at = range.start + text.len();
        self.edits.remember(&self.content, &self.selected_range, &range, text);
        self.content.replace_range(range, text);
        self.selected_range = at..at;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    pub fn set_family(&mut self, family: &'static str) {
        self.look.font.family = family.into();
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.edits = Edits::default();
        self.content = text.to_string();
        self.selected_range = self.content.len()..self.content.len();
        self.marked_range = None;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        let placeholder = placeholder.into();
        if placeholder != self.placeholder {
            self.placeholder = placeholder;
            cx.notify();
        }
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if read_only != self.read_only {
            self.read_only = read_only;
            cx.notify();
        }
    }

    // MARK: Moving

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected_range.is_empty() { self.previous_boundary(self.cursor_offset()) } else { self.selected_range.start };
        self.move_to(to, window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected_range.is_empty() { self.next_boundary(self.selected_range.end) } else { self.selected_range.end };
        self.move_to(to, window, cx);
    }

    fn word_before(&self) -> usize {
        let cursor = self.cursor_offset();
        self.content.unicode_word_indices().rev().map(|(i, _)| i).find(|i| *i < cursor).unwrap_or(0)
    }

    fn word_after(&self) -> usize {
        let cursor = self.cursor_offset();
        self.content.unicode_word_indices().map(|(i, w)| i + w.len()).find(|end| *end > cursor).unwrap_or(self.content.len())
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.word_before(), window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.word_after(), window, cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.word_before(), window, cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.word_after(), window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_start(), window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_end(), window, cx);
    }

    fn start(&mut self, _: &Start, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn finish(&mut self, _: &Finish, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn delete_word(&mut self, _: &DeleteWord, window: &mut Window, cx: &mut Context<Self>) {
        if !self.read_only && self.selected_range.is_empty() {
            self.select_to(self.word_before(), window, cx);
        }
        self.backspace(&Backspace, window, cx);
    }

    fn delete_word_after(&mut self, _: &DeleteWordAfter, window: &mut Window, cx: &mut Context<Self>) {
        if !self.read_only && self.selected_range.is_empty() {
            self.select_to(self.word_after(), window, cx);
        }
        self.delete(&Delete, window, cx);
    }

    /// Goes back an edit or forward again. A field with none leaves the key
    /// to the window, whose last operation it may undo.
    fn step_edits(&mut self, forward: bool, cx: &mut Context<Self>) {
        let now = (self.content.clone(), self.selected_range.clone());
        let Some((content, selected)) = (if self.read_only { None } else { self.edits.step(now, forward) }) else { return cx.propagate() };
        self.content = content;
        self.selected_range = selected;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_completing {
            return cx.emit(FieldEvent::Key(ListKey::Up));
        }
        let to = self.vertical(self.cursor_offset(), -1.0);
        self.move_to(to, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_completing {
            return cx.emit(FieldEvent::Key(ListKey::Down));
        }
        let to = self.vertical(self.cursor_offset(), 1.0);
        self.move_to(to, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(self.cursor_offset(), -1.0), window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(self.cursor_offset(), 1.0), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx);
    }

    /// Selects all the text.
    pub fn choose_all(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_start(), window, cx);
    }

    fn line_start(&self) -> usize {
        if self.multiline { self.content[..self.cursor_offset()].rfind('\n').map_or(0, |i| i + 1) } else { 0 }
    }

    fn line_end(&self) -> usize {
        let cursor = self.cursor_offset();
        if self.multiline { self.content[cursor..].find('\n').map_or(self.content.len(), |i| cursor + i) } else { self.content.len() }
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_end(), window, cx);
    }

    // MARK: Editing

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if self.selected_range.is_empty() {
            let previous = self.previous_boundary(self.cursor_offset());
            if previous == self.cursor_offset() {
                cx.emit(FieldEvent::DeleteBeforeStart);
                return;
            }
            self.select_to(previous, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if next == self.cursor_offset() {
                return;
            }
            self.select_to(next, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_completing {
            return cx.emit(FieldEvent::Key(ListKey::Accept));
        }
        if self.multiline {
            if !self.read_only {
                self.replace_text_in_range(None, "\n", window, cx);
            }
        } else {
            cx.emit(FieldEvent::Next);
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(FieldEvent::Submit);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = text.replace("\r\n", "\n");
            let text = if self.multiline { text } else { text.replace('\n', " ") };
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.is_secret && !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_secret && !self.selected_range.is_empty() && !self.read_only {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    // MARK: The mouse

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = true;
        let index = self.index_for_position(event.position);
        if event.click_count >= 2 && self.is_secret {
            self.move_to(0, window, cx);
            self.select_to(self.content.len(), window, cx);
            return;
        }
        if event.click_count >= 2 {
            // A double click selects the word.
            let (start, end) = self
                .content
                .split_word_bound_indices()
                .map(|(i, w)| (i, i + w.len()))
                .find(|(s, e)| *s <= index && index < *e)
                .unwrap_or((index, index));
            self.move_to(start, window, cx);
            self.select_to(end, window, cx);
            return;
        }
        if event.modifiers.shift {
            self.select_to(index, window, cx);
        } else {
            self.move_to(index, window, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_position(event.position), window, cx);
        }
    }

    // MARK: Positions

    fn move_to(&mut self, offset: usize, _: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.reveal(offset);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, _: &mut Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.reveal(offset);
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).rev().find_map(|(i, _)| (i < offset).then_some(i)).unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).find_map(|(i, _)| (i > offset).then_some(i)).unwrap_or(self.content.len())
    }

    /// Where `index` is drawn, from the text's top left, unscrolled.
    fn position_for_index(&self, index: usize) -> Point<Pixels> {
        let lh = self.look.line_height;
        for (start, line, top) in &self.layout {
            let end = start + line.len();
            if index >= *start && index <= end {
                let p = line.position_for_index(index - start, lh).unwrap_or(point(px(0.), px(0.)));
                return point(p.x, p.y + *top);
            }
        }
        point(px(0.), px(0.))
    }

    /// The index nearest a point in the window.
    fn index_for_position(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds else { return 0 };
        let local = point(position.x - bounds.left() + self.scroll_x, position.y - bounds.top() + self.scroll_y);
        self.index_of_shown(self.index_for_local(local))
    }

    fn index_for_local(&self, local: Point<Pixels>) -> usize {
        let lh = self.look.line_height;
        if self.layout.is_empty() || local.y < px(0.) {
            return 0;
        }
        for (n, (start, line, top)) in self.layout.iter().enumerate() {
            let height = line.size(lh).height;
            let is_last = n + 1 == self.layout.len();
            if local.y < *top + height || is_last {
                let y = (local.y - *top).max(px(0.)).min(height - px(1.));
                let index = match line.closest_index_for_position(point(local.x.max(px(0.)), y), lh) {
                    Ok(i) | Err(i) => i,
                };
                return start + index.min(line.len());
            }
        }
        self.content.len()
    }

    /// The index a line above (-1) or below (1) `index`.
    fn vertical(&self, index: usize, direction: f32) -> usize {
        if !self.multiline {
            return if direction < 0. { 0 } else { self.content.len() };
        }
        let p = self.position_for_index(index);
        let y = p.y + self.look.line_height * (0.5 + direction);
        if y < px(0.) {
            return 0;
        }
        if y >= self.text_height {
            return self.content.len();
        }
        self.index_for_local(point(p.x, y))
    }

    /// Scrolls so `index` shows.
    fn reveal(&mut self, index: usize) {
        if !self.multiline {
            return;
        }
        let lh = self.look.line_height;
        let visible = lh * self.lines.1 as f32;
        let y = self.position_for_index(index).y;
        if y < self.scroll_y {
            self.scroll_y = y;
        } else if y + lh > self.scroll_y + visible {
            self.scroll_y = y + lh - visible;
        }
    }

    fn visible_height(&self) -> Pixels {
        let lh = self.look.line_height;
        if !self.multiline {
            return lh;
        }
        self.text_height.max(lh * self.lines.0 as f32).min(lh * self.lines.1 as f32)
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        let mut utf8 = 0;
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = self.range_from_utf16(&range);
        actual.replace(self.range_to_utf16(&range));
        Some(if self.is_secret { DOT.repeat(self.content[range].encode_utf16().count()) } else { self.content[range].to_string() })
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected_range), reversed: self.selection_reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        cx.notify();
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = self.range_from_utf16(&range);
        self.selection_reversed = false;
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let range = range.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked_range.clone()).unwrap_or(self.selected_range.clone());
        let text = if self.multiline { text.to_string() } else { text.replace('\n', " ") };
        // What an input method composed was kept as it began.
        if self.marked_range.is_none() {
            self.edits.remember(&self.content, &self.selected_range, &range, &text);
        }
        self.content = format!("{}{}{}", &self.content[..range.start], text, &self.content[range.end..]);
        let at = range.start + text.len();
        self.selected_range = at..at;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        let range = range.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked_range.clone()).unwrap_or(self.selected_range.clone());
        if self.marked_range.is_none() {
            self.edits.remember(&self.content, &self.selected_range, &range, text);
            (self.edits.typing, self.edits.deleting) = (None, None);
        }
        self.content = format!("{}{}{}", &self.content[..range.start], text, &self.content[range.end..]);
        self.marked_range = (!text.is_empty()).then(|| range.start..range.start + text.len());
        let start16 = self.offset_to_utf16(range.start);
        let length16 = text.encode_utf16().count();
        self.selected_range = selected
            .map(|s| self.range_from_utf16(&(start16 + s.start.min(length16)..start16 + s.end.min(length16))))
            .unwrap_or_else(|| range.start + text.len()..range.start + text.len());
        self.selection_reversed = false;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(&mut self, range: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range);
        let start = self.position_for_index(self.shown_index(range.start));
        let end = self.position_for_index(self.shown_index(range.end));
        let top = bounds.top() - self.scroll_y;
        Some(Bounds::from_corners(
            point(bounds.left() + start.x - self.scroll_x, top + start.y),
            point(bounds.left() + end.x - self.scroll_x, top + end.y + self.look.line_height),
        ))
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.offset_to_utf16(self.index_for_position(point)))
    }
}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("TextField")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::clear))
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.step_edits(false, cx)))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.step_edits(true, cx)))
            .on_action(cx.listener(Self::delete_word))
            .on_action(cx.listener(Self::delete_word_after))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::start))
            .on_action(cx.listener(Self::finish))
            .on_action(cx.listener(|this, _: &FocusNext, window, cx| {
                if this.is_completing {
                    cx.emit(FieldEvent::Key(ListKey::Tab));
                } else {
                    window.focus_next(cx);
                }
            }))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .child(TextElement { field: cx.entity() })
    }
}

/// Draws a field's text, selection, and caret, and takes its input.
struct TextElement {
    field: Entity<TextField>,
}

struct Prepaint {
    /// Each paragraph's start, lines, and top; moved into the field once
    /// painted, unless they're the placeholder's.
    lines: Vec<(usize, WrappedLine, Pixels)>,
    is_placeholder: bool,
    quads: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let field = self.field.read(cx);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = field.visible_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        let field = self.field.read(cx);
        let look = field.look.clone();
        let lh = look.line_height;
        let (text, color) = if field.content.is_empty() {
            (field.placeholder.to_string(), look.placeholder)
        } else if field.is_secret {
            (DOT.repeat(field.content.chars().count()), look.color)
        } else {
            (field.content.clone(), look.color)
        };
        let marked = if field.content.is_empty() || field.is_secret { None } else { field.marked_range.clone() };
        let wrap = field.multiline.then_some(bounds.size.width);
        // Each paragraph shaped on its own, wrapped to the field's width.
        let mut layout = Vec::new();
        let mut top = px(0.);
        let mut start = 0;
        for paragraph in text.split('\n') {
            let end = start + paragraph.len();
            let run = |len: usize, underline: bool| TextRun {
                len,
                font: look.font.clone(),
                color,
                background_color: None,
                underline: underline.then_some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }),
                strikethrough: None,
            };
            let runs: Vec<TextRun> = match &marked {
                Some(m) if m.start < end && m.end > start => {
                    let (a, b) = (m.start.max(start) - start, m.end.min(end) - start);
                    [run(a, false), run(b - a, true), run(paragraph.len() - b, false)].into_iter().filter(|r| r.len > 0).collect()
                }
                _ => vec![run(paragraph.len(), false)],
            };
            let shaped = window
                .text_system()
                .shape_text(SharedString::from(paragraph.to_string()), look.size, &runs, wrap, None)
                .ok()
                .and_then(|mut lines| lines.pop());
            if let Some(line) = shaped {
                let height = line.size(lh).height;
                layout.push((start, line, top));
                top += height;
            }
            start = end + 1;
        }
        let text_height = top.max(lh);
        let is_placeholder = field.content.is_empty();
        let selected = field.shown_index(field.selected_range.start)..field.shown_index(field.selected_range.end);
        let cursor = field.shown_index(field.cursor_offset());
        let (selection_color, caret_color) = (look.selection, look.caret);
        let field_layout = layout;
        let scroll = field.scroll_y;

        // Positions use the layout just made.
        let position = |index: usize| -> Point<Pixels> {
            if is_placeholder {
                return point(px(0.), px(0.));
            }
            for (start, line, top) in &field_layout {
                if index >= *start && index <= start + line.len() {
                    let p = line.position_for_index(index - start, lh).unwrap_or(point(px(0.), px(0.)));
                    return point(p.x, p.y + *top);
                }
            }
            point(px(0.), px(0.))
        };
        // A one-line field scrolls sideways to keep the caret in sight.
        let mut scroll_x = px(0.);
        if !field.multiline && !is_placeholder && field.focus_handle.is_focused(window) {
            let caret_x = position(cursor).x;
            let width = field_layout.first().map_or(px(0.), |(_, line, _)| line.size(lh).width);
            let room = (bounds.size.width - px(2.)).max(px(0.));
            scroll_x = field.scroll_x.min((width - room).max(px(0.))).max(caret_x - room).min(caret_x);
        }
        let origin = point(bounds.left() - scroll_x, bounds.top() - scroll);
        let mut quads = Vec::new();
        let mut caret = None;
        if selected.is_empty() {
            let p = position(cursor);
            caret = Some(fill(Bounds::new(point(origin.x + p.x, origin.y + p.y + px(2.)), size(px(1.5), lh - px(4.))), caret_color));
        } else {
            let (a, b) = (position(selected.start), position(selected.end));
            if a.y == b.y {
                quads.push(fill(Bounds::from_corners(point(origin.x + a.x, origin.y + a.y), point(origin.x + b.x, origin.y + a.y + lh)), selection_color));
            } else {
                let right = bounds.right();
                quads.push(fill(Bounds::from_corners(point(origin.x + a.x, origin.y + a.y), point(right, origin.y + a.y + lh)), selection_color));
                if b.y > a.y + lh {
                    quads.push(fill(Bounds::from_corners(point(origin.x, origin.y + a.y + lh), point(right, origin.y + b.y)), selection_color));
                }
                quads.push(fill(Bounds::from_corners(point(origin.x, origin.y + b.y), point(origin.x + b.x, origin.y + b.y + lh)), selection_color));
            }
        }
        self.field.update(cx, |field, _| {
            field.text_height = text_height;
            field.last_bounds = Some(bounds);
            field.scroll_x = scroll_x;
        });
        Prepaint { lines: field_layout, is_placeholder, quads, caret }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let field = self.field.read(cx);
        let focus = field.focus_handle.clone();
        let lh = field.look.line_height;
        let (scroll_x, scroll) = (field.scroll_x, field.scroll_y);
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.field.clone()), cx);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for quad in prepaint.quads.drain(..) {
                window.paint_quad(quad);
            }
            for (_, line, top) in &prepaint.lines {
                let _ = line.paint(point(bounds.left() - scroll_x, bounds.top() + *top - scroll), lh, gpui::TextAlign::Left, Some(bounds), window, cx);
            }
            if focus.is_focused(window) {
                if let Some(caret) = prepaint.caret.take() {
                    window.paint_quad(caret);
                }
            }
        });
        let lines = std::mem::take(&mut prepaint.lines);
        let is_placeholder = prepaint.is_placeholder;
        self.field.update(cx, |field, _| field.layout = if is_placeholder { Vec::new() } else { lines });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(edits: &mut Edits, content: &mut String, range: Range<usize>, text: &str) {
        let at = content.len()..content.len();
        edits.remember(content, &at, &range, text);
        content.replace_range(range, text);
    }

    #[test]
    fn a_word_or_a_run_of_deletions_is_undone_at_once() {
        let (mut edits, mut content) = (Edits::default(), String::new());
        for letter in "tide é".graphemes(true) {
            let end = content.len();
            typed(&mut edits, &mut content, end..end, letter);
        }
        typed(&mut edits, &mut content, 5..7, "");
        typed(&mut edits, &mut content, 4..5, "");
        let mut back = Vec::new();
        while let Some((text, _)) = edits.step((content.clone(), 0..0), false) {
            content = text.clone();
            back.push(text);
        }
        assert_eq!(back, ["tide é", "tide", ""]);
        while let Some((text, _)) = edits.step((content.clone(), 0..0), true) {
            content = text;
        }
        assert_eq!(content, "tide");
    }

    #[test]
    fn an_edit_after_undoing_drops_what_was_undone() {
        let (mut edits, mut content) = (Edits::default(), String::new());
        typed(&mut edits, &mut content, 0..0, "pasted text");
        content = edits.step((content.clone(), 0..0), false).unwrap().0;
        assert_eq!(content, "");
        typed(&mut edits, &mut content, 0..0, "a");
        assert_eq!(edits.step((content, 0..0), true), None);
    }
}
