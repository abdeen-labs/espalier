// A pull request's description: its Markdown as blocks (MarkdownDocument,
// MarkdownView). Links open in the browser; images show as links, and raw
// HTML is left out.

use std::sync::atomic::Ordering::Relaxed;

use std::ops::Range;

use gpui::{div, prelude::*, px, Div, FontStyle, FontWeight, HighlightStyle, InteractiveText, StrikethroughStyle, StyledText};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::icons::{icon, Icon};
use crate::style::{mono, sans, ThemeExt};
use espalier_theme::{text_style, Theme};

/// A run of text drawn one way.
#[derive(Clone, Debug, Default, PartialEq)]
struct Span {
    range: Range<usize>,
    bold: bool,
    italic: bool,
    struck: bool,
    code: bool,
    link: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Text {
    text: String,
    spans: Vec<Span>,
}

#[derive(Clone, Debug, PartialEq)]
enum Marker {
    Bullet,
    Number(u64),
    Task(bool),
}

#[derive(Clone, Debug, PartialEq)]
enum Content {
    Text(Text, Option<u8>),
    Item(Marker, Text),
    Code(String),
    Row(Vec<Text>, bool),
    Rule,
}

#[derive(Clone, Debug, PartialEq)]
struct Block {
    content: Content,
    quotes: usize,
    indent: usize,
}

#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    text: Text,
    style: Span,
    heading: Option<u8>,
    quotes: usize,
    /// The open lists' next numbers; None for a bulleted one.
    lists: Vec<Option<u64>>,
    marker: Option<Marker>,
    code: Option<String>,
    cells: Vec<Text>,
}

impl Reader {
    fn push(&mut self, text: &str) {
        let start = self.text.text.len();
        self.text.text.push_str(text);
        self.text.spans.push(Span { range: start..self.text.text.len(), ..self.style.clone() });
    }

    fn block(&mut self, content: Content) {
        // An item's marker is outside its text's indent.
        let indent = self.lists.len().saturating_sub(1) + usize::from(!self.lists.is_empty() && !matches!(content, Content::Item(..)));
        self.blocks.push(Block { content, quotes: self.quotes, indent });
    }

    /// Ends the block being read, an item's first with its marker.
    fn finish(&mut self) {
        let text = std::mem::take(&mut self.text);
        if text.text.trim().is_empty() {
            return;
        }
        match self.marker.take() {
            Some(marker) => self.block(Content::Item(marker, text)),
            None => {
                let heading = self.heading;
                self.block(Content::Text(text, heading));
            }
        }
    }

    fn read(mut self, source: &str) -> Vec<Block> {
        let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
        for event in Parser::new_ext(source, options) {
            match event {
                Event::Start(tag) => match tag {
                    Tag::Heading { level, .. } => {
                        self.heading = Some(match level {
                            HeadingLevel::H1 => 1,
                            HeadingLevel::H2 => 2,
                            _ => 3,
                        });
                    }
                    Tag::BlockQuote(_) => {
                        self.finish();
                        self.quotes += 1;
                    }
                    Tag::CodeBlock(_) => {
                        self.finish();
                        self.code = Some(String::new());
                    }
                    Tag::List(start) => {
                        self.finish();
                        self.lists.push(start);
                    }
                    Tag::Item => {
                        self.marker = Some(match self.lists.last_mut() {
                            Some(Some(next)) => {
                                *next += 1;
                                Marker::Number(*next - 1)
                            }
                            _ => Marker::Bullet,
                        });
                    }
                    Tag::Strong => self.style.bold = true,
                    Tag::Emphasis => self.style.italic = true,
                    Tag::Strikethrough => self.style.struck = true,
                    Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => self.style.link = web_link(&dest_url),
                    _ => {}
                },
                Event::End(tag) => match tag {
                    TagEnd::Paragraph | TagEnd::Item => {
                        self.finish();
                        if tag == TagEnd::Item {
                            self.marker = None;
                        }
                    }
                    TagEnd::Heading(_) => {
                        self.finish();
                        self.heading = None;
                    }
                    TagEnd::BlockQuote(_) => {
                        self.finish();
                        self.quotes -= 1;
                    }
                    TagEnd::CodeBlock => {
                        let code = self.code.take().unwrap_or_default();
                        self.block(Content::Code(code.trim_end().to_string()));
                    }
                    TagEnd::List(_) => {
                        self.lists.pop();
                    }
                    TagEnd::TableCell => {
                        let cell = std::mem::take(&mut self.text);
                        self.cells.push(cell);
                    }
                    TagEnd::TableHead | TagEnd::TableRow => {
                        let cells = std::mem::take(&mut self.cells);
                        self.block(Content::Row(cells, tag == TagEnd::TableHead));
                    }
                    TagEnd::Strong => self.style.bold = false,
                    TagEnd::Emphasis => self.style.italic = false,
                    TagEnd::Strikethrough => self.style.struck = false,
                    TagEnd::Link | TagEnd::Image => self.style.link = None,
                    _ => {}
                },
                Event::Text(text) => match &mut self.code {
                    Some(code) => code.push_str(&text),
                    None => self.push(&text),
                },
                Event::Code(text) => {
                    self.style.code = true;
                    self.push(&text);
                    self.style.code = false;
                }
                // GitHub breaks lines where the description does.
                Event::SoftBreak | Event::HardBreak => self.push("\n"),
                Event::Rule => self.block(Content::Rule),
                Event::TaskListMarker(done) => self.marker = Some(Marker::Task(done)),
                _ => {}
            }
        }
        self.finish();
        self.blocks
    }
}

/// A link the browser may open: one on the web, or a mail address.
fn web_link(url: &str) -> Option<String> {
    let lower = url.trim().to_lowercase();
    ["https://", "http://", "mailto:"].iter().any(|s| lower.starts_with(s)).then(|| url.trim().to_string())
}

/// Settings ▸ Appearance ▸ Underline links.
pub static UNDERLINES_LINKS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn link_style(color: gpui::Hsla) -> HighlightStyle {
    let underline = UNDERLINES_LINKS.load(Relaxed).then(|| gpui::UnderlineStyle { thickness: px(1.), ..Default::default() });
    HighlightStyle { color: Some(color), underline, ..Default::default() }
}

fn text(t: &Theme, id: String, text: &Text) -> impl IntoElement {
    let accent = t.col(t.definition.palette.accent);
    let field = t.col(t.definition.field);
    let mut links = Vec::new();
    let mut urls = Vec::new();
    let mut highlights = Vec::new();
    for span in &text.spans {
        if let Some(url) = &span.link {
            links.push(span.range.clone());
            urls.push(url.clone());
        }
        let style = HighlightStyle {
            color: span.link.is_some().then_some(accent),
            font_weight: span.bold.then_some(FontWeight(700.)),
            font_style: span.italic.then_some(FontStyle::Italic),
            background_color: span.code.then_some(field),
            underline: span.link.as_ref().and(link_style(accent).underline),
            strikethrough: span.struck.then(|| StrikethroughStyle { thickness: px(1.), color: None }),
            ..Default::default()
        };
        if style != HighlightStyle::default() {
            highlights.push((span.range.clone(), style));
        }
    }
    let styled = StyledText::new(text.text.clone()).with_highlights(highlights);
    InteractiveText::new(gpui::SharedString::from(id), styled).on_click(links, move |ix, _, cx| cx.open_url(&urls[ix]))
}

/// The document's blocks, 8 apart.
pub fn document(t: &Theme, source: &str) -> Div {
    let d = &t.definition;
    let mut column = div().w_full().min_w_0().flex().flex_col().gap(px(8.));
    for (ix, block) in Reader::default().read(source).into_iter().enumerate() {
        let id = |part: usize| format!("markdown-{ix}-{part}");
        let content = match &block.content {
            Content::Text(body, level) => {
                let (size, weight) = match level {
                    None => (text_style::BODY, 400),
                    Some(1) => (15., 600),
                    Some(2) => (13., 700),
                    Some(_) => (12., 600),
                };
                sans(div(), t, size, weight).child(text(t, id(0), body))
            }
            Content::Item(marker, body) => {
                let mark = sans(div(), t, text_style::BODY, 400).min_w(px(16.)).flex_shrink_0().flex().justify_end().text_color(t.col(d.text2));
                let mark = match marker {
                    Marker::Bullet => mark.child("•"),
                    Marker::Number(n) => mark.child(format!("{n}.")),
                    Marker::Task(done) => mark.pt(px(3.)).child(icon(if *done { Icon::TaskDone } else { Icon::Maximize }, 12., t.col(d.text2))),
                };
                div().flex().gap(px(6.)).child(mark).child(sans(div().flex_1().min_w_0(), t, text_style::BODY, 400).child(text(t, id(0), body)))
            }
            Content::Code(code) => div().child(
                mono(div(), t, 12., 400).id(gpui::SharedString::from(id(0))).overflow_x_scroll().p(px(8.)).rounded(px(6.)).bg(t.col(d.field)).whitespace_nowrap().child(code.clone()),
            ),
            Content::Row(cells, is_header) => div()
                .flex()
                .gap(px(12.))
                .px(px(8.))
                .when(*is_header, |r| r.pb(px(4.)).border_b_1().border_color(t.col(d.line)))
                .children(cells.iter().enumerate().map(|(c, cell)| {
                    sans(div().flex_1().min_w_0(), t, text_style::BODY, if *is_header { 600 } else { 400 }).child(text(t, id(c), cell))
                })),
            Content::Rule => div().my(px(4.)).h(px(1.)).bg(t.col(d.line)),
        };
        column = column.child(
            div()
                .pl(px(block.indent as f32 * 16.))
                .flex()
                .gap(px(8.))
                .children((0..block.quotes).map(|_| div().w(px(3.)).flex_shrink_0().rounded(px(1.5)).bg(t.col(d.line2))))
                .child(content.flex_1().min_w_0().when(block.quotes > 0, |c| c.text_color(t.col(d.text2)))),
        );
    }
    column
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_lists_tasks_and_quotes_keep_their_place() {
        let blocks = Reader::default().read("1. one\n   - [x] done\n   - plain\n2. two\n\n> quoted\n\n```\nlet a;\n```\n");
        let seen: Vec<(usize, usize, String)> = blocks
            .iter()
            .map(|b| {
                let text = match &b.content {
                    Content::Item(Marker::Number(n), t) => format!("{n}. {}", t.text),
                    Content::Item(Marker::Task(done), t) => format!("[{done}] {}", t.text),
                    Content::Item(Marker::Bullet, t) => format!("- {}", t.text),
                    Content::Text(t, _) => t.text.clone(),
                    Content::Code(c) => format!("code {c}"),
                    other => format!("{other:?}"),
                };
                (b.quotes, b.indent, text)
            })
            .collect();
        let expected = [(0, 0, "1. one"), (0, 1, "[true] done"), (0, 1, "- plain"), (0, 0, "2. two"), (1, 0, "quoted"), (0, 0, "code let a;")];
        assert_eq!(seen, expected.map(|(q, i, t)| (q, i, t.to_string())));
    }

    #[test]
    fn only_web_links_open() {
        let blocks = Reader::default().read("[a](https://x.example) [b](file:///C:/x.exe) [c](ms-settings:about)");
        let Content::Text(text, _) = &blocks[0].content else { panic!() };
        assert_eq!(text.spans.iter().filter_map(|s| s.link.clone()).collect::<Vec<_>>(), ["https://x.example"]);
    }
}
