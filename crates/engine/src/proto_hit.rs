//! What a finger reaches: hit-testing a simulated prototype state the way the player does.
//!
//! A scenario step names its layer, so it says what the prototype would do *if* that layer took
//! the gesture. Whether a pointer over that layer reaches it is another question: another
//! interactive layer may lie over it, an overlay may be open, the device's screen or a frame may
//! cut it off, or it may have to be scrolled to first. [`probe`] answers it for one layer in one
//! state ([`Sim`]): it lays the screen out as the player shows it, takes a point on the layer and
//! asks which layer the player would give the input to.
//!
//! The rules are the player's own code, not a second version of them: the layout is
//! [`proto_view::lay_out`] and [`proto_view::show`], an overlay sits where
//! [`proto_view::overlay_rect`] says, the hotspots are [`proto_run::hotspots`] and the one that
//! takes the input is [`proto_view::receiver`]'s; the player (`ui-egui`'s `present`) calls the
//! same functions, and its tests press real pointer events at the same points
//! (`present/hit_parity_tests.rs`).
//!
//! What follows from those rules, and a report never blurs:
//!
//! - Only a layer with an interaction for the gesture takes it. A layer that merely paints over a
//!   button (a picture, a scrim drawn as a rectangle) lets the click through; it is listed as
//!   drawn above, never as a blocker.
//! - One missed point says nothing about the rest of the layer. Hotspots are upright boxes, so
//!   how much of a layer is reached is worked out exactly ([`Reach`]), and a layer is reported as
//!   covered only when no point of it is reached.
//! - Nothing here sends a pointer event. A report is geometry worked out by the player's rules
//!   (`method: "geometry"`), and what it leaves out is listed ([`LIMITS`]).

use std::collections::HashMap;

use figcraft_doc::design::{Gesture, StepAction};
use figcraft_doc::proto::{PrototypeSettings, ScrollPosition};
use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_geom::{Point, Rect, Vec2, transform_rect_bbox};
use serde::Serialize;
use serde_json::{Value, json};

use crate::proto_sim::{Sim, State, gesture_name, trigger_of};
use crate::{proto_run, proto_view};

#[cfg(test)]
pub(crate) mod tests;

/// What a hit test doesn't look at, said with every report.
pub const LIMITS: [&str; 6] = [
    "worked out from the layout by the player's own rules; no pointer event was sent and nobody watched",
    "each screen is taken as it opens, scrolled to its top, and scrolled only as far as the tested layer needs",
    "hotspots are upright boxes: a rotated, round or oddly shaped layer takes a click anywhere in its bounding box, as in the player",
    "what the pointer sets off on its way (while hovering, mouse enter, mouse down) isn't played before the gesture",
    "a transition in progress, and the time a delayed trigger takes, aren't looked at",
    "without a device the window is taken as big enough for the whole frame",
];

/// The most hotspots over one layer that its reach is worked out for.
const MAX_OVER: usize = 128;
/// The most layers drawn above the tested point that a report lists.
const MAX_ABOVE: usize = 5;
/// Where along what shows a scrolled-to layer is put, one try after another: at the top, in the
/// middle, at the end, then between them (a fixed bar may cover one place and not another).
const SCROLL_TRIES: [f64; 5] = [0.0, 0.5, 1.0, 0.25, 0.75];

/// How the prototype is looked at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// The screen's size, instead of the page's device (`None`: the device, else the frame's own
    /// size).
    pub viewport: Option<(f64, f64)>,
    /// The scroll offsets of the frames, when given (else each frame is at its top, and scrolled
    /// when the layer can't be reached there).
    pub scroll: Option<HashMap<NodeId, (f64, f64)>>,
}

/// A point to test.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    /// Page units from the top-left of the screen that shows the prototype.
    Screen(f64, f64),
    /// Page units from the top-left of what the layer covers on the screen.
    Layer(f64, f64),
}

/// How sure a report is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// The tested point reaches the layer.
    Verified,
    /// It doesn't, and the report says what is in the way.
    Contradicted,
    /// Not settled: what was tried missed, and something wasn't tried.
    Inconclusive,
    /// The question isn't one this can answer.
    Unsupported,
}

/// Why, as a stable code (the message says it in words; a UI translates by the code).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// The tested point reaches it.
    Reached,
    /// Its middle doesn't, another part of it does.
    PartlyCovered,
    /// Only once the screen is scrolled.
    AfterScroll,
    /// Another layer takes the input and does the same thing.
    SameOutcome,
    /// The point given misses it (the rest of the layer is in `reach`).
    PointMissed,
    /// Other interactive layers take the input everywhere on it.
    Covered,
    /// They do at every scroll position tried, but they don't move with it.
    CoveredWhereTried,
    /// It lies behind an open overlay.
    UnderOverlay,
    /// It is outside what the screen or a clipping frame shows, and nothing scrolls it in.
    OffScreen,
    /// The open overlay covers the whole screen: there is no outside to click.
    NoOutside,
    /// The layer is hidden, gone or on another screen.
    NotShowing,
    /// Nothing on the layer or around it reacts to the gesture.
    NoReaction,
    /// The step isn't made with a pointer on a layer, or its direction matters (a drag).
    NotAPointerTest,
    /// Too many hotspots lie over it.
    TooManyLayers,
}

/// A layer in a report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Named {
    pub id: NodeId,
    pub name: String,
}

/// How a layer that takes the input relates to the one meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Relation {
    /// It is inside the layer meant (a button on a card).
    Inside,
    /// It holds the layer meant.
    Around,
    /// It lies over it.
    Over,
    /// It is the open overlay, or a layer in it.
    Overlay,
}

/// What takes the input instead, and over how much of the layer.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Blocker {
    #[serde(flatten)]
    pub layer: Named,
    pub relation: Relation,
    /// The part of what shows of the layer that this takes, 0 to 1.
    pub share: f64,
}

/// One point as it was tested.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tested {
    /// Page units from the top-left of the screen that shows the prototype.
    pub screen: [f64; 2],
    /// Page units from the top-left of what shows of the layer.
    pub in_layer: [f64; 2],
    /// The same place in the layer's own coordinates, as it lies on the canvas: unscrolled, and
    /// wherever a screen of another size puts the layer. To point at it in the design.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local: Option<[f64; 2]>,
    /// The layer that takes the input there (`None`: nothing does).
    pub receiver: Option<Named>,
    /// It is the one meant.
    pub reached: bool,
}

/// How much of a layer is reached.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reach {
    /// The part of what shows of the layer where the input reaches it, 0 to 1.
    pub fraction: f64,
    /// The largest upright box of it that is reached: `[x, y, width, height]` on the screen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free: Option<[f64; 4]>,
}

/// What shows after an input.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct After {
    pub screen: Named,
    pub overlays: Vec<Named>,
}

/// The answer for one layer in one state.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub verdict: Verdict,
    pub reason: Reason,
    pub message: String,
    pub gesture: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<Named>,
    /// The layer whose interaction the gesture is meant to set off: the target, or the nearest
    /// layer around it that reacts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expects: Option<Named>,
    /// The points tested, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tested: Vec<Tested>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reach: Option<Reach>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blockers: Vec<Blocker>,
    /// Layers painted over the tested point that let the input through.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub drawn_above: Vec<Named>,
    /// What shows of the target on the screen: `[x, y, width, height]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<[f64; 4]>,
    /// The screen or overlay the target is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<Named>,
    pub viewport: Viewport,
    /// How far frames were scrolled for the answer.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scroll: Vec<Scrolled>,
    /// What the gesture is meant to lead to, and what the tested point leads to when that is
    /// something else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<After>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<After>,
}

/// The size of the screen that shows the prototype, and where it comes from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Viewport {
    pub width: f64,
    pub height: f64,
    /// `given`, `device` (the page's prototype device) or `frame` (no device: the frame itself).
    pub source: &'static str,
}

/// A frame scrolled to `(x, y)`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Scrolled {
    pub frame: NodeId,
    pub x: f64,
    pub y: f64,
}

fn named(doc: &Document, id: NodeId) -> Named {
    Named { id, name: doc.node(id).map(|n| n.name.clone()).unwrap_or_default() }
}

fn quoted(n: &Named) -> String {
    format!("`{}` ({})", crate::error::prose(&n.name), n.id)
}

fn xywh(r: Rect) -> [f64; 4] {
    [r.x0, r.y0, r.width(), r.height()].map(tidy)
}

/// A coordinate to a hundredth of a unit: enough to point with, and the same on every machine.
fn tidy(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn shows(r: Rect) -> bool {
    r.width() > 0.0 && r.height() > 0.0
}

/// A prototype state laid out for the screen that shows it.
struct Stage {
    /// Laid out as the player lays it out, without scroll offsets.
    laid: Document,
    screen: NodeId,
    /// The size of what shows the prototype (page units): the device's screen, else the frame.
    size: (f64, f64),
    source: &'static str,
    /// The open overlay on top: its frame, where it sits and whether a click outside closes it.
    overlay: Option<(NodeId, Rect, bool)>,
}

/// One scroll position of a [`Stage`].
struct View {
    doc: Document,
    /// Page units of the screen's frame → the screen that shows it.
    on_screen: Vec2,
    /// What the frame may draw into (`None`: no device, so nothing cuts it).
    cut: Option<Rect>,
    /// The hotspots of what takes input (the top overlay, else the frame), bottom-most first, on
    /// the screen.
    hot: Vec<(NodeId, Rect)>,
}

/// What takes an input at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Taken {
    /// The layer and its interaction.
    Layer(NodeId, usize),
    /// It lands outside the open overlay, which it closes.
    Closes(NodeId),
    /// It lands outside the open overlay, which keeps it from what is behind.
    Swallowed(NodeId),
    Nothing,
}

impl Stage {
    fn new(sim: &Sim, look: &Look) -> Option<Stage> {
        let screen = sim.screen();
        let page = sim.document().page_of(screen);
        let sized = |d: &mut Document| {
            if let (Some((w, h)), Some(NodeKind::Page { prototype, .. })) = (look.viewport, page.and_then(|p| d.node_mut(p)).map(|n| &mut n.kind)) {
                prototype.device = PrototypeSettings::CUSTOM_DEVICE.into();
                prototype.custom_size = [w, h];
            }
        };
        let settings = {
            let mut s = proto_view::page_settings(sim.document(), screen);
            if let Some((w, h)) = look.viewport {
                s.device = PrototypeSettings::CUSTOM_DEVICE.into();
                s.custom_size = [w, h];
            }
            s
        };
        let device = settings.device().map(|d| (d.width, d.height));
        let laid = match device.filter(|_| settings.responsive) {
            // The prototype lays its frame out for the screen, as the player's copy does.
            Some(size) => {
                let mut design = sim.dressed_design().into_owned();
                sized(&mut design);
                proto_view::lay_out(&design, screen, Some(size))
            }
            None => {
                let mut d = sim.document().clone();
                sized(&mut d);
                d
            }
        };
        let frame = laid.world_bounds(screen)?;
        let size = device.unwrap_or((frame.width(), frame.height()));
        let source = match (look.viewport, device) {
            (Some(_), _) => "given",
            (None, Some(_)) => "device",
            (None, None) => "frame",
        };
        let mut stage = Stage { laid, screen, size, source, overlay: None };
        if let Some(o) = sim.overlays().last() {
            let b = stage.laid.world_bounds(o.id)?;
            let shift = stage.shift(&stage.laid)?;
            let at = proto_view::OverlayPlace { position: o.position, anchor_to: o.anchor_to, anchor: o.anchor.map(|a| a + shift), offset: o.offset };
            stage.overlay = Some((o.id, proto_view::overlay_rect(stage.bounds(), (b.width(), b.height()), at), o.close_on_outside));
        }
        Some(stage)
    }

    fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, self.size.0, self.size.1)
    }

    /// From page units of the frame to the screen: the frame sits in its middle, as the player
    /// places it.
    fn shift(&self, shown: &Document) -> Option<Vec2> {
        let mut fb = shown.world_bounds(self.screen)?;
        if let Some((w, h)) = proto_view::viewport(shown, self.screen) {
            fb = Rect::new(fb.x0, fb.y0, fb.x0 + w, fb.y0 + h);
        }
        Some(Vec2::new((self.size.0 - fb.width()) / 2.0 - fb.x0, (self.size.1 - fb.height()) / 2.0 - fb.y0))
    }

    /// What takes input: the overlay on top, else the screen.
    fn active(&self) -> NodeId {
        self.overlay.map_or(self.screen, |(id, ..)| id)
    }

    fn view(&self, scroll: &HashMap<NodeId, (f64, f64)>) -> Option<View> {
        let doc = proto_view::show(&self.laid, self.screen, scroll);
        let on_screen = self.shift(&doc)?;
        let cut = (self.source != "frame").then(|| self.bounds());
        let mut v = View { doc, on_screen, cut, hot: Vec::new() };
        let root = self.active();
        v.hot = proto_run::hotspots(&v.doc, root).into_iter().filter_map(|(id, r)| Some((id, self.placed(&v, root, r)?))).collect();
        Some(v)
    }

    /// What shows on the screen of `r` (page units, in root `root`: the screen or the overlay on
    /// top).
    fn placed(&self, v: &View, root: NodeId, r: Rect) -> Option<Rect> {
        let r = match self.overlay.filter(|(id, ..)| *id == root) {
            Some((id, at, _)) => {
                let own = v.doc.world_bounds(id)?;
                (r + Vec2::new(at.x0 - own.x0, at.y0 - own.y0)).intersect(self.bounds())
            }
            None => {
                let r = r + v.on_screen;
                v.cut.map_or(r, |c| c.intersect(r))
            }
        };
        shows(r).then_some(r)
    }

    /// The page point of `root` that shows at `q` (the inverse of [`Self::placed`]).
    fn page_point(&self, v: &View, root: NodeId, q: Point) -> Option<Point> {
        match self.overlay.filter(|(id, ..)| *id == root) {
            Some((id, at, _)) => Some(q + (v.doc.world_bounds(id)?.origin() - at.origin())),
            None => Some(q - v.on_screen),
        }
    }

    /// What shows of `id` on the screen.
    fn area(&self, v: &View, root: NodeId, id: NodeId) -> Option<Rect> {
        let (_, r) = proto_run::shown_layers(&v.doc, root).into_iter().find(|(l, _)| *l == id)?;
        self.placed(v, root, r)
    }

    /// What takes `gesture` at `q` (the player's `input`).
    fn taken(&self, v: &View, q: Point, gesture: Gesture) -> Taken {
        let want = trigger_of(gesture);
        let outside = self.overlay.filter(|(_, r, _)| !over(r, q));
        // Pressing outside the overlay on top closes it, or does nothing.
        match (outside, gesture) {
            (Some((id, _, true)), Gesture::Click | Gesture::MouseUp | Gesture::MouseDown | Gesture::Press | Gesture::Drag) => {
                return Taken::Closes(id);
            }
            (Some((id, _, false)), Gesture::MouseDown | Gesture::Press) => return Taken::Swallowed(id),
            _ => {}
        }
        let under = proto_view::hits(&v.hot, |r| over(r, q));
        match (proto_view::receiver(&v.doc, &under, |t| *t == want), outside) {
            (Some((id, k, _)), _) => Taken::Layer(id, k),
            (None, Some((id, ..))) => Taken::Swallowed(id),
            (None, None) => Taken::Nothing,
        }
    }

    /// Where each frame around `id` that scrolls would be, with `id` put `along` (0 to 1) what
    /// shows of the innermost and each of those frames put the same way in the next; the same
    /// walk as the player's "scroll to".
    fn scrolled_to(&self, id: NodeId, along: f64) -> HashMap<NodeId, (f64, f64)> {
        let doc = &self.laid;
        let mut out = HashMap::new();
        let mut target = id;
        for f in doc.ancestors(id) {
            let (rx, ry) = proto_view::range(doc, self.screen, f);
            if rx <= 0.0 && ry <= 0.0 {
                continue;
            }
            let (Some(tn), Some(fnode)) = (doc.node(target), doc.node(f)) else { break };
            let b = transform_rect_bbox(doc.world_transform(f).inverse() * doc.world_transform(target), tn.local_rect());
            let (vw, vh) = proto_view::viewport(doc, f).filter(|_| f == self.screen).unwrap_or((fnode.width, fnode.height));
            let put = |lo: f64, len: f64, view: f64| lo - (view - len).max(0.0) * along;
            out.insert(f, proto_view::clamp_scroll((put(b.x0, b.width(), vw), put(b.y0, b.height(), vh)), (rx, ry)));
            target = f;
        }
        out
    }

    /// The innermost frame around `id` that scrolls.
    fn scroller(&self, id: NodeId) -> Option<NodeId> {
        self.laid.ancestors(id).into_iter().find(|f| proto_view::range(&self.laid, self.screen, *f) != (0.0, 0.0))
    }

    /// Whether `other` keeps its place over `id` however the frames around `id` scroll: both are
    /// in the same scrolled content.
    fn moves_with(&self, id: NodeId, other: NodeId) -> bool {
        let Some(f) = self.scroller(id) else { return true };
        // The child of the frame that holds a layer: fixed and sticky ones stay behind.
        let held = |l: NodeId| std::iter::once(l).chain(self.laid.ancestors(l)).take_while(|a| *a != f).last();
        let scrolls = |l: NodeId| held(l).and_then(|c| self.laid.node(c)).is_some_and(|n| n.scroll_position == ScrollPosition::Scrolls);
        self.laid.is_ancestor(f, other) && scrolls(id) && scrolls(other)
    }
}

/// Whether point `q` is on `r`, edges included (as the player's boxes hold their edges).
fn over(r: &Rect, q: Point) -> bool {
    r.x0 <= q.x && q.x <= r.x1 && r.y0 <= q.y && q.y <= r.y1
}

/// Who takes the input over a layer: each taker with its part (0 to 1).
type Takers = Vec<(Taken, f64)>;

/// How the input lands across `area`: the part each taker gets, and the largest box where `meant`
/// does. Hotspots are upright boxes, so between their edges the answer is the same everywhere:
/// one point per cell settles it. `None` with more than [`MAX_OVER`] of them.
fn spread(stage: &Stage, v: &View, area: Rect, gesture: Gesture, meant: NodeId) -> Option<(Takers, Option<Rect>)> {
    let boxes: Vec<Rect> =
        v.hot.iter().map(|(_, r)| *r).chain(stage.overlay.map(|(_, r, _)| r)).map(|r| r.intersect(area)).filter(|r| shows(*r)).collect();
    if boxes.len() > MAX_OVER {
        return None;
    }
    let edges = |lo: f64, hi: f64, all: Vec<f64>| {
        let mut e: Vec<f64> = all.into_iter().chain([lo, hi]).filter(|x| x.is_finite() && (lo..=hi).contains(x)).collect();
        e.sort_by(f64::total_cmp);
        e.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        e
    };
    let xs = edges(area.x0, area.x1, boxes.iter().flat_map(|r| [r.x0, r.x1]).collect());
    let ys = edges(area.y0, area.y1, boxes.iter().flat_map(|r| [r.y0, r.y1]).collect());
    let spans = |e: &[f64]| -> Vec<(f64, f64)> { e.iter().copied().zip(e.iter().copied().skip(1)).collect() };
    let (cols, rows) = (spans(&xs), spans(&ys));
    let mut takers = Takers::new();
    // For each column, where the free run ending in the row above began.
    let mut since: Vec<Option<f64>> = vec![None; cols.len()];
    let mut free: Option<Rect> = None;
    for (y0, y1) in rows {
        for ((x0, x1), top) in cols.iter().zip(since.iter_mut()) {
            let t = stage.taken(v, Point::new((x0 + x1) / 2.0, (y0 + y1) / 2.0), gesture);
            let part = (x1 - x0) * (y1 - y0) / area.area();
            match takers.iter_mut().find(|(k, _)| *k == t) {
                Some((_, sum)) => *sum += part,
                None => takers.push((t, part)),
            }
            *top = if matches!(t, Taken::Layer(id, _) if id == meant) { Some(top.unwrap_or(y0)) } else { None };
        }
        // The largest box whose bottom edge is this row's.
        for i in 0..cols.len() {
            let mut highest = f64::NEG_INFINITY;
            for ((x0, _), ((_, x1), top)) in
                std::iter::repeat_n(cols.get(i).copied().unwrap_or_default(), cols.len()).zip(cols.iter().zip(&since).skip(i))
            {
                let Some(top) = top else { break };
                highest = highest.max(*top);
                let r = Rect::new(x0, highest, *x1, y1);
                if free.is_none_or(|f| r.area() > f.area()) {
                    free = Some(r);
                }
            }
        }
    }
    Some((takers, free))
}

/// How much a probe works out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    /// The verdict, and when the layer isn't reached what is in the way: a layer whose middle is
    /// reached at once needs no more.
    Quick,
    /// How much of the layer is reached, and what is painted over it, in every case.
    Full,
}

/// The tries of one scroll position.
struct Try {
    view: View,
    scroll: HashMap<NodeId, (f64, f64)>,
    area: Option<Rect>,
    tested: Vec<(Point, Taken)>,
    takers: Takers,
    free: Option<Rect>,
    /// The whole layer was worked out ([`spread`]).
    whole: bool,
}

/// The probe of one layer.
struct Probe<'a> {
    sim: &'a Sim,
    stage: Stage,
    gesture: Gesture,
    target: NodeId,
    /// The layer whose interaction is meant to run.
    meant: NodeId,
    /// The screen or overlay the target is on.
    root: NodeId,
}

impl Probe<'_> {
    fn reached(&self, t: Taken) -> bool {
        matches!(t, Taken::Layer(id, _) if id == self.meant)
    }

    fn attempt(&self, scroll: HashMap<NodeId, (f64, f64)>, at: Option<At>, detail: Detail) -> Option<Try> {
        let view = self.stage.view(&scroll)?;
        let area = self.stage.area(&view, self.root, self.target);
        let mut t = Try { view, scroll, area, tested: Vec::new(), takers: Vec::new(), free: None, whole: false };
        let point = match (at, area) {
            (Some(At::Screen(x, y)), _) => Some(Point::new(x, y)),
            (Some(At::Layer(x, y)), Some(a)) => Some(Point::new(a.x0 + x, a.y0 + y)),
            (None, Some(a)) => Some(a.center()),
            (_, None) => None,
        };
        let mut hit = false;
        if let Some(q) = point {
            let taken = self.stage.taken(&t.view, q, self.gesture);
            hit = self.reached(taken);
            t.tested.push((q, taken));
        }
        if let Some(a) = area
            && !(hit && detail == Detail::Quick)
            && let Some((takers, free)) = spread(&self.stage, &t.view, a, self.gesture, self.meant)
        {
            (t.takers, t.free, t.whole) = (takers, free, true);
            // The middle missed: the roomiest place that doesn't.
            if at.is_none()
                && !hit
                && let Some(f) = free
            {
                let taken = self.stage.taken(&t.view, f.center(), self.gesture);
                t.tested.push((f.center(), taken));
            }
        }
        Some(t)
    }

    /// The verdict of a try, before scrolling is considered.
    fn settle(&self, t: &Try, given: bool) -> (Verdict, Reason) {
        let last = t.tested.last().map(|(_, taken)| *taken);
        match last {
            Some(taken) if self.reached(taken) => match t.tested.len() {
                1 => (Verdict::Verified, Reason::Reached),
                _ => (Verdict::Verified, Reason::PartlyCovered),
            },
            _ if self.root != self.stage.active() => (Verdict::Contradicted, Reason::UnderOverlay),
            _ if given => (Verdict::Contradicted, Reason::PointMissed),
            None => (Verdict::Contradicted, Reason::OffScreen),
            Some(_) if !t.whole => (Verdict::Inconclusive, Reason::TooManyLayers),
            Some(_) => (Verdict::Contradicted, Reason::Covered),
        }
    }

    fn relation(&self, id: NodeId) -> Relation {
        let doc = &self.stage.laid;
        if self.stage.overlay.is_some_and(|(o, ..)| (o == id || doc.is_ancestor(o, id)) && self.root != o) {
            Relation::Overlay
        } else if doc.is_ancestor(self.meant, id) {
            Relation::Inside
        } else if doc.is_ancestor(id, self.meant) {
            Relation::Around
        } else {
            Relation::Over
        }
    }

    /// What takes the input instead of the layer meant, the largest part first.
    fn blockers(&self, t: &Try) -> Vec<Blocker> {
        let mut out: Vec<Blocker> = Vec::new();
        let one = t.tested.first().map(|(_, taken)| (*taken, 1.0));
        let takers = if t.whole { t.takers.clone() } else { one.into_iter().collect() };
        for (taken, share) in takers {
            let id = match taken {
                Taken::Layer(id, _) if id != self.meant => id,
                Taken::Closes(id) | Taken::Swallowed(id) => id,
                _ => continue,
            };
            match out.iter_mut().find(|b| b.layer.id == id) {
                Some(b) => b.share += share,
                None => out.push(Blocker { layer: named(&t.view.doc, id), relation: self.relation(id), share }),
            }
        }
        out.iter_mut().for_each(|b| b.share = tidy(b.share).min(1.0));
        out.sort_by(|a, b| b.share.total_cmp(&a.share).then(a.layer.id.cmp(&b.layer.id)));
        out
    }

    /// Layers painted over `q` in front of the layer meant that let the input through.
    fn drawn_above(&self, v: &View, q: Point) -> Vec<Named> {
        let doc = &v.doc;
        let layers = proto_run::shown_layers(doc, self.root);
        let Some(at) = layers.iter().position(|(id, _)| *id == self.target) else { return Vec::new() };
        let paints = |id: NodeId| {
            doc.node(id).is_some_and(|n| n.opacity > 0.0 && (n.fills.iter().any(|p| p.visible && p.opacity > 0.0) || n.has_visible_stroke()))
        };
        let family = |id: NodeId| id == self.meant || doc.is_ancestor(self.meant, id) || doc.is_ancestor(self.target, id);
        let hot = |id: NodeId| v.hot.iter().any(|(h, _)| *h == id);
        layers
            .iter()
            .skip(at + 1)
            .filter(|(id, _)| !family(*id) && !hot(*id) && paints(*id))
            .filter(|(_, r)| self.stage.placed(v, self.root, *r).is_some_and(|r| over(&r, q)))
            .take(MAX_ABOVE)
            .map(|(id, _)| named(doc, *id))
            .collect()
    }

    /// The state `taken` leads to.
    fn outcome(&self, taken: Taken) -> Sim {
        let mut s = self.sim.clone();
        match taken {
            Taken::Layer(node, _) => {
                s.step(&StepAction::Gesture { node, gesture: self.gesture });
            }
            Taken::Closes(_) => {
                s.step(&StepAction::ClickOutside);
            }
            Taken::Swallowed(_) | Taken::Nothing => {}
        }
        s
    }
}

fn after(s: &State) -> After {
    After {
        screen: Named { id: s.screen, name: s.screen_name.clone() },
        overlays: s.overlays.iter().map(|o| Named { id: o.id, name: o.name.clone() }).collect(),
    }
}

/// A report that says only why there is none.
fn no_answer(sim: &Sim, stage: Option<&Stage>, gesture: &str, target: Option<NodeId>, verdict: Verdict, reason: Reason, message: String) -> Report {
    let viewport = stage.map_or(Viewport { width: 0.0, height: 0.0, source: "frame" }, viewport_of);
    Report {
        verdict,
        reason,
        message,
        gesture: gesture.to_string(),
        target: target.map(|t| named(sim.document(), t)),
        expects: None,
        tested: Vec::new(),
        reach: None,
        blockers: Vec::new(),
        drawn_above: Vec::new(),
        area: None,
        frame: Some(named(sim.document(), sim.active_root())),
        viewport,
        scroll: Vec::new(),
        expected: None,
        actual: None,
    }
}

fn viewport_of(s: &Stage) -> Viewport {
    Viewport { width: tidy(s.size.0), height: tidy(s.size.1), source: s.source }
}

/// Whether a pointer over `target` reaches the layer that `gesture` is meant for, in the state
/// `sim` is in; the simulator doesn't change. `at` tests one point (the answer is then about that
/// point); without it the layer's middle is tested, and when that misses, whether any other part
/// of it is reached.
pub fn probe(sim: &Sim, target: NodeId, gesture: Gesture, at: Option<At>, look: &Look, detail: Detail) -> Report {
    let name = gesture_name(gesture);
    let doc = sim.document();
    let Some(stage) = Stage::new(sim, look) else {
        return no_answer(sim, None, name, Some(target), Verdict::Unsupported, Reason::NotShowing, "the screen has no size".into());
    };
    let unsupported = |reason, message| no_answer(sim, Some(&stage), name, Some(target), Verdict::Unsupported, reason, message);
    let t = quoted(&named(doc, target));
    if gesture == Gesture::Drag {
        return unsupported(Reason::NotAPointerTest, format!("whether a drag on {t} is taken depends on its direction, which a step doesn't say"));
    }
    // The screen or overlay it is on: what takes input, else what lies behind an open overlay.
    let roots: Vec<NodeId> = sim.overlays().iter().rev().map(|o| o.id).chain([sim.screen()]).collect();
    let Some(root) = roots.into_iter().find(|r| *r == target || doc.is_ancestor(*r, target)) else {
        return unsupported(Reason::NotShowing, format!("{t} isn't on what shows"));
    };
    if let Err(why) = crate::proto_sim::shows_in(doc, root, target) {
        return unsupported(Reason::NotShowing, format!("{t} doesn't show: {why}"));
    }
    let Some((meant, _)) = crate::proto_sim::reacting(doc, root, target, gesture) else {
        return unsupported(Reason::NoReaction, format!("nothing on {t} or around it reacts to {name}"));
    };
    let p = Probe { sim, stage, gesture, target, meant, root };
    let Some(mut best) = p.attempt(look.scroll.clone().unwrap_or_default(), at, detail) else {
        return no_answer(sim, Some(&p.stage), name, Some(target), Verdict::Unsupported, Reason::NotShowing, "the screen has no size".into());
    };
    let (mut verdict, mut reason) = p.settle(&best, at.is_some());
    // Not here: a person would scroll. Where the frames are is only assumed when it wasn't given,
    // and a point on the screen is that point.
    let may_scroll = look.scroll.is_none() && at.is_none() && p.root == p.stage.active();
    if verdict != Verdict::Verified && may_scroll && p.stage.scroller(target).is_some() {
        let mut tried: Vec<Try> = Vec::new();
        for along in SCROLL_TRIES {
            let Some(t) = p.attempt(p.stage.scrolled_to(target, along), None, detail) else { continue };
            let done = p.settle(&t, false).0 == Verdict::Verified;
            tried.push(t);
            if done {
                break;
            }
        }
        // The try that worked, else the first where the layer shows at all.
        let worked = tried.iter().position(|t| p.settle(t, false).0 == Verdict::Verified);
        if let Some(i) = worked.or_else(|| tried.iter().position(|t| t.area.is_some() && best.area.is_none())) {
            best = tried.swap_remove(i);
        }
        (verdict, reason) = match worked {
            Some(_) => (Verdict::Verified, Reason::AfterScroll),
            None if best.area.is_none() => (verdict, reason),
            // What covers it scrolls along with it: no other position changes that.
            None if p.blockers(&best).iter().all(|b| p.stage.moves_with(target, b.layer.id)) && best.whole => {
                (Verdict::Contradicted, Reason::Covered)
            }
            None => (Verdict::Inconclusive, Reason::CoveredWhereTried),
        };
    }
    report(&p, best, verdict, reason, detail)
}

fn report(p: &Probe<'_>, best: Try, mut verdict: Verdict, mut reason: Reason, detail: Detail) -> Report {
    let doc = &best.view.doc;
    let (target, meant) = (named(doc, p.target), named(doc, p.meant));
    let origin = best.area.map_or(Point::ZERO, |a| a.origin());
    let receiver = |t: Taken| match t {
        Taken::Layer(id, _) | Taken::Closes(id) | Taken::Swallowed(id) => Some(named(doc, id)),
        Taken::Nothing => None,
    };
    let own = doc.world_transform(p.target);
    let local = |q: Point| {
        // A layer scaled to nothing has no coordinates of its own.
        let at = own.inverse() * p.stage.page_point(&best.view, p.root, q).filter(|_| own.determinant().abs() > 1e-9)?;
        (at.x.is_finite() && at.y.is_finite()).then_some([tidy(at.x), tidy(at.y)])
    };
    let tested: Vec<Tested> = best
        .tested
        .iter()
        .map(|(q, t)| Tested {
            screen: [tidy(q.x), tidy(q.y)],
            in_layer: [tidy(q.x - origin.x), tidy(q.y - origin.y)],
            local: local(*q),
            receiver: receiver(*t),
            reached: p.reached(*t),
        })
        .collect();
    let blockers = p.blockers(&best);
    // What the gesture is meant to lead to, and what the point leads to instead.
    let missed = best.tested.last().map(|(_, t)| *t).filter(|t| !p.reached(*t));
    let k = crate::proto_sim::reacting(p.sim.document(), p.root, p.target, p.gesture).map_or(0, |(_, k)| k);
    let (mut expected, mut actual) = (None, None);
    if detail == Detail::Full || missed.is_some() {
        let want = p.outcome(Taken::Layer(p.meant, k)).state();
        if p.root == p.stage.active() {
            expected = Some(after(&want));
        }
        if let Some(taken) = missed {
            let got = p.outcome(taken).state();
            // Another layer took it, to the same end: the person gets what they were after.
            if verdict == Verdict::Contradicted && matches!(taken, Taken::Layer(..)) && got == want {
                (verdict, reason) = (Verdict::Verified, Reason::SameOutcome);
            }
            actual = Some(after(&got));
        }
    }
    let q = best.tested.last().map(|(q, _)| *q);
    let drawn_above = q.filter(|_| detail == Detail::Full).map(|q| p.drawn_above(&best.view, q)).unwrap_or_default();
    let fraction = best.takers.iter().filter(|(t, _)| p.reached(*t)).map(|(_, s)| s).sum::<f64>();
    let mut scroll: Vec<Scrolled> =
        best.scroll.iter().filter(|(_, s)| **s != (0.0, 0.0)).map(|(f, (x, y))| Scrolled { frame: *f, x: tidy(*x), y: tidy(*y) }).collect();
    scroll.sort_by_key(|s| s.frame);
    let message = message(p, reason, &target, &meant, &blockers, &tested, fraction);
    Report {
        verdict,
        reason,
        message,
        gesture: gesture_name(p.gesture).to_string(),
        expects: (meant != target).then_some(meant),
        target: Some(target),
        tested,
        reach: best.whole.then(|| Reach { fraction: tidy(fraction).min(1.0), free: best.free.map(xywh) }),
        blockers,
        drawn_above,
        area: best.area.map(xywh),
        frame: Some(named(doc, p.root)),
        viewport: viewport_of(&p.stage),
        scroll,
        expected,
        actual,
    }
}

fn message(p: &Probe<'_>, reason: Reason, target: &Named, meant: &Named, blockers: &[Blocker], tested: &[Tested], fraction: f64) -> String {
    let (t, gesture) = (quoted(target), gesture_name(p.gesture));
    let via = if target == meant { String::new() } else { format!(", whose {} reacts to it", quoted(meant)) };
    let by = blockers.first().map_or_else(|| "nothing that reacts".to_string(), |b| quoted(&b.layer));
    let at = tested.last().map(|p| format!("({}, {})", p.screen[0], p.screen[1])).unwrap_or_default();
    let percent = (fraction * 100.0).round();
    match reason {
        Reason::Reached => format!("a {gesture} at {at} reaches {t}{via}"),
        Reason::PartlyCovered => format!("the middle of {t} is covered by {by}; a {gesture} at {at} reaches it, as {percent}% of it does"),
        Reason::AfterScroll => format!("a {gesture} reaches {t}{via} once the screen is scrolled to it"),
        Reason::SameOutcome => format!("a {gesture} on {t} is taken by {by}, which does the same"),
        Reason::PointMissed => match tested.last().and_then(|p| p.receiver.as_ref()) {
            Some(r) => format!("a {gesture} at {at} doesn't reach {t}: {} takes it; {percent}% of the layer is reached", quoted(r)),
            None => format!("a {gesture} at {at} doesn't reach {t}: nothing there reacts to it; {percent}% of the layer is reached"),
        },
        Reason::Covered => format!("no part of {t} can be reached: a {gesture} on it is taken by {by}"),
        Reason::CoveredWhereTried => {
            format!("{t} was covered by {by} at every scroll position tried; they don't scroll together, so another position may free it")
        }
        Reason::UnderOverlay => format!(
            "{t} is behind the open overlay {by}, which takes the {gesture}. A dialog is meant to do that: if this one is, the step is what needs changing"
        ),
        Reason::OffScreen => {
            format!("no part of {t} shows on the {} × {} screen, and nothing around it scrolls to it", tidy(p.stage.size.0), tidy(p.stage.size.1))
        }
        Reason::TooManyLayers => {
            format!("the middle of {t} is covered by {by}, and more than {MAX_OVER} interactive layers lie over it to work out the rest")
        }
        Reason::NoOutside | Reason::NotShowing | Reason::NoReaction | Reason::NotAPointerTest => t,
    }
}

/// The probe of a scenario step in the state before it: the layer a gesture names, or whether
/// there is an outside to click. Keys, waiting and set variables aren't made with the pointer:
/// `None`.
pub fn probe_step(sim: &Sim, action: &StepAction, look: &Look, detail: Detail) -> Option<Report> {
    match action {
        StepAction::Gesture { node, gesture } => {
            // A click on the hovered layer finds the hover still showing; every other step ends it.
            let settled = sim.before(action);
            Some(probe(settled.as_ref().unwrap_or(sim), *node, *gesture, None, look, detail))
        }
        StepAction::ClickOutside => Some(probe_outside(sim, look)),
        StepAction::Key { .. } | StepAction::Wait | StepAction::SetVariable { .. } => None,
    }
}

/// Whether the screen shows anything outside the overlay on top to click.
fn probe_outside(sim: &Sim, look: &Look) -> Report {
    let answer = |stage: Option<&Stage>, verdict, reason, message: String| no_answer(sim, stage, "clickOutside", None, verdict, reason, message);
    let Some(stage) = Stage::new(sim, look) else {
        return answer(None, Verdict::Unsupported, Reason::NotShowing, "the screen has no size".into());
    };
    let Some((id, r, _)) = stage.overlay else {
        return answer(Some(&stage), Verdict::Unsupported, Reason::NotShowing, "no overlay is open".into());
    };
    let (all, o) = (stage.bounds(), named(sim.document(), id));
    let shown = r.intersect(all);
    if all.area() - shown.area().max(0.0) > 1.0 {
        answer(Some(&stage), Verdict::Verified, Reason::Reached, format!("part of the screen shows outside {}", quoted(&o)))
    } else {
        let message = format!("{} covers the whole screen: there is no outside to click", quoted(&o));
        let mut out = answer(Some(&stage), Verdict::Contradicted, Reason::NoOutside, message);
        out.blockers.push(Blocker { layer: o, relation: Relation::Overlay, share: 1.0 });
        out
    }
}

/// What takes `gesture` at a point of the screen, whatever layer was meant.
pub fn receiver_at(sim: &Sim, (x, y): (f64, f64), gesture: Gesture, look: &Look) -> Option<Value> {
    let stage = Stage::new(sim, look)?;
    let v = stage.view(&look.scroll.clone().unwrap_or_default())?;
    let taken = stage.taken(&v, Point::new(x, y), gesture);
    let (receiver, does) = match taken {
        Taken::Layer(id, _) => (Some(named(&v.doc, id)), "reacts"),
        Taken::Closes(id) => (Some(named(&v.doc, id)), "closesOverlay"),
        Taken::Swallowed(id) => (Some(named(&v.doc, id)), "outsideOverlay"),
        Taken::Nothing => (None, "nothing"),
    };
    Some(json!({"point": [tidy(x), tidy(y)], "gesture": gesture_name(gesture), "receiver": receiver, "does": does, "viewport": viewport_of(&stage)}))
}
