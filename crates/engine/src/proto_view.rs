//! What a presented screen looks like to a pointer: how the presented frame is laid out for the
//! screen that shows it (a device's, a responsive one), how far its frames scroll and where their
//! content sits when they have, and where an overlay is placed. Pure geometry on a document, shared
//! by the player (`ui-egui`'s `present`), which adds motion and pixels, and by the headless
//! simulator and its hit-testing ([`crate::proto_sim`], [`crate::proto_hit`]), so that there is
//! one rule for each.

use std::collections::HashMap;

use figcraft_doc::proto::{Overflow, OverlayAnchor, OverlayPosition, PrototypeSettings, ScrollPosition, Trigger};
use figcraft_doc::{Document, HConstraint, NodeId, NodeKind, VConstraint};
use figcraft_geom::{Affine, Rect};

/// How far `frame`'s content can scroll `(x, y)` (0 when it doesn't overflow or doesn't scroll).
pub fn scroll_range(doc: &Document, frame: NodeId) -> (f64, f64) {
    scroll_range_in(doc, frame, None)
}

/// How far `frame`'s content can scroll when `viewport` (page units, from its top-left) of it
/// shows, as a device's screen shows a top-level frame: the frame itself is content then, so a
/// frame bigger than the screen scrolls through its whole size whatever its overflow (as in
/// Figma, a top-level frame needs no overflow setting for that). Without a viewport the frame
/// shows at its own size and what overflows it scrolls. Content past the frame's own edges
/// scrolls only on the axes its overflow allows.
pub fn scroll_range_in(doc: &Document, frame: NodeId, viewport: Option<(f64, f64)>) -> (f64, f64) {
    let Some(n) = doc.node(frame) else { return (0.0, 0.0) };
    if n.overflow == Overflow::None && viewport.is_none() {
        return (0.0, 0.0);
    }
    let (mut x1, mut y1) = (0.0f64, 0.0f64);
    for c in &n.children {
        let Some(cn) = doc.node(*c) else { continue };
        if !cn.visible || cn.scroll_position == ScrollPosition::Fixed {
            continue;
        }
        let b = figcraft_geom::transform_rect_bbox(cn.transform, cn.local_rect());
        x1 = x1.max(b.x1);
        y1 = y1.max(b.y1);
    }
    if let Some(l) = &n.layout {
        x1 += l.padding[1];
        y1 += l.padding[2];
    }
    // Axes the overflow doesn't scroll clip what lies past the frame's edges.
    if !matches!(n.overflow, Overflow::Horizontal | Overflow::Both) {
        x1 = 0.0;
    }
    if !matches!(n.overflow, Overflow::Vertical | Overflow::Both) {
        y1 = 0.0;
    }
    let (vw, vh) = match viewport {
        Some(v) => {
            x1 = x1.max(n.width);
            y1 = y1.max(n.height);
            v
        }
        None => (n.width, n.height),
    };
    let (rx, ry) = ((x1 - vw).max(0.0), (y1 - vh).max(0.0));
    (if rx.is_finite() { rx } else { 0.0 }, if ry.is_finite() { ry } else { 0.0 })
}

/// `(x, y)` kept within `0..=range` on each axis (0 for non-finite values).
pub fn clamp_scroll((x, y): (f64, f64), (rx, ry): (f64, f64)) -> (f64, f64) {
    let c = |v: f64, r: f64| if v.is_finite() && r.is_finite() { v.clamp(0.0, r.max(0.0)) } else { 0.0 };
    (c(x, rx), c(y, ry))
}

/// The prototype settings of the page holding `id` (defaults when there's none).
pub fn page_settings(doc: &Document, id: NodeId) -> PrototypeSettings {
    doc.page_of(id)
        .and_then(|pg| doc.node(pg))
        .and_then(|n| match &n.kind {
            NodeKind::Page { prototype, .. } => Some(prototype.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The part of top-level `frame` its page's device shows (page units): the frame clipped to the
/// device's screen. None without a device: the frame then shows whole.
pub fn viewport(doc: &Document, frame: NodeId) -> Option<(f64, f64)> {
    let d = page_settings(doc, frame).device()?;
    let n = doc.node(frame)?;
    Some((n.width.min(d.width), n.height.min(d.height)))
}

/// Size `frame` to the `(w, h)` of it a screen shows. The content keeps its place (what doesn't
/// fit is clipped or scrolls); fixed layers follow their constraints to the screen's edges, so a
/// tab bar pinned to the frame's bottom sits at the bottom of the screen (stretching constraints
/// keep the layer's size).
pub fn fit_viewport(doc: &mut Document, frame: NodeId, (w, h): (f64, f64)) {
    let Some(n) = doc.node(frame) else { return };
    let (dw, dh) = (w - n.width, h - n.height);
    if !dw.is_finite() || !dh.is_finite() || (dw == 0.0 && dh == 0.0) {
        return;
    }
    let fixed: Vec<NodeId> =
        n.children.iter().copied().filter(|c| doc.node(*c).is_some_and(|c| c.scroll_position == ScrollPosition::Fixed)).collect();
    for c in fixed {
        if let Some(m) = doc.node_mut(c) {
            let dx = match m.constraints.horizontal {
                HConstraint::Right => dw,
                HConstraint::Center => dw / 2.0,
                _ => 0.0,
            };
            let dy = match m.constraints.vertical {
                VConstraint::Bottom => dh,
                VConstraint::Center => dh / 2.0,
                _ => 0.0,
            };
            m.transform = Affine::translate((dx, dy)) * m.transform;
        }
    }
    if let Some(m) = doc.node_mut(frame) {
        m.width = w;
        m.height = h;
    }
}

/// Shift scrolling frames' children by their scroll offsets. Fixed children stay put; sticky
/// children scroll until they reach the frame's top/left edge, then stay there.
pub fn apply_scroll(doc: &Document, scroll: &HashMap<NodeId, (f64, f64)>) -> Document {
    let mut out = doc.clone();
    let sticky = |pos: f64, s: f64| if pos >= 0.0 && pos - s < 0.0 { -pos } else { -s };
    for (&frame, &(sx, sy)) in scroll {
        if !sx.is_finite() || !sy.is_finite() || (sx == 0.0 && sy == 0.0) {
            continue;
        }
        let Some(n) = doc.node(frame) else { continue };
        for &c in &n.children {
            let Some(cn) = doc.node(c) else { continue };
            let (dx, dy) = match cn.scroll_position {
                ScrollPosition::Fixed => continue,
                ScrollPosition::Scrolls => (-sx, -sy),
                ScrollPosition::Sticky => {
                    let b = figcraft_geom::transform_rect_bbox(cn.transform, cn.local_rect());
                    (sticky(b.x0, sx), sticky(b.y0, sy))
                }
            };
            if let Some(m) = out.node_mut(c) {
                m.transform = Affine::translate((dx, dy)) * m.transform;
            }
        }
    }
    out
}

/// Fixed layers draw (and take clicks) above the content that scrolls under them: each frame's
/// fixed children move to the top of its children, keeping their order (for the player's copy).
pub fn raise_fixed(doc: &mut Document) {
    let fixed = |c: &NodeId| doc.node(*c).is_some_and(|c| c.scroll_position == ScrollPosition::Fixed);
    let moves: Vec<(NodeId, Vec<NodeId>)> = doc
        .nodes()
        .filter(|n| !matches!(n.kind, NodeKind::Page { .. }) && n.children.iter().any(fixed))
        .filter_map(|n| {
            let (top, rest): (Vec<NodeId>, Vec<NodeId>) = n.children.iter().partition(|c| fixed(c));
            // The top of the pile is the start of the list where the first child paints on top.
            let first_on_top = n.layout.as_ref().is_some_and(|l| l.reverse_z);
            let (mut order, last) = if first_on_top { (top, rest) } else { (rest, top) };
            order.extend(last);
            (order != n.children).then_some((n.id, order))
        })
        .collect();
    for (id, order) in moves {
        if let Some(n) = doc.node_mut(id) {
            n.children = order;
        }
    }
}

/// The document as it plays: `design` with the presented frame `current` resized to `fit` when the
/// prototype is responsive (its constraints and auto layout respond), instances playing their
/// variants' interactions and fixed layers on top.
pub fn lay_out(design: &Document, current: NodeId, fit: Option<(f64, f64)>) -> Document {
    let mut d = design.clone();
    if let Some(size) = fit {
        crate::cmd::proto::respond(&mut d, current, size);
    }
    crate::proto_run::play_interactions(&mut d);
    raise_fixed(&mut d);
    d
}

/// `laid` ([`lay_out`]) as it shows: its frames scrolled by `scroll` and the presented frame
/// `current` cut to its device's screen.
pub fn show(laid: &Document, current: NodeId, scroll: &HashMap<NodeId, (f64, f64)>) -> Document {
    let mut d = apply_scroll(laid, scroll);
    if let Some(vp) = viewport(laid, current) {
        fit_viewport(&mut d, current, vp);
    }
    d
}

/// How far `frame` scrolls (in `laid`, without scroll offsets) while `current` is presented: the
/// presented frame within the device's screen, other frames within themselves.
pub fn range(laid: &Document, current: NodeId, frame: NodeId) -> (f64, f64) {
    let vp = if frame == current { viewport(laid, frame) } else { None };
    scroll_range_in(laid, frame, vp)
}

/// Where an open overlay sits, in the units of its arguments.
#[derive(Clone, Copy, Debug)]
pub struct OverlayPlace {
    pub position: OverlayPosition,
    pub anchor_to: OverlayAnchor,
    /// The layer that opened it, where it sits on the screen (none: a key or a timer did).
    pub anchor: Option<Rect>,
    /// A manual position: the overlay's top-left from the anchor's.
    pub offset: Option<[f64; 2]>,
}

/// The rectangle of an overlay of `size` over the screen `base`: by its position on the screen,
/// or on the layer that opened it when it is anchored to that layer or placed by hand. A manual
/// one without an offset sits right below that layer.
pub fn overlay_rect(base: Rect, size: (f64, f64), at: OverlayPlace) -> Rect {
    let (w, h) = size;
    // Anchored to the layer that opened it: the preset is measured on that layer.
    let on_trigger = at.anchor.and_then(|a| at.anchor_to.offset(at.position, [a.width(), a.height()], [w, h]));
    let (position, offset) = match on_trigger {
        Some(o) => (OverlayPosition::Manual, Some(o)),
        None => (at.position, at.offset),
    };
    let (cx, cy) = ((base.x0 + base.x1 - w) / 2.0, (base.y0 + base.y1 - h) / 2.0);
    let (x, y) = match position {
        OverlayPosition::Center => (cx, cy),
        OverlayPosition::TopLeft => (base.x0, base.y0),
        OverlayPosition::TopCenter => (cx, base.y0),
        OverlayPosition::TopRight => (base.x1 - w, base.y0),
        OverlayPosition::BottomLeft => (base.x0, base.y1 - h),
        OverlayPosition::BottomCenter => (cx, base.y1 - h),
        OverlayPosition::BottomRight => (base.x1 - w, base.y1 - h),
        OverlayPosition::Manual => match (at.anchor, offset) {
            (Some(a), Some([dx, dy])) => (a.x0 + dx, a.y0 + dy),
            (Some(a), None) => (a.x0, a.y1),
            // Opened by a key or a timer: no layer to sit on.
            (None, _) => (cx, cy),
        },
    };
    Rect::new(x, y, x + w, y + h)
}

/// The hotspots under a point, top-most first: `hot` are the screen's hotspots bottom-most first
/// ([`crate::proto_run::hotspots`]) and `under` says whether the point is on one.
pub fn hits<R: Copy>(hot: &[(NodeId, R)], under: impl Fn(&R) -> bool) -> Vec<(NodeId, R)> {
    hot.iter().rev().filter(|(_, r)| under(r)).copied().collect()
}

/// Which of the hotspots under the pointer (top-most first, [`hits`]) takes an input: the first
/// with an interaction whose trigger `want` accepts. A layer without one lets the input through
/// to what is under it, whatever it paints.
pub fn receiver<R: Copy>(doc: &Document, hits: &[(NodeId, R)], want: impl Fn(&Trigger) -> bool) -> Option<(NodeId, usize, R)> {
    hits.iter().find_map(|(id, r)| doc.node(*id)?.interactions.iter().position(|it| want(&it.trigger)).map(|k| (*id, k, *r)))
}
