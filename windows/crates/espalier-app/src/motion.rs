// Espalier's motion (Motion.swift): one ease-out curve, 0.22 s for what
// arrives or moves and 0.15 s for what leaves or swaps. Hover fades in over
// 0.08 s and out over 0.15 s; a press shows at once and eases back. Models
// update at once: only drawing animates, and never with Windows' animation
// effects off.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    fill, px, relative, Animation, AnyElement, App, Bounds, Context, Corners, Div, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Position, Rgba,
    Stateful, StatefulInteractiveElement, Style, Styled, Window,
};

use crate::views::MainWindow;

pub const ARRIVE: Duration = Duration::from_millis(220);
pub const LEAVE: Duration = Duration::from_millis(150);
pub const MENU_ARRIVE: Duration = Duration::from_millis(100);
/// A count or a title giving way to its next.
pub const CHANGE: Duration = Duration::from_millis(200);
/// A checkbox's mark as it's set.
pub const POP: Duration = Duration::from_millis(300);
/// A line's mark as it's included in the commit, or left out.
pub const MARK: Duration = Duration::from_millis(120);
/// A field's ring as it loses the keyboard.
pub const FOCUS_OUT: Duration = Duration::from_millis(100);
/// A generated message appearing.
pub const REVEAL: Duration = Duration::from_millis(500);
/// The cards' lean as the sidebar goes: how far, for how long, and all of it
/// with the spring back.
const NUDGE: f32 = 6.;
const NUDGE_OUT: f32 = 0.08;
const LEAN: Duration = Duration::from_millis(600);
pub const HOVER_IN: Duration = Duration::from_millis(80);
pub const HOVER_OUT: Duration = Duration::from_millis(150);
pub const PRESS_RELEASE: Duration = Duration::from_millis(150);

/// How far a popover settles up toward its button.
const SETTLE: f32 = 5.;
/// How far a toast rises: its own height.
const TOAST_TRAVEL: f32 = 48.;

/// How far a symbol's wash reaches past it.
const ICON_OUTSET: f32 = 2.;
/// A pressed link's opacity.
const PRESSED: f32 = 0.6;

/// How far into its lip a pressed capsule sinks.
const SINK: f32 = 0.7;

/// The curve's height at `at`, both from 0 to 1.
pub fn curve(at: f32) -> f32 {
    bezier((0.2, 0., 0., 1.), at)
}

fn bezier((x1, y1, x2, y2): (f32, f32, f32, f32), at: f32) -> f32 {
    if at <= 0. || at >= 1. {
        return at.clamp(0., 1.);
    }
    let along = |a: f32, b: f32, s: f32| 3. * a * s * (1. - s) * (1. - s) + 3. * b * s * s * (1. - s) + s * s * s;
    // x only grows along the curve, so halving finds where it's `at`.
    let (mut low, mut high) = (0., 1.);
    for _ in 0..20 {
        let middle = (low + high) / 2.;
        if along(x1, x2, middle) < at { low = middle } else { high = middle }
    }
    along(y1, y2, (low + high) / 2.)
}

/// An animation on the curve; at once with reduced motion.
pub fn animation(lasts: Duration) -> Animation {
    let lasts = if crate::style::reduces_motion() { Duration::from_millis(1) } else { lasts };
    Animation::new(lasts).with_easing(curve)
}

/// A value on its way to another.
#[derive(Clone, Copy)]
struct Moving<T> {
    from: T,
    to: T,
    since: Instant,
    lasts: Duration,
}

impl<T: Copy + PartialEq + Blend> Moving<T> {
    fn still(at: T) -> Self {
        Self { from: at, to: at, since: Instant::now(), lasts: Duration::ZERO }
    }

    /// The value now, and whether it's still moving.
    fn now(&self) -> (T, bool) {
        let elapsed = self.since.elapsed();
        if elapsed >= self.lasts {
            return (self.to, false);
        }
        (self.from.blend(self.to, curve(elapsed.as_secs_f32() / self.lasts.as_secs_f32())), true)
    }

    /// Turns to `to` from wherever the value is.
    fn head_for(&mut self, to: T, lasts: Duration) {
        if self.to != to {
            let lasts = if crate::style::reduces_motion() { Duration::ZERO } else { lasts };
            *self = Self { from: self.now().0, to, since: Instant::now(), lasts };
        }
    }
}

trait Blend {
    fn blend(self, other: Self, at: f32) -> Self;
}

impl Blend for f32 {
    fn blend(self, other: Self, at: f32) -> Self {
        self + (other - self) * at
    }
}

impl Blend for Rgba {
    /// Blends as light does, so a color fades from clear without graying.
    fn blend(self, other: Self, at: f32) -> Self {
        let a = self.a.blend(other.a, at);
        let mix = |x: f32, y: f32| if a > 0. { (x * self.a).blend(y * other.a, at) / a } else { 0. };
        Self { r: mix(self.r, other.r), g: mix(self.g, other.g), b: mix(self.b, other.b), a }
    }
}

// MARK: The pointer

/// Where the pointer is for an element, kept between frames.
#[derive(Clone, Default)]
pub struct Pointer {
    is_hovered: Rc<Cell<bool>>,
    is_pressed: Rc<Cell<bool>>,
}

impl Pointer {
    /// Redraws the view as the pointer comes, goes, presses and lets go.
    fn follow(&self, hitbox: &Hitbox, window: &mut Window) {
        self.is_hovered.set(hitbox.is_hovered(window));
        let view = window.current_view();
        let (this, over) = (self.clone(), hitbox.clone());
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase.capture() && over.is_hovered(window) != this.is_hovered.get() {
                cx.notify(view);
            }
        });
        let (this, over) = (self.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase.capture() && event.button == MouseButton::Left && over.is_hovered(window) {
                this.is_pressed.set(true);
                cx.notify(view);
            }
        });
        let this = self.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            if phase.capture() && this.is_pressed.replace(false) {
                cx.notify(view);
            }
        });
    }
}

// MARK: Washes

/// What a control shows over its fill under the pointer, and pressed.
pub struct Wash {
    hover: Hsla,
    press: Hsla,
    corners: Corners<Option<gpui::AbsoluteLength>>,
    /// How far past its parent it reaches.
    outset: f32,
}

struct WashState {
    pointer: Pointer,
    color: Moving<Rgba>,
}

/// Covers its parent, taking no room.
fn covering() -> Style {
    let mut style = Style { position: Position::Absolute, ..Default::default() };
    style.inset = gpui::Edges::all(px(0.).into());
    style
}

impl Element for Wash {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some("wash".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (window.request_layout(covering(), None, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, (): &mut (), window: &mut Window, _: &mut App) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, (): &mut (), hitbox: &mut Hitbox, window: &mut Window, _: &mut App) {
        let Some(id) = id else { return };
        let (color, moves) = window.with_element_state(id, |state: Option<WashState>, window| {
            let clear = Rgba { a: 0., ..self.hover.into() };
            let mut state = state.unwrap_or_else(|| WashState { pointer: Pointer::default(), color: Moving::still(clear) });
            let was_hovered = state.pointer.is_hovered.get();
            state.pointer.follow(hitbox, window);
            let is_hovered = state.pointer.is_hovered.get();
            if state.pointer.is_pressed.get() && is_hovered {
                state.color.head_for(self.press.into(), Duration::ZERO);
            } else if is_hovered {
                state.color.head_for(self.hover.into(), if was_hovered { PRESS_RELEASE } else { HOVER_IN });
            } else {
                state.color.head_for(clear, HOVER_OUT);
            }
            (state.color.now(), state)
        });
        if moves {
            window.request_animation_frame();
        }
        if color.a > 0. {
            let bounds = bounds.dilate(px(self.outset));
            let widest = bounds.size.width.min(bounds.size.height) / 2.;
            let rem = window.rem_size();
            let radii = self.corners.map(|c| c.map_or(px(0.), |c| c.to_pixels(rem)).min(widest));
            window.paint_quad(fill(bounds, color).corner_radii(radii));
        }
    }
}

pub trait Washed: Sized {
    /// Shows `hover` over the fill while the pointer is over it, twice as
    /// strong pressed. Call it after the corners are set and before the
    /// label is added.
    fn button_wash(self, hover: Hsla) -> Self;
    /// Shows `hover` while the pointer is over it, as a list's row does.
    fn row_wash(self, hover: Hsla) -> Self;
    /// A filled button's: lighter under the pointer, darker pressed.
    fn filled_wash(self) -> Self {
        self.washes(gpui::white().opacity(0.08), gpui::black().opacity(0.14))
    }
    /// A symbol's, round and a little wider than it.
    fn icon_wash(self, hover: Hsla) -> Self;
    fn washes(self, hover: Hsla, press: Hsla) -> Self;
    /// Dims while pressed, as links and bare buttons do.
    fn dims(self) -> Self;
}

impl Washed for Stateful<Div> {
    fn button_wash(self, hover: Hsla) -> Self {
        self.washes(hover, hover.alpha((hover.a * 2.).min(1.)))
    }

    fn row_wash(self, hover: Hsla) -> Self {
        self.washes(hover, hover)
    }

    fn icon_wash(self, hover: Hsla) -> Self {
        let round = Some(px(999.).into());
        let corners = Corners { top_left: round, top_right: round, bottom_left: round, bottom_right: round };
        self.child(Wash { hover, press: hover.alpha((hover.a * 2.).min(1.)), corners, outset: ICON_OUTSET })
    }

    fn dims(self) -> Self {
        self.active(|style| style.opacity(PRESSED))
    }

    fn washes(mut self, hover: Hsla, press: Hsla) -> Self {
        let set = &self.style().corner_radii;
        let corners = Corners { top_left: set.top_left, top_right: set.top_right, bottom_left: set.bottom_left, bottom_right: set.bottom_right };
        self.child(Wash { hover, press, corners, outset: 0. })
    }
}

// MARK: Lips

/// A capsule's face, which sinks into the lip under it while pressed.
pub struct Face {
    face: AnyElement,
    depth: f32,
}

/// `face` on a lip `depth` deep, which its parent draws.
pub fn face(face: impl IntoElement, depth: f32) -> Face {
    Face { face: face.into_any_element(), depth }
}

struct FaceState {
    pointer: Pointer,
    sunk: Moving<f32>,
}

impl Element for Face {
    type RequestLayoutState = ();
    type PrepaintState = (Hitbox, Pointer);

    fn id(&self) -> Option<ElementId> {
        Some("face".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let child = self.face.request_layout(window, cx);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        (window.request_layout(style, [child], cx), ())
    }

    fn prepaint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, (): &mut (), window: &mut Window, cx: &mut App) -> (Hitbox, Pointer) {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let mut shown = (0., false);
        let mut pointer = Pointer::default();
        if let Some(id) = id {
            window.with_element_state(id, |state: Option<FaceState>, _| {
                let mut state = state.unwrap_or_else(|| FaceState { pointer: Pointer::default(), sunk: Moving::still(0.) });
                let is_pressed = state.pointer.is_pressed.get() && state.pointer.is_hovered.get();
                state.sunk.head_for(if is_pressed { self.depth * SINK } else { 0. }, if is_pressed { Duration::ZERO } else { PRESS_RELEASE });
                shown = state.sunk.now();
                pointer = state.pointer.clone();
                ((), state)
            });
        }
        if shown.1 {
            window.request_animation_frame();
        }
        window.with_element_offset(gpui::point(px(0.), px(shown.0)), |window| self.face.prepaint(window, cx));
        (hitbox, pointer)
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, (): &mut (), (hitbox, pointer): &mut (Hitbox, Pointer), window: &mut Window, cx: &mut App) {
        pointer.follow(hitbox, window);
        self.face.paint(window, cx);
    }
}

// MARK: Values

/// Draws what `build` makes of a number on its way to `target`: a switch's
/// knob, a chevron's turn. It starts at its target.
pub struct Tween {
    id: ElementId,
    target: f32,
    lasts: Duration,
    build: Option<Box<dyn FnOnce(f32) -> AnyElement>>,
}

pub fn tween<E: IntoElement>(id: impl Into<ElementId>, target: f32, lasts: Duration, build: impl FnOnce(f32) -> E + 'static) -> Tween {
    Tween { id: id.into(), target, lasts, build: Some(Box::new(move |at| build(at).into_any_element())) }
}

impl Element for Tween {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, AnyElement) {
        let (at, moves) = id.map_or((self.target, false), |id| {
            window.with_element_state(id, |state: Option<Moving<f32>>, _| {
                let mut state = state.unwrap_or_else(|| Moving::still(self.target));
                state.head_for(self.target, self.lasts);
                (state.now(), state)
            })
        });
        if moves {
            window.request_animation_frame();
        }
        let mut child = self.build.take().map_or_else(|| gpui::Empty.into_any_element(), |build| build(at));
        (child.request_layout(window, cx), child)
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, child: &mut AnyElement, window: &mut Window, cx: &mut App) {
        child.prepaint(window, cx);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, child: &mut AnyElement, (): &mut (), window: &mut Window, cx: &mut App) {
        child.paint(window, cx);
    }
}

// MARK: Text and views that change

/// How far a changing title rolls.
const ROLL: f32 = 7.;

/// Draws one thing while its `key` stays, and moves to the next when the
/// key changes. What it first shows doesn't move.
pub struct Changing<K> {
    id: ElementId,
    key: K,
    lasts: Duration,
    /// Draws the key, and while it replaces another, that one and how much
    /// of the time has passed.
    build: Option<Build<K>>,
}

type Build<K> = Box<dyn FnOnce(&K, Option<(&K, f32)>) -> AnyElement>;

struct ChangeState<K> {
    key: K,
    before: Option<(K, Instant)>,
}

pub fn changing<K, E: IntoElement>(id: impl Into<ElementId>, key: K, lasts: Duration, build: impl FnOnce(&K, Option<(&K, f32)>) -> E + 'static) -> Changing<K> {
    Changing { id: id.into(), key, lasts, build: Some(Box::new(move |key, before| build(key, before).into_any_element())) }
}

/// A count or a title that rolls to its next.
pub fn rolling(id: impl Into<ElementId>, text: impl Into<String>, make: impl Fn(&str) -> Div + 'static) -> Changing<String> {
    changing(id, text.into(), CHANGE, move |now: &String, before: Option<(&String, f32)>| match before {
        None => make(now),
        Some((old, at)) => {
            let at = curve(at);
            gpui::div()
                .relative()
                .child(make(now).relative().top(px(ROLL * (1. - at))).opacity(at))
                .child(make(old).whitespace_nowrap().absolute().left_0().top(px(-ROLL * at)).opacity(1. - at))
        }
    })
}

/// A view that fades in where another was: `key` names which it is.
pub fn swapped(id: impl Into<ElementId>, key: impl Into<String>, lasts: Duration, view: impl Styled + IntoElement + 'static) -> Changing<String> {
    changing(id, key.into(), lasts, move |_, before| match before {
        None => view.into_any_element(),
        Some((_, at)) => view.opacity(curve(at)).into_any_element(),
    })
}

/// How large a checkbox's mark is drawn as it's set.
pub fn pop(at: f32) -> f32 {
    const FRAMES: [(f32, f32); 4] = [(0., 1.), (0.35, 1.18), (0.7, 0.96), (1., 1.)];
    let ix = FRAMES.iter().rposition(|(time, _)| *time <= at).unwrap_or(0).min(2);
    let ((start, from), (end, to)) = (FRAMES[ix], FRAMES[ix + 1]);
    from.blend(to, curve((at - start) / (end - start)))
}

/// A chevron that turns down as what it opens does.
pub fn chevron(id: impl Into<ElementId>, is_open: bool, size: f32, color: Hsla) -> Tween {
    tween(id, if is_open { 1. } else { 0. }, if is_open { ARRIVE } else { LEAVE }, move |at| {
        crate::icons::icon(crate::icons::Icon::ChevronRight, size, color).with_transformation(gpui::Transformation::rotate(gpui::percentage(at * 0.25)))
    })
}

/// The color `at` of the way from one to another.
pub fn mix(from: Hsla, to: Hsla, at: f32) -> Hsla {
    Rgba::from(from).blend(to.into(), at).into()
}

/// `view` beside the sidebar, leaning after it as it hides and before it as
/// it shows, then springing back.
pub fn leaning(is_hidden: bool, view: Div) -> Changing<bool> {
    changing("lean", is_hidden, LEAN, move |is_hidden, before| match before {
        None => view,
        Some((_, at)) => view.relative().left(px(if *is_hidden { NUDGE } else { -NUDGE } * lean(at * LEAN.as_secs_f32()))),
    })
}

/// How far the lean is `seconds` in: out, then back on a spring that goes a
/// little past.
fn lean(seconds: f32) -> f32 {
    if seconds < NUDGE_OUT {
        return curve(seconds / NUDGE_OUT);
    }
    // A spring that takes 0.35 s with a bounce of 0.3.
    let (time, speed, damping) = (seconds - NUDGE_OUT, std::f32::consts::TAU / 0.35, 0.7f32);
    let damped = speed * (1. - damping * damping).sqrt();
    (-damping * speed * time).exp() * ((damped * time).cos() + damping * speed / damped * (damped * time).sin())
}

/// What the model wrote, fading in as it rises; `written` is it, or None
/// while the message is someone's own.
pub fn revealed(id: impl Into<ElementId>, written: Option<String>, rise: f32, view: Div) -> Changing<Option<String>> {
    changing(id, written, REVEAL, move |written, before| match before.filter(|_| written.is_some()) {
        None => view,
        Some((_, at)) => {
            let at = curve(at);
            view.relative().top(px(rise * (1. - at))).opacity(at)
        }
    })
}

/// A light that sweeps over what's being written.
pub fn shimmer(color: Hsla) -> AnyElement {
    use gpui::AnimationExt;
    if crate::style::reduces_motion() {
        return gpui::Empty.into_any_element();
    }
    let side = move |from: Hsla, to: Hsla| gpui::div().h_full().flex_1().bg(gpui::linear_gradient(90., gpui::linear_color_stop(from, 0.), gpui::linear_color_stop(to, 1.)));
    let band = gpui::div().absolute().top_0().h_full().w(gpui::relative(0.5)).flex().child(side(color.opacity(0.), color)).child(side(color, color.opacity(0.)));
    gpui::div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(band.with_animation("shimmer", gpui::Animation::new(Duration::from_millis(1400)).repeat(), |band, at| band.left(gpui::relative(at * 1.5 - 0.5))))
        .into_any_element()
}

// MARK: Selections

/// What shows which of a control's segments is chosen, sliding from one to
/// the next. The control has it as its first child, and the chosen segment
/// has its mark.
pub struct Pill {
    id: ElementId,
    color: Hsla,
    shadows: Vec<gpui::BoxShadow>,
    chosen: Rc<Cell<Option<(usize, Bounds<Pixels>)>>>,
}

impl Pill {
    pub fn new(id: impl Into<ElementId>, color: Hsla, shadows: Vec<gpui::BoxShadow>) -> Self {
        Self { id: id.into(), color, shadows, chosen: Rc::default() }
    }

    /// The mark of the chosen segment, `ix` in the control.
    pub fn mark(&self, ix: usize) -> impl IntoElement + use<> {
        let chosen = self.chosen.clone();
        gpui::canvas(move |bounds, _, _| chosen.set(Some((ix, bounds))), |_, (), _, _| {}).absolute().inset_0()
    }
}

struct PillState {
    ix: usize,
    left: Moving<f32>,
    width: Moving<f32>,
}

impl Element for Pill {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (window.request_layout(covering(), None, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, (): &mut (), _: &mut Window, _: &mut App) {}

    fn paint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, (): &mut (), (): &mut (), window: &mut Window, _: &mut App) {
        let (Some(id), Some((ix, chosen))) = (id, self.chosen.get()) else { return };
        let (left, width) = (f32::from(chosen.left() - bounds.left()), f32::from(chosen.size.width));
        let (left, width, moves) = window.with_element_state(id, |state: Option<PillState>, _| {
            let mut state = state.unwrap_or_else(|| PillState { ix, left: Moving::still(left), width: Moving::still(width) });
            if state.ix != ix {
                state.ix = ix;
                state.left.head_for(left, ARRIVE);
                state.width.head_for(width, ARRIVE);
            } else {
                // The control was laid out anew.
                state.left.to = left;
                state.width.to = width;
            }
            let ((left, moves), (width, _)) = (state.left.now(), state.width.now());
            ((left, width, moves), state)
        });
        if moves {
            window.request_animation_frame();
        }
        let drawn = Bounds { origin: gpui::point(bounds.left() + px(left), chosen.top()), size: gpui::size(px(width), chosen.size.height) };
        let corners = Corners::all(px(width).min(chosen.size.height) / 2.);
        window.paint_drop_shadows(drawn, corners, &self.shadows);
        window.paint_quad(fill(drawn, self.color).corner_radii(corners));
    }
}

impl<K: Clone + PartialEq + 'static> Element for Changing<K> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, AnyElement) {
        let before = id.and_then(|id| {
            window.with_element_state(id, |state: Option<ChangeState<K>>, _| {
                let mut state = state.unwrap_or_else(|| ChangeState { key: self.key.clone(), before: None });
                if state.key != self.key {
                    let old = std::mem::replace(&mut state.key, self.key.clone());
                    state.before = (!crate::style::reduces_motion()).then(|| (old, Instant::now()));
                }
                state.before.take_if(|(_, since)| since.elapsed() >= self.lasts);
                (state.before.clone().map(|(key, since)| (key, since.elapsed().as_secs_f32() / self.lasts.as_secs_f32())), state)
            })
        });
        if before.is_some() {
            window.request_animation_frame();
        }
        let build = self.build.take();
        let mut child = build.map_or_else(|| gpui::Empty.into_any_element(), |build| build(&self.key, before.as_ref().map(|(key, at)| (key, *at))));
        (child.request_layout(window, cx), child)
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, child: &mut AnyElement, window: &mut Window, cx: &mut App) {
        child.prepaint(window, cx);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, child: &mut AnyElement, (): &mut (), window: &mut Window, cx: &mut App) {
        child.paint(window, cx);
    }
}

// MARK: Bars

/// A bar, banner or section that grows in, moving what's below it, and
/// closes up as it goes. It always has its place in its parent, shown or
/// not, so give it a parent that keeps it.
pub struct Bar {
    id: ElementId,
    is_shown: bool,
    content: Option<AnyElement>,
    /// The space its parent leaves between children, which goes with it.
    gap: f32,
}

/// `content` while there is any.
pub fn bar(id: impl Into<ElementId>, content: Option<impl IntoElement>) -> Bar {
    Bar { id: id.into(), is_shown: content.is_some(), content: content.map(stacked), gap: 0. }
}

/// `content`, which stays to fade out once `is_shown` turns off.
pub fn section(id: impl Into<ElementId>, is_shown: bool, content: impl IntoElement) -> Bar {
    Bar { id: id.into(), is_shown, content: Some(stacked(content)), gap: 0. }
}

/// In a box of its own, so its margins count in the bar's height.
fn stacked(content: impl IntoElement) -> AnyElement {
    gpui::div().w_full().flex().flex_col().child(content).into_any_element()
}

impl Bar {
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
}

struct BarState {
    shown: Moving<f32>,
    height: Pixels,
    width: Pixels,
}

/// How much of a bar shows while it grows or closes; None once settled.
type Partly = Option<f32>;

impl Element for Bar {
    type RequestLayoutState = Partly;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Partly) {
        let target = if self.is_shown { 1. } else { 0. };
        let (at, moves, width, height) = id.map_or((target, false, px(0.), px(0.)), |id| {
            window.with_element_state(id, |state: Option<BarState>, _| {
                let mut state = state.unwrap_or_else(|| BarState { shown: Moving::still(target), height: px(0.), width: px(0.) });
                state.shown.head_for(target, if self.is_shown { ARRIVE } else { LEAVE });
                let (at, moves) = state.shown.now();
                ((at, moves, state.width, state.height), state)
            })
        });
        let mut style = Style { flex_shrink: 0., ..Default::default() };
        style.size.width = relative(1.).into();
        if moves {
            window.request_animation_frame();
            let height = self.content.as_mut().map_or(height, |content| {
                content.layout_as_root(gpui::size(gpui::AvailableSpace::Definite(width), gpui::AvailableSpace::MinContent), window, cx).height
            });
            style.size.height = (height * at).into();
            style.margin.bottom = px(-self.gap * (1. - at)).into();
            return (window.request_layout(style, None, cx), Some(at));
        }
        if !self.is_shown {
            self.content = None;
            style.size.height = px(0.).into();
            style.margin.bottom = px(-self.gap).into();
        }
        let child = self.content.as_mut().map(|content| content.request_layout(window, cx));
        style.display = gpui::Display::Flex;
        style.flex_direction = gpui::FlexDirection::Column;
        (window.request_layout(style, child, cx), None)
    }

    fn prepaint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, partly: &mut Partly, window: &mut Window, cx: &mut App) {
        if let Some(id) = id {
            window.with_element_state(id, |state: Option<BarState>, _| {
                let mut state = state.unwrap_or_else(|| BarState { shown: Moving::still(0.), height: px(0.), width: px(0.) });
                state.width = bounds.size.width;
                if partly.is_none() && self.is_shown {
                    state.height = bounds.size.height;
                }
                ((), state)
            });
        }
        let Some(content) = &mut self.content else { return };
        if partly.is_some() {
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| content.prepaint_at(bounds.origin, window, cx));
        } else {
            content.prepaint(window, cx);
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, partly: &mut Partly, (): &mut (), window: &mut Window, cx: &mut App) {
        let Some(content) = &mut self.content else { return };
        if partly.is_some() {
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| content.paint(window, cx));
        } else {
            content.paint(window, cx);
        }
    }
}

// MARK: Rows

/// How a list's rows move as some come and go: the rest slide from where
/// they were, and new ones fade in.
#[derive(Default)]
pub struct Rows {
    /// What the list is of: another repository's rows don't slide.
    scope: String,
    ids: Vec<String>,
    before: std::collections::HashMap<String, usize>,
    since: Option<Instant>,
}

/// More rows changing than this is another list.
const MOST_CHANGED: usize = 40;

impl Rows {
    /// Follows the list's rows, by what names each one.
    pub fn follow<'a>(&mut self, scope: &str, ids: impl ExactSizeIterator<Item = &'a str> + Clone) {
        let is_same_list = self.scope == scope && !self.ids.is_empty();
        if is_same_list && ids.len() == self.ids.len() && ids.clone().eq(self.ids.iter().map(String::as_str)) {
            return;
        }
        let ids: Vec<String> = ids.map(str::to_string).collect();
        let before: std::collections::HashMap<String, usize> = std::mem::take(&mut self.ids).into_iter().enumerate().map(|(ix, id)| (id, ix)).collect();
        let kept = ids.iter().filter(|id| before.contains_key(*id)).count();
        let changed = ids.len().abs_diff(kept) + before.len().abs_diff(kept);
        let moves = is_same_list && kept > 0 && changed > 0 && changed <= MOST_CHANGED && !crate::style::reduces_motion();
        self.since = moves.then(Instant::now);
        self.before = if moves { before } else { Default::default() };
        self.ids = ids;
        self.scope = scope.to_string();
    }

    /// Whether rows are moving, so another frame is needed.
    pub fn moves(&self) -> bool {
        self.since.is_some_and(|since| since.elapsed() < ARRIVE)
    }

    /// Where a row is drawn: how many rows from its place, and how opaque.
    pub fn drawn(&self, id: &str, ix: usize) -> (f32, f32) {
        let Some(since) = self.since.filter(|since| since.elapsed() < ARRIVE) else { return (0., 1.) };
        let at = curve(since.elapsed().as_secs_f32() / ARRIVE.as_secs_f32());
        match self.before.get(id) {
            Some(old) => ((*old as f32 - ix as f32) * (1. - at), 1.),
            None => (0., at),
        }
    }
}

// MARK: Layers

/// A layer over the window that closes by fading: a copy of what it last
/// showed stands in for it as it goes.
pub struct Leaving<T> {
    last: Option<T>,
    since: Option<Instant>,
}

impl<T> Default for Leaving<T> {
    fn default() -> Self {
        Self { last: None, since: None }
    }
}

impl<T: Clone> Leaving<T> {
    /// What to draw in place of `now` once it's gone, and how opaque.
    pub fn stand_in(&mut self, now: Option<&T>) -> Option<(T, f32)> {
        if let Some(now) = now {
            *self = Self { last: Some(now.clone()), since: None };
            return None;
        }
        self.last.as_ref()?;
        let elapsed = self.since.get_or_insert_with(Instant::now).elapsed();
        if elapsed >= LEAVE || crate::style::reduces_motion() {
            *self = Self::default();
            return None;
        }
        let at = curve(elapsed.as_secs_f32() / LEAVE.as_secs_f32());
        self.last.clone().map(|last| (last, 1. - at))
    }
}

/// A layer over the window, fading in; or going, drawn at the opacity left
/// and out of the pointer's reach.
pub struct Layer {
    id: ElementId,
    content: Option<AnyElement>,
    lasts: Duration,
    /// How far it slides, down out of its place.
    travel: f32,
    leaving: Option<f32>,
}

pub fn layer(id: impl Into<ElementId>, content: AnyElement, lasts: Duration, travel: f32, leaving: Option<f32>) -> Layer {
    Layer { id: id.into(), content: Some(content), lasts, travel, leaving }
}

impl Element for Layer {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, AnyElement) {
        let (arrived, moves) = id.map_or((1., false), |id| {
            window.with_element_state(id, |state: Option<Moving<f32>>, _| {
                let state = state.unwrap_or_else(|| {
                    let mut state = Moving::still(0.);
                    state.head_for(1., self.lasts);
                    state
                });
                (state.now(), state)
            })
        });
        if moves || self.leaving.is_some() {
            window.request_animation_frame();
        }
        let shown = self.leaving.unwrap_or(1.) * arrived;
        let content = self.content.take().unwrap_or_else(|| gpui::Empty.into_any_element());
        let slide = px(self.travel * (1. - shown));
        let mut child = gpui::div().absolute().size_full().left_0().top(slide).opacity(shown).child(content).into_any_element();
        (child.request_layout(window, cx), child)
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, child: &mut AnyElement, window: &mut Window, cx: &mut App) {
        // Nothing under an empty mask takes the pointer.
        let unreachable = gpui::ContentMask { bounds: Bounds { origin: bounds.origin, size: gpui::Size::default() } };
        window.with_content_mask(self.leaving.map(|_| unreachable), |window| child.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, child: &mut AnyElement, (): &mut (), window: &mut Window, cx: &mut App) {
        child.paint(window, cx);
    }
}

/// The window's layers as they close.
#[derive(Default)]
pub struct Layers {
    /// The repository they're over: another's closes with it, at once.
    pub scope: std::path::PathBuf,
    /// Whether what's being drawn is a stand-in.
    pub is_leaving: bool,
    pub menu: Leaving<crate::menu::ContextMenu>,
    pub popover: Leaving<crate::home::Popover>,
    pub palette: Leaving<crate::command_palette::Palette>,
    pub sheet: Leaving<crate::branches::Sheet>,
    pub alert: Leaving<crate::branches::Notice>,
    pub toast: Leaving<crate::branches::Notice>,
    pub rail: Leaving<crate::rail::RailSection>,
    pub hint: Leaving<gpui::Point<Pixels>>,
    pub checks: Leaving<(Pixels, u64)>,
    pub sparkle: Leaving<crate::ai::SparkleAt>,
    pub hook: Leaving<gpui::Point<Pixels>>,
    pub fetch: Leaving<gpui::Point<Pixels>>,
    pub composer: Leaving<crate::protection::PopoverAt>,
}

/// One of the window's layers: where what it shows is, and its stand-in.
struct Slot<T: 'static> {
    id: &'static str,
    lasts: Duration,
    travel: f32,
    shown: fn(&mut MainWindow) -> &mut Option<T>,
    leaving: fn(&mut Layers) -> &mut Leaving<T>,
}

impl MainWindow {
    /// The layer `draw` makes, coming, there or going. `is_open` says
    /// whether what's in its place is this layer's.
    fn moving_layer<T: Clone + 'static>(
        &mut self,
        slot: &Slot<T>,
        is_open: bool,
        cx: &mut Context<Self>,
        draw: impl FnOnce(&mut Self, &mut Context<Self>) -> Option<AnyElement>,
    ) -> Option<AnyElement> {
        let now = if is_open { (slot.shown)(self).clone() } else { None };
        let stand_in = (slot.leaving)(&mut self.layers).stand_in(now.as_ref());
        let (content, leaving) = match stand_in {
            None if now.is_none() => return None,
            None => (draw(self, cx)?, None),
            Some((last, opacity)) => {
                let kept = (slot.shown)(self).replace(last);
                self.layers.is_leaving = true;
                let drawn = draw(self, cx);
                self.layers.is_leaving = false;
                *(slot.shown)(self) = kept;
                (drawn?, Some(opacity))
            }
        };
        Some(layer(slot.id, content, slot.lasts, slot.travel, leaving).into_any_element())
    }

    pub(crate) fn hover_color(&self) -> Hsla {
        use crate::style::ThemeExt;
        self.theme.col(self.theme.definition.hover)
    }

    /// Follows the rows of a list of the window's, `scope` naming what it
    /// lists.
    pub(crate) fn follow_rows<'a>(&self, list: &'static str, scope: &str, ids: impl ExactSizeIterator<Item = &'a str> + Clone) {
        let scope = format!("{}\n{scope}", self.repo.path.display());
        self.rows.borrow_mut().entry(list).or_default().follow(&scope, ids);
    }

    /// A list's row where it's drawn now: on its way to its place, or
    /// fading in.
    pub(crate) fn moving_row(&self, list: &'static str, id: &str, ix: usize, height: f32, row: AnyElement) -> AnyElement {
        let (rows, opacity) = self.rows.borrow().get(list).map_or((0., 1.), |r| r.drawn(id, ix));
        if rows == 0. && opacity == 1. {
            return row;
        }
        gpui::div().relative().w_full().top(px(rows * height)).opacity(opacity).child(row).into_any_element()
    }

    /// Whether any list's rows are moving.
    pub(crate) fn rows_move(&self) -> bool {
        self.rows.borrow().values().any(Rows::moves)
    }

    /// Whether to draw a section's rows: while it's open, and as it closes.
    pub(crate) fn draws_section(&self, id: &str, is_open: bool) -> bool {
        is_open || self.closing.as_ref().is_some_and(|(closed, since)| closed == id && since.elapsed() < LEAVE)
    }

    /// Closes at once what was over another repository.
    pub(crate) fn follow_layers(&mut self) {
        if self.layers.scope != self.repo.path {
            self.layers = Layers { scope: self.repo.path.clone(), ..Default::default() };
        }
    }

    pub(crate) fn moving_menu(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let slot = Slot { id: "menu-layer", lasts: MENU_ARRIVE, travel: 0., shown: |m| &mut m.menu, leaving: |l| &mut l.menu };
        self.moving_layer(&slot, true, cx, |this, cx| this.menu_layer(window, cx))
    }

    pub(crate) fn moving_popover(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let slot = Slot { id: "popover-layer", lasts: ARRIVE, travel: SETTLE, shown: |m| &mut m.popover, leaving: |l| &mut l.popover };
        self.moving_layer(&slot, true, cx, |this, cx| this.popover_layer(cx))
    }

    pub(crate) fn moving_palette(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let slot = Slot { id: "palette-layer", lasts: ARRIVE, travel: SETTLE, shown: |m| &mut m.palette, leaving: |l| &mut l.palette };
        self.moving_layer(&slot, true, cx, |this, cx| this.palette_layer(cx))
    }

    pub(crate) fn moving_sheet(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Git's questions are drawn in the sheet's place.
        if self.shows_prompt() {
            return self.sheet_layer(cx).map(|content| layer("prompt-layer", content, ARRIVE, 0., None).into_any_element());
        }
        let slot = Slot { id: "sheet-layer", lasts: ARRIVE, travel: 0., shown: |m| &mut m.repo.sheet, leaving: |l| &mut l.sheet };
        self.moving_layer(&slot, true, cx, |this, cx| this.sheet_layer(cx))
    }

    pub(crate) fn moving_alert(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let is_open = self.repo.sheet.is_none() && self.repo.notice.as_ref().is_some_and(crate::branches::Notice::is_error);
        let slot = Slot { id: "alert-layer", lasts: ARRIVE, travel: 0., shown: |m| &mut m.repo.notice, leaving: |l| &mut l.alert };
        self.moving_layer(&slot, is_open, cx, |this, cx| this.alert_layer(cx))
    }

    pub(crate) fn moving_toast(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let is_open = self.repo.notice.as_ref().is_some_and(|n| !n.is_error());
        if !is_open {
            self.forget_toast();
        }
        let slot = Slot { id: "toast-layer", lasts: ARRIVE, travel: TOAST_TRAVEL, shown: |m| &mut m.repo.notice, leaving: |l| &mut l.toast };
        self.moving_layer(&slot, is_open, cx, |this, cx| this.toast_layer(cx))
    }

    pub(crate) fn moving_rail_popover(&mut self, s: &crate::repo::RepoSnapshot, cx: &mut Context<Self>) -> Option<AnyElement> {
        let slot = Slot { id: "rail-layer", lasts: ARRIVE, travel: 0., shown: |m| &mut m.rail_popover, leaving: |l| &mut l.rail };
        self.moving_layer(&slot, true, cx, |this, cx| this.rail_popover_layer(s, cx))
    }

    /// The cards that open from a control: a pull request's checks, the
    /// model's, a hook's output, why a fetch failed, and the composer's.
    pub(crate) fn moving_cards(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let checks = Slot { id: "checks-card", lasts: ARRIVE, travel: SETTLE, shown: |m| &mut m.repo.pull.popover, leaving: |l| &mut l.checks };
        let sparkle = Slot { id: "sparkle-card", lasts: ARRIVE, travel: -SETTLE, shown: |m| &mut m.ai.popover, leaving: |l| &mut l.sparkle };
        let hook = Slot { id: "hook-card", lasts: ARRIVE, travel: -SETTLE, shown: |m| &mut m.repo.hook.output_at, leaving: |l| &mut l.hook };
        let fetch = Slot { id: "fetch-card", lasts: ARRIVE, travel: SETTLE, shown: |m| &mut m.repo.syncing.failure_at, leaving: |l| &mut l.fetch };
        let composer = Slot { id: "composer-card", lasts: ARRIVE, travel: -SETTLE, shown: |m| &mut m.repo.protection.popover, leaving: |l| &mut l.composer };
        [
            self.moving_layer(&checks, true, cx, |this, cx| this.checks_popover(window, cx)),
            self.moving_layer(&sparkle, true, cx, |this, cx| this.sparkle_popover(window, cx)),
            self.moving_layer(&hook, true, cx, |this, cx| this.hook_output(window, cx)),
            self.moving_layer(&fetch, true, cx, |this, cx| this.fetch_failure_card(window, cx)),
            self.moving_layer(&composer, true, cx, |this, cx| this.composer_popover(window, cx)),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    pub(crate) fn moving_hint(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let slot = Slot { id: "hint-layer", lasts: ARRIVE, travel: 0., shown: |m| &mut m.repo.whitespace_hint, leaving: |l| &mut l.hint };
        self.moving_layer(&slot, true, cx, |this, cx| this.whitespace_hint_layer(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curve_eases_out_without_turning_back() {
        let heights: Vec<f32> = (0..=20).map(|i| curve(i as f32 / 20.)).collect();
        assert_eq!((heights[0], heights[20]), (0., 1.));
        assert!(heights.windows(2).all(|w| w[0] <= w[1]), "{heights:?}");
        assert!(heights[10] > 0.8, "{heights:?}");
    }

    #[test]
    fn the_cards_lean_and_come_back() {
        assert!(lean(0.) == 0. && lean(NUDGE_OUT) > 0.99 && lean(LEAN.as_secs_f32()).abs() < 0.01);
        assert!((0..60).any(|i| lean(i as f32 / 100.) < 0.), "the spring goes past");
    }

    #[test]
    fn a_fade_turned_around_starts_from_where_it_was() {
        let mut moving = Moving { from: 0., to: 1., since: Instant::now() - Duration::from_millis(40), lasts: Duration::from_millis(80) };
        let before = moving.now().0;
        moving.head_for(0., Duration::from_secs(100));
        assert!((moving.from - before).abs() < 0.2 && moving.to == 0., "{before} {}", moving.from);
    }

    #[test]
    fn rows_slide_from_where_they_were_and_new_ones_fade_in() {
        let mut rows = Rows::default();
        rows.follow("a", ["one", "two", "three"].into_iter());
        assert!(!rows.moves());
        rows.follow("a", ["new", "one", "three"].into_iter());
        if crate::style::reduces_motion() {
            return;
        }
        assert!(rows.moves());
        assert!(rows.drawn("one", 1).0 < 0. && rows.drawn("three", 2).0 == 0. && rows.drawn("new", 0).1 < 1.);
        // Another repository's list is there at once.
        rows.follow("b", ["one", "new"].into_iter());
        assert!(!rows.moves() && rows.drawn("one", 0) == (0., 1.));
    }

    #[test]
    fn a_closed_layer_stands_in_until_it_has_faded() {
        let mut leaving = Leaving::default();
        assert!(leaving.stand_in(Some(&"sheet")).is_none());
        if crate::style::reduces_motion() {
            return;
        }
        assert_eq!(leaving.stand_in(None).map(|(last, _)| last), Some("sheet"));
        leaving.since = Some(Instant::now() - LEAVE);
        assert!(leaving.stand_in(None).is_none() && leaving.stand_in(None).is_none());
    }
}
