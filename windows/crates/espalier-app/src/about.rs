// About Espalier and its Acknowledgements (AboutWindow.swift,
// AcknowledgementsView.swift, BrandMark.swift), each a window of its own.

use crate::motion::Washed;
use std::sync::{Arc, LazyLock};

use espalier_theme::{metrics, text_style, Appearance, Theme};
use gpui::{div, prelude::*, px, size, Bounds, Context, Entity, FocusHandle, Image, ImageFormat, KeyDownEvent, ScrollHandle, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowOptions};

use crate::icons::{icon, Icon};
use crate::style::{mono, sans, ThemeExt};
use crate::views::MainWindow;

const ABOUT_WIDTH: f32 = 360.;
const ABOUT_HEIGHT: f32 = 372.;
const MARK_SIZE: f32 = 112.;
const BAND_HEIGHT: f32 = 96.;
/// How far the mark hangs below its band, as a fraction of its size.
pub(crate) const DROP: f32 = 0.36;
const NAME_SIZE: f32 = 38.;
const LIST_WIDTH: f32 = 220.;
const TITLE_BAR: f32 = 36.;

/// The mark over its trellis band, drawn as the app's icon draws it.
/// Its stem has the text's color; `radius` rounds the band's top.
pub(crate) fn hero(t: &Theme, width: f32, band: f32, mark: f32, radius: f32) -> Vec<u8> {
    let is_dark = t.appearance == Appearance::Dark;
    let color = gpui::Rgba::from(t.col(t.definition.text));
    let stem = format!("#{:02x}{:02x}{:02x}", (color.r * 255.) as u8, (color.g * 255.) as u8, (color.b * 255.) as u8);
    let [top, bottom, lattice, leaf, crease] = if is_dark { ["3D2C23", "33241C", "47322A", "7FD49A", "D9573A"] } else { ["FFEEDD", "FFDFC8", "FFDBC2", "3FA35B", "E8603F"] };
    let height = band + mark * DROP;
    let mut laths = String::new();
    let mut x = -band;
    while x < width + band {
        laths.push_str(&format!("M{x} 0L{} {band}M{x} 0L{} {band}", x + band, x - band));
        x += 52.;
    }
    let (left, up, unit) = ((width - mark) / 2., height - mark, mark / 120.);
    let body = "M2-36C16-46 47-34 47 2C47 30 26 48 0 48C-26 48-47 30-47 2C-47-34-12-46 2-36Z";
    // Twice the size shown, for screens at 200%.
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {width} {height}"><defs>
<linearGradient id="w" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#{top}"/><stop offset="1" stop-color="#{bottom}"/></linearGradient>
<linearGradient id="p" gradientUnits="userSpaceOnUse" x1="-32.9" y1="-37.5" x2="32.9" y2="43.5"><stop stop-color="#FFC98F"/><stop offset=".55" stop-color="#FF9F6B"/><stop offset="1" stop-color="#FF7F5C"/></linearGradient>
<radialGradient id="b" gradientUnits="userSpaceOnUse" cx="20.7" cy="19.2" r="47"><stop stop-color="#FF5E7A" stop-opacity=".75"/><stop offset="1" stop-color="#FF5E7A" stop-opacity="0"/></radialGradient>
<clipPath id="c"><path d="M0 {band}V{radius}A{radius} {radius} 0 0 1 {radius} 0H{}A{radius} {radius} 0 0 1 {width} {radius}V{band}Z"/></clipPath></defs>
<g clip-path="url(#c)"><rect width="{width}" height="{band}" fill="url(#w)"/><path d="{laths}" stroke="#{lattice}" stroke-width="4" fill="none"/></g>
<g transform="translate({left} {up}) scale({unit}) translate(60 66)" fill="none" stroke-linecap="round">
<path d="M2-38C2-46 5-51 11-54" stroke="{stem}" stroke-width="8"/>
<path d="M0 0C0-12 9-20 22-20C22-8 13 0 0 0Z" transform="translate(1 -41) rotate(-150) scale(1.45)" fill="#{leaf}"/>
<path d="{body}" fill="url(#p)"/><path d="{body}" fill="url(#b)"/>
<path d="M-30-6C-30-16-24-24-16-27" stroke="#FFE6C4" stroke-opacity=".85" stroke-width="5"/>
<path d="M2-36C-3-30-6-22-7-13" stroke="#{crease}" stroke-width="4.5"/></g></svg>"##,
        width * 2.,
        height * 2.,
        width - radius
    )
    .into_bytes()
}

/// Where the window is dragged, with its close button, over its content.
fn title_bar(t: &Theme) -> impl IntoElement + use<> {
    let d = &t.definition;
    let close = div()
        .id("close")
        .w(px(46.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .window_control_area(WindowControlArea::Close)
        .button_wash(t.col(d.hover))
        .child(icon(Icon::Close, 14., t.col(d.text2)));
    let drag = div().flex_1().h_full().window_control_area(WindowControlArea::Drag);
    div().absolute().top_0().left_0().w_full().h(px(TITLE_BAR - 4.)).flex().child(drag).child(close)
}

struct About {
    main: Entity<MainWindow>,
    hero: Option<(bool, Arc<Image>)>,
}

impl Render for About {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.main.read(cx).theme;
        let d = &t.definition;
        let is_dark = t.appearance == Appearance::Dark;
        if self.hero.as_ref().is_none_or(|(dark, _)| *dark != is_dark) {
            self.hero = Some((is_dark, Arc::new(Image::from_bytes(ImageFormat::Svg, hero(&t, ABOUT_WIDTH, BAND_HEIGHT, MARK_SIZE, 0.)))));
        }
        let picture = self.hero.as_ref().map(|(_, image)| gpui::img(image.clone()).w(px(ABOUT_WIDTH)).h(px(BAND_HEIGHT + MARK_SIZE * DROP)));
        let version = mono(div(), &t, 11.5, 400).px(px(8.)).py(px(2.)).rounded_full().bg(t.col(d.field)).text_color(t.col(d.text2));
        let button = sans(div(), &t, text_style::BODY, d.quiet_button_weight)
            .id("acknowledgements")
            .mt(px(8.))
            .h(px(metrics::control::REGULAR))
            .px(px(14.))
            .flex()
            .items_center()
            .rounded_full()
            .cursor_pointer()
            .bg(t.col(d.field))
            .button_wash(t.col(d.hover))
            .on_click(cx.listener(|this, _, _, cx| {
                this.main.update(cx, |main, cx| main.open_acknowledgements(cx));
            }))
            .child("Acknowledgements…");
        div().size_full().relative().bg(t.col(d.background)).text_color(t.col(d.text)).flex().flex_col().items_center().children(picture).child(
            div()
                .w_full()
                .px(px(32.))
                .pt(px(12.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .child(sans(div(), &t, NAME_SIZE, 900).child("Espalier"))
                .child(version.child(format!("Version {}", env!("CARGO_PKG_VERSION"))))
                .child(sans(div(), &t, 12., 400).pt(px(4.)).text_center().text_color(t.col(d.text2)).child("A native Windows Git client, originally rooted in GitHub Desktop."))
                .child(button),
        )
        .child(title_bar(&t))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    BasedOn,
    Bundled,
    Syntax,
    Fonts,
}

impl Group {
    const ALL: [(Self, &'static str); 4] =
        [(Self::BasedOn, "Espalier Is Based On"), (Self::Bundled, "Included with Espalier"), (Self::Syntax, "Syntax Highlighting"), (Self::Fonts, "Fonts")];
}

struct Acknowledgement {
    group: Group,
    name: &'static str,
    version: &'static str,
    license: &'static str,
    url: &'static str,
    note: &'static str,
    text: String,
}

/// The Mac app's license texts, which both apps show.
const TEXTS: &str = include_str!("../../../../Packages/EspalierKit/Sources/EspalierUI/About/AcknowledgementTexts.swift");

/// A text in the Swift file, by the constant or key it's kept under.
fn license_text(name: &str) -> String {
    let source = TEXTS.replace("\r\n", "\n");
    let starts = [format!("static let {name} = \"\"\"\n"), format!("\"{name}\": \"\"\"\n")];
    let Some(start) = starts.iter().find_map(|s| source.find(s.as_str()).map(|at| at + s.len())) else { return String::new() };
    let lines: Vec<&str> = source[start..].lines().take_while(|l| !l.trim_start().starts_with("\"\"\"")).collect();
    // The closing quotes' indentation isn't part of any line.
    let closing = source[start..].lines().nth(lines.len()).unwrap_or_default();
    let indent = closing.len() - closing.trim_start().len();
    let text = lines.iter().map(|l| l.get(indent..).unwrap_or_default()).collect::<Vec<_>>().join("\n");
    unescaped(&text)
}

/// Swift's `\u{a9}` as the character it is.
fn unescaped(text: &str) -> String {
    let mut parts = text.split("\\u{");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        if let Some((code, rest)) = part.split_once('}') {
            out.extend(u32::from_str_radix(code, 16).ok().and_then(char::from_u32));
            out.push_str(rest);
        }
    }
    out
}

const MIT: &str = "MIT License";

static ALL: LazyLock<Vec<Acknowledgement>> = LazyLock::new(|| {
    let entry = |group, name, version, license, url, note, text| Acknowledgement { group, name, version, license, url, note, text };
    let mut all = vec![
        entry(
            Group::BasedOn,
            "GitHub Desktop",
            "3.6.7-beta2",
            MIT,
            "https://github.com/desktop/desktop",
            "Espalier is based on GitHub Desktop: its features, its Git behavior, and much of its wording.",
            license_text("desktop"),
        ),
        entry(Group::BasedOn, "dugite", "3.2.3", MIT, "https://github.com/desktop/dugite", "Espalier runs Git the way dugite does.", license_text("dugite")),
        entry(
            Group::Bundled,
            "Git",
            "2.56.1",
            "GNU General Public License, version 2",
            "https://git-scm.com",
            "Espalier includes Git 2.56.1, built by dugite-native v2.56.1-1. Git's source code is at https://github.com/git/git/tree/v2.56.1, and the build's at https://github.com/desktop/dugite-native/tree/v2.56.1-1.",
            license_text("gpl2"),
        ),
        entry(Group::Bundled, "Git LFS", "3.8.1", MIT, "https://github.com/git-lfs/git-lfs", "", license_text("gitLFS")),
        entry(
            Group::Bundled,
            "Git Credential Manager",
            "2.9.1",
            MIT,
            "https://github.com/git-ecosystem/git-credential-manager",
            "Git Credential Manager's license is followed by the notices it ships with.",
            format!("{}\n\n{}", license_text("gitCredentialManager"), license_text("gitCredentialManagerNotice")),
        ),
        entry(
            Group::Bundled,
            "Rust packages",
            "",
            "Several licenses",
            "https://crates.io",
            "Espalier for Windows is built with GPUI and other Rust packages. Each one's license is in LICENSE-RUST-PACKAGES.txt, in Espalier's folder.",
            String::new(),
        ),
        entry(
            Group::Bundled,
            "Lucide",
            "1.94.0",
            "ISC License",
            "https://lucide.dev",
            "Espalier's icons on Windows are Lucide's.",
            include_str!("../assets/icons/LICENSE").replace("\r\n", "\n"),
        ),
        entry(
            Group::Bundled,
            "gitignore templates",
            "",
            "Creative Commons Zero v1.0 Universal",
            "https://github.com/github/gitignore",
            "The .gitignore templates Create a New Repository offers are github/gitignore's.",
            license_text("gitIgnoreTemplates"),
        ),
        entry(
            Group::Bundled,
            "choosealicense.com",
            "",
            MIT,
            "https://github.com/github/choosealicense.com",
            "The licenses Create a New Repository offers come from choosealicense.com.",
            license_text("chooseALicense"),
        ),
        entry(
            Group::Bundled,
            "gemoji",
            "",
            MIT,
            "https://github.com/github/gemoji",
            "The emoji shortcodes in commit messages are gemoji's. Espalier uses its table of shortcodes, not its images.",
            license_text("gemoji"),
        ),
        entry(Group::Syntax, "tree-sitter", "0.25.10", MIT, "https://github.com/tree-sitter/tree-sitter", "", license_text("tree-sitter")),
        entry(Group::Syntax, "ICU", "", "Unicode License", "https://icu.unicode.org", "tree-sitter includes ICU's Unicode headers.", license_text("icu")),
    ];
    for (name, version, url) in [
        ("tree-sitter-bash", "0.25.1", "https://github.com/tree-sitter/tree-sitter-bash"),
        ("tree-sitter-c", "0.24.2", "https://github.com/tree-sitter/tree-sitter-c"),
        ("tree-sitter-c-sharp", "0.23.5", "https://github.com/tree-sitter/tree-sitter-c-sharp"),
        ("tree-sitter-cpp", "0.23.4", "https://github.com/tree-sitter/tree-sitter-cpp"),
        ("tree-sitter-css", "0.25.0", "https://github.com/tree-sitter/tree-sitter-css"),
        ("tree-sitter-go", "0.25.0", "https://github.com/tree-sitter/tree-sitter-go"),
        ("tree-sitter-html", "0.23.2", "https://github.com/tree-sitter/tree-sitter-html"),
        ("tree-sitter-java", "0.23.5", "https://github.com/tree-sitter/tree-sitter-java"),
        ("tree-sitter-javascript", "0.25.0", "https://github.com/tree-sitter/tree-sitter-javascript"),
        ("tree-sitter-json", "0.24.8", "https://github.com/tree-sitter/tree-sitter-json"),
        ("tree-sitter-kotlin", "d6af96d", "https://github.com/fwcd/tree-sitter-kotlin"),
        ("tree-sitter-lua", "0.5.0", "https://github.com/tree-sitter-grammars/tree-sitter-lua"),
        ("tree-sitter-markdown", "0.5.3", "https://github.com/tree-sitter-grammars/tree-sitter-markdown"),
        ("tree-sitter-objc", "3.0.2", "https://github.com/tree-sitter-grammars/tree-sitter-objc"),
        ("tree-sitter-php", "0.25.1", "https://github.com/tree-sitter/tree-sitter-php"),
        ("tree-sitter-python", "0.25.0", "https://github.com/tree-sitter/tree-sitter-python"),
        ("tree-sitter-ruby", "0.23.1", "https://github.com/tree-sitter/tree-sitter-ruby"),
        ("tree-sitter-rust", "0.24.2", "https://github.com/tree-sitter/tree-sitter-rust"),
        ("tree-sitter-svelte", "1.0.2", "https://github.com/tree-sitter-grammars/tree-sitter-svelte"),
        ("tree-sitter-swift", "0.7.4", "https://github.com/alex-pinkus/tree-sitter-swift"),
        ("tree-sitter-toml", "0.7.0", "https://github.com/tree-sitter-grammars/tree-sitter-toml"),
        ("tree-sitter-typescript", "0.23.2", "https://github.com/tree-sitter/tree-sitter-typescript"),
        ("tree-sitter-yaml", "0.7.2", "https://github.com/tree-sitter-grammars/tree-sitter-yaml"),
    ] {
        all.push(entry(Group::Syntax, name, version, MIT, url, "", license_text(name)));
    }
    macro_rules! font {
        ($name:literal, $version:literal, $url:literal, $folder:literal) => {
            entry(
                Group::Fonts,
                $name,
                $version,
                "SIL Open Font License 1.1",
                $url,
                "",
                include_str!(concat!("../../../../Packages/EspalierKit/Sources/EspalierUI/Resources/Fonts/", $folder, "/OFL.txt")).replace("\r\n", "\n"),
            )
        };
    }
    all.extend([
        font!("Allo", "1.202", "https://github.com/joshpuckett/allo", "allo"),
        font!("Maple Mono", "7.900", "https://github.com/subframe7536/maple-font", "maple-mono"),
        font!("Geist", "1.800", "https://github.com/vercel/geist-font", "geist"),
        font!("Geist Mono", "1.701", "https://github.com/vercel/geist-font", "geist-mono"),
    ]);
    all
});

struct Acknowledgements {
    main: Entity<MainWindow>,
    selected: usize,
    focus: FocusHandle,
    list: ScrollHandle,
}

impl Acknowledgements {
    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = ix;
        let group = ALL[ix].group;
        // Each group's label is a row of the list too.
        let labels = Group::ALL.iter().position(|(g, _)| *g == group).unwrap_or(0) + 1;
        self.list.scroll_to_item(ix + labels);
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "down" if self.selected + 1 < ALL.len() => self.select(self.selected + 1, cx),
            "up" if self.selected > 0 => self.select(self.selected - 1, cx),
            _ => {}
        }
    }

    fn list(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let d = &t.definition;
        let mut list = div().id("components").track_scroll(&self.list).size_full().pt(px(TITLE_BAR)).pb(px(8.)).overflow_y_scroll();
        for (group, title) in Group::ALL {
            let label = sans(div(), t, d.section_label_size, d.section_label_weight).px(px(16.)).pt(px(10.)).pb(px(4.)).text_color(t.col(d.text2));
            list = list.child(label.child(title));
            for (ix, entry) in ALL.iter().enumerate().filter(|(_, a)| a.group == group) {
                let row = sans(div(), t, text_style::BODY, 400)
                    .id(ix)
                    .mx(px(6.))
                    .my(px(1.))
                    .h(px(crate::sidebar::row_height(t)))
                    .flex_shrink_0()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(d.radii.row))
                    .when(ix == self.selected, |s| s.bg(t.col(d.sidebar_selection)).text_color(t.col(d.sidebar_selection_text)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = ix;
                        cx.notify();
                    }));
                list = list.child(row.child(div().min_w_0().truncate().child(entry.name)));
            }
        }
        list
    }
}

impl Render for Acknowledgements {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.main.read(cx).theme;
        let d = &t.definition;
        let entry = &ALL[self.selected];
        let version = (!entry.version.is_empty()).then(|| format!("Version {} · ", entry.version)).unwrap_or_default();
        let url = entry.url;
        let link = sans(div(), &t, 12., 400).id("link").cursor_pointer().dims().text_color(t.col(d.link)).on_click(move |_, _, cx| cx.open_url(url)).child(url);
        let heading = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(4.))
            .child(sans(div(), &t, 17., 700).child(entry.name))
            .child(sans(div(), &t, 12., 400).text_color(t.col(d.text2)).child(format!("{version}{}", entry.license)))
            .child(link);
        let note = (!entry.note.is_empty()).then(|| sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(entry.note));
        let detail = div()
            .id(("detail", self.selected))
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p(px(16.))
            .pt(px(TITLE_BAR))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(heading)
            .children(note)
            .child(mono(div(), &t, 11., 400).w_full().text_color(t.col(d.text2)).child(crate::selectable::selectable(&t, "license", entry.text.trim_matches('\n').to_string())));
        let list = div().w(px(LIST_WIDTH)).h_full().flex_shrink_0().bg(t.col(d.sidebar)).border_r_1().border_color(t.col(d.line)).child(self.list(&t, cx));
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .flex()
            .bg(t.col(d.background))
            .text_color(t.col(d.text))
            .relative()
            .child(list)
            .child(detail)
            .child(title_bar(&t))
    }
}

impl MainWindow {
    pub(crate) fn open_about(&mut self, cx: &mut Context<Self>) {
        let main = cx.entity();
        self.open_panel("About Espalier", (ABOUT_WIDTH, ABOUT_HEIGHT), false, cx, move |_, _| About { main, hero: None });
    }

    pub(crate) fn open_acknowledgements(&mut self, cx: &mut Context<Self>) {
        let main = cx.entity();
        self.open_panel("Acknowledgements", (800., 540.), true, cx, move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Acknowledgements { main, selected: 0, focus, list: ScrollHandle::new() }
        });
    }

    /// A small window on this one's screen, or the one already open.
    fn open_panel<V: Render>(
        &mut self,
        title: &'static str,
        (width, height): (f32, f32),
        is_resizable: bool,
        cx: &mut Context<Self>,
        view: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    ) {
        let is_test = crate::is_test_run();
        let display_id = if is_test { crate::leftmost_display(cx) } else { self.display_id };
        let main = cx.entity();
        cx.spawn(async move |_, cx| {
            let existing = cx.update(|cx| cx.windows().into_iter().find_map(|w| w.downcast::<V>()));
            if let Some(handle) = existing {
                if !is_test {
                    handle.update(cx, |_, window, _| window.activate_window()).ok();
                }
                return;
            }
            let bounds = size(px(width), px(height));
            let options = cx.update(|cx| WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(display_id, bounds, cx))),
                display_id,
                focus: !is_test,
                is_resizable,
                window_min_size: Some(bounds),
                titlebar: Some(TitlebarOptions { title: Some(title.into()), appears_transparent: true, traffic_light_position: None }),
                ..Default::default()
            });
            let _ = cx
                .open_window(options, move |window, cx| {
                    crate::hold_size(bounds, window);
                    cx.new(|cx| {
                        cx.observe(&main, |_, _, cx| cx.notify()).detach();
                        view(window, cx)
                    })
                })
                .await;
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_component_has_its_license() {
        for entry in ALL.iter().filter(|a| a.name != "Rust packages") {
            assert!(entry.text.len() > 200, "{}", entry.name);
            assert!(!entry.text.contains("\"\"\"") && !entry.text.contains("\\u{"), "{}", entry.name);
        }
    }
}
