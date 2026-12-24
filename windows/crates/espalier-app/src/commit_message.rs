// A commit's message as its header shows it (RichText.swift,
// CommitHeader.swift): emoji for shortcodes, links to URLs and, in GitHub
// repositories, to issues and people, and the description two lines until
// it's expanded. Also Commit Info (CommitInspector.swift), what the header
// doesn't show, in a column at the window's end.

use crate::motion::Washed;
use espalier_core::rich_text::{emojified, tokenize, Repository, Token};
use espalier_git::Commit;
use espalier_theme::metrics;
use gpui::{div, prelude::*, px, AnyElement, Context, Div, InteractiveText, SharedString, StyledText};

use crate::formatting;
use crate::icons::{icon, Icon};
use crate::repo::RepoSnapshot;
use crate::style::{card_shadow, mono, sans, ThemeExt};
use crate::tooltip::tooltip;
use crate::views::{Capsule, MainWindow, Place};

const BODY_LINE: f32 = 18.;

impl MainWindow {
    /// Where a commit's issue numbers and mentions link: the repository a
    /// fork contributes to, or the repository itself.
    fn references(&self) -> Option<Repository> {
        let link = self.github.link.as_ref()?;
        let web = link.target_web.trim_end_matches('/').to_string();
        // The server's page, without the repository's owner and name.
        let profiles = web.rsplitn(3, '/').nth(2)?.to_string();
        Some(Repository { web, profiles })
    }

    /// `message` with its emoji and links.
    pub(crate) fn rich_text(&self, id: &'static str, message: &str) -> AnyElement {
        let mut text = String::new();
        let (mut ranges, mut urls) = (Vec::new(), Vec::new());
        for token in tokenize(message, self.references().as_ref()) {
            match token {
                Token::Text(piece) | Token::Emoji(_, Some(piece)) | Token::Emoji(piece, None) => text.push_str(&piece),
                Token::Link { text: shown, url } => {
                    ranges.push(text.len()..text.len() + shown.len());
                    text.push_str(&shown);
                    urls.push(url);
                }
            }
        }
        if urls.is_empty() {
            return SharedString::from(text).into_any_element();
        }
        let style = crate::markdown::link_style(self.theme.col(self.theme.definition.link));
        let styled = StyledText::new(text).with_highlights(ranges.iter().map(|r| (r.clone(), style)));
        InteractiveText::new(id, styled).on_click(ranges, move |ix, _, cx| cx.open_url(&urls[ix])).into_any_element()
    }

    /// How many lines `text` wraps to at `width`, counting to three.
    fn wrapped_lines(&self, text: &str, width: f32, cx: &gpui::App) -> usize {
        let t = &self.theme;
        let fonts = t.definition.fonts;
        let font = gpui::Font { weight: gpui::FontWeight(crate::style::drawn_weight(t, 400)), ..gpui::font(fonts.text_family) };
        let mut wrapper = cx.text_system().line_wrapper(font, px(12. * fonts.text_scale));
        let mut lines = 0;
        for line in text.lines() {
            lines += 1 + wrapper.wrap_line(&[gpui::LineFragment::text(line)], px(width), Default::default()).take(2).count();
            if lines > 2 {
                break;
            }
        }
        lines
    }

    /// The description: two lines, with a chevron that shows the rest.
    pub(crate) fn commit_body(&self, body: &str, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let is_card = !d.is_frost();
        let side = if is_card { 20. } else { 16. };
        let measured = self.body_width.clone();
        let is_expanded = self.repo.body_expanded;
        let is_long = self.wrapped_lines(body, self.body_width.get(), cx) > 2;
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .items_start()
            .gap(px(8.))
            .child(
                gpui::canvas(move |bounds, _, _| measured.set(f32::from(bounds.size.width) - side - 8.), |_, _, _, _| {}).absolute().inset_0(),
            )
            .child(
                sans(div().id("commit-body").flex_1().min_w_0(), t, 12., 400)
                    .line_height(px(BODY_LINE))
                    .text_color(t.col(d.text2))
                    .map(|text| if is_expanded { text.max_h(px(self.window_height * 0.4)).overflow_y_scroll() } else { text.max_h(px(2. * BODY_LINE)).overflow_hidden() })
                    .child(self.rich_text("commit-body-text", body)),
            )
            .children((is_long || is_expanded).then(|| {
                div()
                    .id("expand-body")
                    .flex_shrink_0()
                    .size(px(side))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer().dims()
                    .when(is_card, |b| b.bg(t.col(d.field)))
                    .tooltip(tooltip(t, if is_expanded { "Collapse" } else { "Expand" }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.repo.body_expanded = !this.repo.body_expanded;
                        cx.notify();
                    }))
                    .child(icon(if is_expanded { Icon::ChevronUp } else { Icon::ChevronDown }, 10., t.col(if is_card { d.text2 } else { d.text3 })))
            }))
    }

    /// The tags at a commit, a detached HEAD's first.
    pub(crate) fn header_tags(&self, c: &Commit) -> Vec<Div> {
        let detached = self
            .repo
            .snapshot
            .as_ref()
            .is_ok_and(|s| s.status.current_branch.is_none() && s.status.current_tip.as_deref() == Some(&c.sha));
        let head = detached.then(|| self.tag_shape(Some(Icon::DetachedHead), "HEAD", self.theme.col(self.theme.definition.field), self.theme.col(self.theme.definition.text2)));
        head.into_iter().chain(c.tags.iter().map(|tag| self.capsule(&Capsule::Tag(tag.clone())))).collect()
    }

    // MARK: Commit Info

    pub(crate) fn place_shows_commits(&self) -> bool {
        matches!(self.repo.place, Place::History | Place::Branch(_) | Place::Tag(_))
    }

    pub(crate) fn commit_info(&self, s: &RepoSnapshot, cx: &mut Context<Self>) -> Option<Div> {
        if !self.shows_commit_info || !self.place_shows_commits() {
            return None;
        }
        let t = &self.theme;
        let pane = self.card().w(px(metrics::columns::INSPECTOR.ideal)).flex_shrink_0().h_full();
        if self.repo.chosen_commits.len() > 1 {
            let note = format!("{} commits selected", crate::formatting::count(self.repo.chosen_commits.len()));
            return Some(pane.items_center().justify_center().child(sans(div(), t, 12., 400).text_color(t.col(t.definition.text3)).child(note)));
        }
        let Some(c) = self.selected_commit_in(s) else {
            let note = if s.status.files.is_empty() || self.repo.selected_commit.is_some() { "No commit selected" } else { "Uncommitted changes have no commit info" };
            return Some(pane.items_center().justify_center().child(sans(div(), t, 12., 400).text_color(t.col(t.definition.text3)).child(note)));
        };
        Some(pane.child(
            div()
                .id("commit-info")
                .size_full()
                .overflow_y_scroll()
                .child(if t.definition.is_frost() { self.info_rows(c, s, cx) } else { self.info_cards(c, s, cx) }),
        ))
    }

    fn info_cards(&self, c: &Commit, s: &RepoSnapshot, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let card = |heading: String, content: Vec<AnyElement>| {
            div()
                .w_full()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(d.radii.card))
                .bg(t.col(d.quiet))
                .shadow(card_shadow(t))
                .child(sans(div(), t, 11., 700).text_color(t.col(d.text3)).child(heading))
                .children(content)
        };
        let fact = |label: String, value: Vec<AnyElement>| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(sans(div(), t, 12., 600).text_color(t.col(d.text)).child(label))
                .children(value)
                .into_any_element()
        };
        let info = Info::of(c);
        let mut committed = vec![self.info_text(formatting::full(c.committer.seconds), true)];
        committed.extend(info.committer.as_ref().map(|(name, email)| {
            self.info_text(if email.is_empty() { format!("by {name}") } else { format!("by {name} <{email}>") }, true)
        }));
        let mut authored = vec![self.info_text(formatting::full(c.author.seconds), true)];
        authored.extend((!c.author.email.is_empty()).then(|| self.info_text(c.author.email.clone(), true)));
        let mut cards = vec![card("Dates".into(), vec![fact("Authored".into(), authored), fact("Committed".into(), committed)])];
        if !c.parent_shas.is_empty() {
            cards.push(card(plural(c.parent_shas.len(), "Parent", "Parents"), self.parent_links(c, s, cx)));
        }
        let branches = self.branch_capsules(c, s);
        if !branches.is_empty() {
            let title = plural(branches.len(), "Branch", "Branches");
            cards.push(card(title, vec![div().flex().flex_wrap().gap(px(4.)).children(branches).into_any_element()]));
        }
        if !info.co_authors.is_empty() {
            cards.push(card("Co-Authors".into(), info.co_authors.iter().map(|(name, email)| self.info_text(format!("{name} <{email}>"), false)).collect()));
        }
        if !info.trailers.is_empty() {
            let facts = info.trailers.iter().map(|(token, value)| fact(token.clone(), vec![self.info_text(value.clone(), true)])).collect();
            cards.push(card("Trailers".into(), facts));
        }
        div().p(px(12.)).flex().flex_col().gap(px(10.)).children(cards)
    }

    fn info_rows(&self, c: &Commit, s: &RepoSnapshot, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let info = Info::of(c);
        let mut rows: Vec<(String, Vec<AnyElement>)> = Vec::new();
        let mut authored = vec![self.info_text(formatting::full(c.author.seconds), false)];
        authored.extend((!c.author.email.is_empty()).then(|| self.info_text(c.author.email.clone(), true)));
        rows.push(("Authored".into(), authored));
        let mut committed = vec![self.info_text(formatting::full(c.committer.seconds), false)];
        if let Some((name, email)) = &info.committer {
            committed.push(self.info_text(format!("by {name}"), true));
            committed.extend((!email.is_empty()).then(|| self.info_text(email.clone(), true)));
        }
        rows.push(("Committed".into(), committed));
        if !c.parent_shas.is_empty() {
            rows.push((plural(c.parent_shas.len(), "Parent", "Parents"), self.parent_links(c, s, cx)));
        }
        let branches = self.branch_capsules(c, s);
        if !branches.is_empty() {
            let title = plural(branches.len(), "Branch", "Branches");
            rows.push((title, branches.into_iter().map(|b| div().flex().child(b).into_any_element()).collect()));
        }
        let person = |name: &str, email: &str| [self.info_text(name.into(), false), self.info_text(email.into(), true)];
        if !info.co_authors.is_empty() {
            rows.push(("Co-Authors".into(), info.co_authors.iter().flat_map(|(name, email)| person(name, email)).collect()));
        }
        for (token, value) in &info.trailers {
            let value = match name_and_email(value) {
                Some((name, email)) => person(name, email).into(),
                None => vec![self.info_text(value.clone(), false)],
            };
            rows.push((token.clone(), value));
        }
        div().px(px(16.)).py(px(4.)).flex().flex_col().children(rows.into_iter().enumerate().map(|(ix, (label, value))| {
            div()
                .w_full()
                .py(px(8.))
                .flex()
                .items_start()
                .gap(px(12.))
                .when(ix > 0, |row| row.border_t_1().border_color(t.col(d.line)))
                .child(sans(div().w(px(88.)).flex_shrink_0(), t, 12., 400).text_color(t.col(d.text3)).child(label))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).children(value))
        }))
    }

    /// A value on one line; the whole of it is its tooltip.
    fn info_text(&self, text: String, is_secondary: bool) -> AnyElement {
        let t = &self.theme;
        let d = &t.definition;
        sans(div(), t, 12., 400)
            .id(SharedString::from(format!("info-{text}")))
            .w_full()
            .min_w_0()
            .truncate()
            .text_color(t.col(if is_secondary { d.text2 } else { d.text }))
            .tooltip(tooltip(t, text.clone()))
            .child(text)
            .into_any_element()
    }

    /// The commit's parents, each a link that selects it.
    fn parent_links(&self, c: &Commit, s: &RepoSnapshot, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = &self.theme;
        let d = &t.definition;
        c.parent_shas
            .iter()
            .map(|sha| {
                let listed = self.listed_commits(s).iter().position(|c| c.sha == *sha);
                let summary = listed.and_then(|ix| self.listed_commits(s).get(ix)).map(|p| if p.summary.is_empty() { "Empty commit message".into() } else { emojified(&p.summary) });
                let short = sha.get(..7).unwrap_or(sha).to_string();
                div()
                    .id(SharedString::from(format!("parent-{sha}")))
                    .w_full()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(mono(div().flex_shrink_0(), t, 11., 500).text_color(t.col(d.link)).child(short.clone()))
                    .children(summary.map(|summary| sans(div().flex_1().min_w_0().truncate(), t, 12., 400).text_color(t.col(d.text2)).child(summary)))
                    .when_some(listed, |row, ix| {
                        row.cursor_pointer().dims().tooltip(tooltip(t, format!("Select {short}"))).on_click(cx.listener(move |this, _, _, cx| this.go_to_commit(ix, cx)))
                    })
                    .into_any_element()
            })
            .collect()
    }

    fn branch_capsules(&self, c: &Commit, s: &RepoSnapshot) -> Vec<Div> {
        s.refs.get(&c.sha).into_iter().flatten().map(|r| self.capsule(&Capsule::Ref(r.clone()))).collect()
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 { one } else { many }.to_string()
}

/// "Name <email>" in two.
fn name_and_email(text: &str) -> Option<(&str, &str)> {
    let (name, email) = text.strip_suffix('>')?.rsplit_once('<')?;
    let name = name.trim();
    (!name.is_empty() && !email.is_empty()).then_some((name, email))
}

/// What Commit Info works out from a commit.
struct Info {
    /// Who committed it, when it isn't the author.
    committer: Option<(String, String)>,
    co_authors: Vec<(String, String)>,
    /// The other trailers.
    trailers: Vec<(String, String)>,
}

impl Info {
    fn of(c: &Commit) -> Self {
        let is_own = c.author.name == c.committer.name && c.author.email == c.committer.email;
        let is_co_author = |token: &str| token.eq_ignore_ascii_case("co-authored-by");
        Self {
            committer: (!is_own).then(|| (c.committer.name.clone(), c.committer.email.clone())),
            co_authors: c
                .trailers
                .iter()
                .filter(|t| is_co_author(&t.token))
                .filter_map(|t| name_and_email(&t.value))
                .map(|(name, email)| (name.to_string(), email.to_string()))
                .collect(),
            trailers: c.trailers.iter().filter(|t| !is_co_author(&t.token)).map(|t| (t.token.clone(), t.value.clone())).collect(),
        }
    }
}
