// Image diffs and submodule changes (Diff/Image, SubmoduleDiffView.swift).
// A changed image shows both versions side by side, one swiped over the
// other, one faded over the other, or their difference; an added or deleted
// one shows alone. Images sit on a checkerboard so transparency shows.

use crate::motion::Washed;
use std::rc::Rc;
use std::sync::Arc;

use espalier_git::{parse_repository_identifier, AppFileStatusKind, SubmoduleDiff};
use espalier_theme::{metrics, text_style, Color};
use gpui::{canvas, div, fill, img, prelude::*, px, AnyElement, Bounds, Context, Div, ImageFormat, MouseButton, ObjectFit, Pixels, RenderImage, SvgRenderer};
use serde::{Deserialize, Serialize};

use crate::diff_view::DiffPlace;
use crate::icons::{icon, Icon};
use crate::menu::MenuAction;
use crate::style::{card_shadow, mono, sans, ThemeExt};
use crate::views::MainWindow;

const CHECKER_SQUARE: f32 = 8.0;
const INSET: f32 = 16.0;
/// An image that can't be read takes this much room.
const UNREAD_SIZE: f32 = 64.0;
/// Metrics.CapsuleSlider.
const SLIDER_HEIGHT: f32 = 20.0;
const SLIDER_TRACK: f32 = 4.0;
const SLIDER_KNOB: f32 = 16.0;
const SLIDER_TRACK_OPACITY: f32 = 0.18;
/// Differences aren't computed for more pixels than this.
const MAX_DIFFERENCE_PIXELS: u64 = 64_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageDiffType {
    #[default]
    TwoUp,
    Swipe,
    OnionSkin,
    Difference,
}

impl ImageDiffType {
    pub fn title(self) -> &'static str {
        Self::ALL.iter().find(|(kind, _)| *kind == self).map_or("", |(_, title)| title)
    }

    const ALL: [(Self, &'static str); 4] =
        [(Self::TwoUp, "2-Up"), (Self::Swipe, "Swipe"), (Self::OnionSkin, "Onion Skin"), (Self::Difference, "Difference")];
}

/// A version of an image: its size in bytes, and its picture if it can be
/// read.
pub struct Version {
    bytes: usize,
    picture: Option<Arc<RenderImage>>,
}

impl Version {
    fn pixels(&self) -> Option<(u32, u32)> {
        self.picture.as_ref().map(|p| {
            let size = p.size(0);
            (size.width.0 as u32, size.height.0 as u32)
        })
    }

    fn size(&self) -> (f32, f32) {
        self.pixels().map_or((UNREAD_SIZE, UNREAD_SIZE), |(w, h)| (w as f32, h as f32))
    }

    /// "640 × 480 · 12.5 KiB"
    fn caption(&self) -> String {
        match self.pixels() {
            Some((w, h)) => format!("{w} × {h} · {}", format_bytes(self.bytes)),
            None => format_bytes(self.bytes),
        }
    }
}

/// An image diff's pictures.
pub struct Images {
    previous: Option<Version>,
    current: Option<Version>,
    difference: Option<Arc<RenderImage>>,
}

impl Images {
    pub fn read(path: &str, previous: Option<&[u8]>, current: Option<&[u8]>, checker: Color, svg: SvgRenderer) -> Self {
        let extension = path.rsplit('.').next().unwrap_or("").to_lowercase();
        let format = match extension.as_str() {
            "png" => Some(ImageFormat::Png),
            "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
            "gif" => Some(ImageFormat::Gif),
            "ico" => Some(ImageFormat::Ico),
            "webp" => Some(ImageFormat::Webp),
            "bmp" => Some(ImageFormat::Bmp),
            _ => None,
        };
        let version = |bytes: &[u8]| Version {
            bytes: bytes.len(),
            picture: format.and_then(|f| gpui::Image::from_bytes(f, bytes.to_vec()).to_image_data(svg.clone()).ok()),
        };
        let (previous, current) = (previous.map(version), current.map(version));
        let difference = previous
            .as_ref()
            .and_then(|p| p.picture.as_deref())
            .zip(current.as_ref().and_then(|c| c.picture.as_deref()))
            .and_then(|(p, c)| difference(p, c, checker));
        Self { previous, current, difference }
    }
}

/// `current` over `previous`, on its checkerboard, with the difference
/// blend: what didn't change is black.
fn difference(previous: &RenderImage, current: &RenderImage, checker: Color) -> Option<Arc<RenderImage>> {
    let sized = |p: &RenderImage| (p.size(0).width.0 as u32, p.size(0).height.0 as u32);
    let ((pw, ph), (cw, ch)) = (sized(previous), sized(current));
    let (width, height) = (pw.max(cw), ph.max(ch));
    if u64::from(width) * u64::from(height) > MAX_DIFFERENCE_PIXELS {
        return None;
    }
    let (old, new) = (previous.as_bytes(0)?, current.as_bytes(0)?);
    // Pixels are BGRA with straight alpha.
    let at = |bytes: &[u8], w: u32, h: u32, x: u32, y: u32| -> [f32; 4] {
        if x >= w || y >= h {
            return [0.; 4];
        }
        let i = (y as usize * w as usize + x as usize) * 4;
        std::array::from_fn(|c| f32::from(bytes[i + c]) / 255.)
    };
    let board = [checker.b, checker.g, checker.r, checker.a];
    let square = CHECKER_SQUARE as u32;
    let mut out = image::RgbaImage::new(width, height);
    for (x, y, pixel) in out.enumerate_pixels_mut() {
        let is_square = x < pw && y < ph && (x / square + y / square).is_multiple_of(2);
        let under = if is_square { board } else { [0.; 4] };
        let base = blend(under, at(old, pw, ph, x, y), |_, top| top);
        let shown = blend(base, at(new, cw, ch, x, y), |bottom, top| (bottom - top).abs());
        *pixel = image::Rgba(shown.map(|c| (c * 255.).round() as u8));
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(out)])))
}

/// Composites `top` over `bottom`, both with straight alpha, with a blend
/// mode where they overlap.
fn blend(bottom: [f32; 4], top: [f32; 4], mode: impl Fn(f32, f32) -> f32) -> [f32; 4] {
    let (ab, at) = (bottom[3], top[3]);
    let alpha = at + ab * (1. - at);
    if alpha == 0. {
        return [0.; 4];
    }
    std::array::from_fn(|c| {
        if c == 3 {
            return alpha;
        }
        let source = (1. - ab) * top[c] + ab * mode(bottom[c], top[c]);
        (at * source + (1. - at) * ab * bottom[c]) / alpha
    })
}

/// "1.21 KiB": two decimals at most, without trailing zeros.
fn format_bytes(bytes: usize) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024. && unit + 1 < UNITS.len() {
        value /= 1024.;
        unit += 1;
    }
    let number = format!("{value:.2}");
    format!("{} {}", number.trim_end_matches('0').trim_end_matches('.'), UNITS[unit])
}

/// "+1.5 KiB (+12%)", or that the size is the same.
fn size_difference(previous: usize, current: usize) -> String {
    if previous == current {
        return "No size difference".into();
    }
    let sign = if current >= previous { "+" } else { "−" };
    let size = format!("{sign}{}", format_bytes(current.abs_diff(previous)));
    if previous == 0 {
        return size;
    }
    let percent = (current.abs_diff(previous) as f64 / previous as f64 * 100.).round();
    format!("{size} ({sign}{percent}%)")
}

/// `size` scaled down to fit in `room`.
fn fit((w, h): (f32, f32), room: (f32, f32)) -> (f32, f32) {
    let ratio = (w / room.0).max(h / room.1).max(1.);
    (w / ratio, h / ratio)
}

/// Overlaid images' sizes, at one scale: the box they share, then each.
fn overlaid(a: (f32, f32), b: (f32, f32), room: (f32, f32)) -> [(f32, f32); 3] {
    let shared = (a.0.max(b.0), a.1.max(b.1));
    let scale = (room.0.max(1.) / shared.0.max(1.)).min(room.1.max(1.) / shared.1.max(1.)).min(1.);
    [shared, a, b].map(|(w, h)| (w * scale, h * scale))
}

fn picture(image: Arc<RenderImage>) -> gpui::Img {
    img(image).size_full().object_fit(ObjectFit::Fill)
}

impl MainWindow {
    fn checkerboard(&self) -> impl IntoElement {
        let color = self.theme.col(self.theme.definition.field);
        canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, window, _| {
                let columns = (f32::from(bounds.size.width) / CHECKER_SQUARE).ceil() as usize;
                let rows = (f32::from(bounds.size.height) / CHECKER_SQUARE).ceil() as usize;
                for row in 0..rows {
                    for column in (row % 2..columns).step_by(2) {
                        let origin = bounds.origin + gpui::point(px(column as f32 * CHECKER_SQUARE), px(row as f32 * CHECKER_SQUARE));
                        let square = Bounds { origin, size: gpui::size(px(CHECKER_SQUARE), px(CHECKER_SQUARE)) };
                        window.paint_quad(fill(square.intersect(&bounds), color));
                    }
                }
            },
        )
        .absolute()
        .size_full()
    }

    fn checkered(&self, version: &Version, (w, h): (f32, f32)) -> Div {
        let color = self.theme.col(self.theme.definition.text2);
        div()
            .relative()
            .flex_shrink_0()
            .w(px(w.max(1.)))
            .h(px(h.max(1.)))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(self.checkerboard())
            .child(match &version.picture {
                Some(image) => div().absolute().size_full().child(picture(image.clone())).into_any_element(),
                None => icon(Icon::Photo, 16., color).into_any_element(),
            })
    }

    /// An image under its title and over its size.
    fn titled_image(&self, title: &str, version: &Version, size: (f32, f32)) -> Div {
        let t = &self.theme;
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(sans(div(), t, text_style::BODY, 700).child(title.to_string()))
            .child(self.checkered(version, size))
            .child(sans(div(), t, 12.0, 400).text_color(t.col(t.definition.text2)).child(version.caption()))
    }

    pub(crate) fn image_diff(&self, place: DiffPlace, kind: AppFileStatusKind, cx: &mut Context<Self>) -> AnyElement {
        if kind == AppFileStatusKind::Conflicted {
            return self.pane_message(Icon::StatusWarning, "This image has a conflict", None, None);
        }
        let pane = self.diff_pane(place);
        let measured = pane.measured();
        let (width, height) = measured.get();
        let measure = {
            let measured = measured.clone();
            canvas(
                move |bounds, window, _| {
                    let now = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                    if measured.replace(now) != now {
                        window.on_next_frame(|window, _| window.refresh());
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        };
        let body = div().relative().flex_1().min_h_0().w_full().flex().flex_col().items_center().overflow_hidden().child(measure);
        let Some(images) = pane.images.clone() else { return body.into_any_element() };
        let centered = || div().flex_1().min_h_0().w_full().p(px(INSET)).flex().flex_col().items_center().justify_center();
        let (previous, current) = match (&images.previous, &images.current) {
            (Some(previous), Some(current)) => (previous, current),
            (None, None) => return body.into_any_element(),
            (previous, current) => {
                let (title, version) = current.as_ref().map(|c| ("Added", c)).or(previous.as_ref().map(|p| ("Deleted", p))).unwrap();
                let size = fit(version.size(), ((width - INSET * 4.).max(1.), (height - INSET * 2. - 80.).max(1.)));
                return body.child(centered().child(self.titled_image(title, version, size))).into_any_element();
            }
        };
        let mode = self.store.diff.image_type;
        let room = (width - INSET * 2., height - INSET * 3. - metrics::control::REGULAR);
        let content = match mode {
            ImageDiffType::TwoUp => {
                let side = (((room.0 - INSET * 3.) / 2.).max(1.), (room.1 - 110.).max(1.));
                centered()
                    .gap(px(12.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_start()
                            .gap(px(INSET))
                            .child(div().flex_1().child(self.titled_image("Deleted", previous, fit(previous.size(), side))))
                            .child(div().flex_1().child(self.titled_image("Added", current, fit(current.size(), side)))),
                    )
                    .child(self.size_summary(previous.bytes, current.bytes))
            }
            ImageDiffType::Swipe | ImageDiffType::OnionSkin => {
                let [shared, old, new] = overlaid(previous.size(), current.size(), (room.0, room.1 - 40.));
                let is_swipe = mode == ImageDiffType::Swipe;
                let slider_width = if is_swipe { shared.0.max(160.) } else { (shared.0 / 2.).max(160.) };
                let value = if is_swipe { pane.sliders.0 } else { pane.sliders.1 };
                let stage = div().relative().w(px(shared.0)).h(px(shared.1));
                let stage = if is_swipe {
                    // The old image from the left, the new one from there on.
                    let edge = shared.0 * value;
                    let clip = |left: f32, width: f32, image: Div| {
                        div().absolute().top_0().left(px(left)).w(px(width)).h_full().overflow_hidden().child(image.absolute().top_0().left(px(-left)))
                    };
                    stage.child(clip(0., edge, self.checkered(previous, old))).child(clip(edge, shared.0 - edge, self.checkered(current, new)))
                } else {
                    stage
                        .child(self.checkered(previous, old).absolute().top_0().left_0())
                        .child(self.checkered(current, new).absolute().top_0().left_0().opacity(value))
                };
                centered().gap(px(12.)).child(self.capsule_slider(place, is_swipe, value, slider_width, cx)).child(stage)
            }
            ImageDiffType::Difference => {
                let [shared, ..] = overlaid(previous.size(), current.size(), room);
                centered().child(div().w(px(shared.0)).h(px(shared.1)).children(images.difference.clone().map(picture)))
            }
        };
        body.child(div().pt(px(INSET)).flex_shrink_0().child(self.image_modes(mode, cx))).child(content).into_any_element()
    }

    fn image_modes(&self, mode: ImageDiffType, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let pill = crate::motion::Pill::new("image-pill", t.col(d.segment_selection), card_shadow(&t));
        let segments = ImageDiffType::ALL.into_iter().enumerate().map(|(ix, (value, title))| {
            let is_selected = value == mode;
            sans(div(), &t, 12.0, d.quiet_button_weight)
                .id(title)
                .h_full()
                .px(px(12.))
                .flex()
                .items_center()
                .rounded_full()
                .cursor_pointer()
                .text_color(t.col(if is_selected { d.text } else { d.text2 }))
                .when(is_selected, |s| s.child(pill.mark(ix)))
                .on_click(cx.listener(move |this, _, _, cx| this.change_diff_preferences(|p| p.image_type = value, cx)))
                .child(title)
                .into_any_element()
        });
        let segments: Vec<AnyElement> = segments.collect();
        div().relative().h(px(metrics::control::REGULAR)).p(px(2.)).flex().gap(px(2.)).rounded_full().bg(t.col(d.field)).child(pill).children(segments)
    }

    fn size_summary(&self, previous: usize, current: usize) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let color = match current.cmp(&previous) {
            std::cmp::Ordering::Greater => d.add,
            std::cmp::Ordering::Less => d.delete,
            std::cmp::Ordering::Equal => d.text,
        };
        sans(div(), t, 12.0, 400).flex().gap(px(4.)).child("Diff:").child(div().text_color(t.col(color)).child(size_difference(previous, current)))
    }

    /// A slider from 0 to 1 on a capsule track (CapsuleSlider).
    fn capsule_slider(&self, place: DiffPlace, is_swipe: bool, value: f32, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let d = &t.definition;
        let color = t.col(d.text2);
        let knob = (width - SLIDER_KNOB) * value;
        let bounds = Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let measured = bounds.clone();
        let track = |width: f32| div().absolute().top(px((SLIDER_HEIGHT - SLIDER_TRACK) / 2.)).left_0().h(px(SLIDER_TRACK)).w(px(width)).rounded_full();
        let slide = move |this: &mut Self, x: Pixels, cx: &mut Context<Self>| {
            let at = (f32::from(x - bounds.get().origin.x) - SLIDER_KNOB / 2.) / (width - SLIDER_KNOB);
            let sliders = &mut this.diff_pane_mut(place).sliders;
            *(if is_swipe { &mut sliders.0 } else { &mut sliders.1 }) = at.clamp(0., 1.);
            cx.notify();
        };
        let drag = slide.clone();
        div()
            .id("image-slider")
            .relative()
            .w(px(width))
            .h(px(SLIDER_HEIGHT))
            .flex_shrink_0()
            .cursor_pointer()
            .child(canvas(move |b, _, _| measured.set(b), |_, _, _, _| {}).absolute().size_full())
            .child(track(width).bg(color.opacity(SLIDER_TRACK_OPACITY)))
            .child(track(knob + SLIDER_KNOB / 2.).bg(color))
            .child(
                div()
                    .absolute()
                    .top(px((SLIDER_HEIGHT - SLIDER_KNOB) / 2.))
                    .left(px(knob))
                    .size(px(SLIDER_KNOB))
                    .rounded_full()
                    .bg(t.col(d.quiet))
                    .shadow(card_shadow(&t)),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| slide(this, event.position.x, cx)))
            .on_mouse_move(cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    drag(this, event.position.x, cx);
                }
            }))
    }

    // MARK: Submodules

    /// A submodule's change: what it's based on, the commits it moved
    /// between, its own changes, and a way to open it.
    pub(crate) fn submodule_diff(&self, diff: &SubmoduleDiff, is_read_only: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let item = |symbol: Icon, content: AnyElement| {
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(div().w(px(18.)).pt(px(3.)).flex_shrink_0().child(icon(symbol, 13., t.col(d.text2))))
                .child(sans(div().flex_1().min_w_0(), &t, text_style::BODY, 400).child(content))
        };
        let short = |sha: &str| sha.chars().take(7).collect::<String>();
        let copy = |id: &'static str, sha: &str| {
            let full = sha.to_string();
            mono(div(), &t, 11.0, 500)
                .id(id)
                .h(px(20.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded_full()
                .bg(t.col(d.field))
                .text_color(t.col(d.text2))
                .cursor_pointer().dims()
                .on_click(cx.listener(move |this, _, _, cx| this.copy_and_check(id, &full, cx)))
                .child(short(sha))
                .child(icon(self.copy_glyph(id), 10., t.col(d.text3)))
        };
        let mut column = div().w_full().max_w(px(520.)).flex().flex_col().gap(px(12.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .pb(px(4.))
                .child(div().size(px(32.)).rounded_full().bg(t.col(d.field)).flex().items_center().justify_center().child(icon(Icon::Submodule, 15., t.col(d.text2))))
                .child(sans(div(), &t, 17.0, 700).child("Submodule changes")),
        );
        if let Some(id) = diff.url.as_deref().and_then(parse_repository_identifier) {
            let host = id.hostname.as_deref().unwrap_or("github.com").to_string();
            let name = if host == "github.com" { format!("{}/{}", id.owner, id.name) } else { format!("{}/{} ({host})", id.owner, id.name) };
            let url = format!("https://{host}/{}/{}", id.owner, id.name);
            let link = div()
                .id("submodule-link")
                .cursor_pointer().dims()
                .text_color(t.col(d.palette.accent))
                .on_click(cx.listener(move |this, _, window, cx| this.run_menu_action(MenuAction::OpenUrl(url.clone()), window, cx)))
                .child(name);
            let line = div().flex().flex_wrap().child("This is a submodule based on the repository\u{a0}").child(link).child(".");
            column = column.child(item(Icon::Info, line.into_any_element()));
        }
        let verb = if is_read_only { "was" } else { "has been" };
        let suffix = if is_read_only { "" } else { " This change can be committed to the parent repository." };
        let moved = match (&diff.old_sha, &diff.new_sha) {
            (Some(old), Some(new)) => Some((
                Icon::Changes,
                format!("This submodule changed its commit from {} to {}.{suffix}", short(old), short(new)),
                vec![copy("copy-old", old), copy("copy-new", new)],
            )),
            (None, Some(new)) => {
                Some((Icon::SquarePlus, format!("This submodule {verb} added pointing at commit {}.{suffix}", short(new)), vec![copy("copy-new", new)]))
            }
            (Some(old), None) => Some((
                Icon::SquareMinus,
                format!("This submodule {verb} removed while it was pointing at commit {}.{suffix}", short(old)),
                vec![copy("copy-old", old)],
            )),
            (None, None) => None,
        };
        if let Some((symbol, text, copies)) = moved {
            let content = div().flex().flex_col().gap(px(4.)).child(text).child(div().flex().gap(px(8.)).children(copies));
            column = column.child(item(symbol, content.into_any_element()));
        }
        let changes = match (diff.modified_changes, diff.untracked_changes) {
            (true, true) => Some("modified and untracked"),
            (true, false) => Some("modified"),
            (false, true) => Some("untracked"),
            (false, false) => None,
        };
        if let Some(changes) = changes {
            let text = format!("This submodule has {changes} changes. Commit them inside the submodule before they can be part of the parent repository.");
            column = column.child(item(Icon::FileMore, div().child(text).into_any_element()));
        }
        if diff.url.is_some() {
            let path = self.repo.path.join(&diff.path);
            column = column.child(
                div()
                    .mt(px(8.))
                    .p(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(d.radii.card))
                    .bg(t.col(d.quiet))
                    .shadow(card_shadow(&t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(sans(div(), &t, text_style::BODY, 700).child("Open this submodule in Espalier"))
                            .child(
                                sans(div(), &t, 12.0, 400)
                                    .text_color(t.col(d.text2))
                                    .child("You can open this submodule in Espalier as a normal repository to manage and commit any changes in it."),
                            ),
                    )
                    .child(self.sheet_button(
                        "open-submodule",
                        "Open Repository".into(),
                        true,
                        cx.listener(move |this, _, _, cx| this.add_paths(std::slice::from_ref(&path), cx)),
                    )),
            );
        }
        div().id("submodule-diff").flex_1().min_h_0().w_full().overflow_y_scroll().p(px(INSET)).flex().flex_col().items_center().child(column).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes_and_their_difference() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(size_difference(1000, 1500), "+500 B (+50%)");
        assert_eq!(size_difference(2048, 1024), "−1 KiB (−50%)");
        assert_eq!(size_difference(0, 10), "+10 B");
    }

    #[test]
    fn an_unchanged_pixel_blends_to_black() {
        let red = [0., 0., 1., 1.];
        assert_eq!(blend(red, red, |a, b| (a - b).abs()), [0., 0., 0., 1.]);
        assert_eq!(blend([0.; 4], red, |a, b| (a - b).abs()), red);
    }
}
