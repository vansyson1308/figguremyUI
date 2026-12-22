//! A picture of a simulated state: the screen with the open overlays over it where the player
//! puts them ([`crate::proto_view::overlay_rect`]), each over its dimming colour. The picture is
//! the screen's own box: no device, no scrolling.

use figcraft_color::Color;
use figcraft_doc::{ExportFormat, NodeId, NodeKind};
use figcraft_geom::Rect;
use figcraft_render::Pixmap;

use super::{Overlay, Sim};
use crate::proto_view::OverlayPlace;

/// Where overlay `o` sits (page units of the screen): by its position on the screen, or on the
/// layer that opened it when it is anchored to that layer or placed by hand. `None` when the
/// screen or the overlay has no bounds.
pub(super) fn overlay_rect(sim: &Sim, o: &Overlay) -> Option<Rect> {
    let doc = sim.document();
    let base = doc.world_bounds(sim.screen())?;
    let size = doc.world_bounds(o.id)?;
    let at = OverlayPlace { position: o.position, anchor_to: o.anchor_to, anchor: o.anchor, offset: o.offset };
    let r = crate::proto_view::overlay_rect(base, (size.width(), size.height()), at);
    (r.x0.is_finite() && r.y0.is_finite()).then_some(r)
}

/// Where `layer` is in the picture [`render`] draws (page units from its top left): on the screen,
/// or on the open overlay that holds it. `None` when neither does.
pub fn layer_rect(sim: &Sim, layer: NodeId) -> Option<Rect> {
    let doc = sim.document();
    let base = doc.world_bounds(sim.screen())?;
    let own = doc.world_bounds(layer)?;
    let inside = |root: NodeId| layer == root || doc.ancestors(layer).contains(&root);
    let by = match sim.overlays().iter().rev().find(|o| inside(o.id)) {
        Some(o) => {
            let (placed, at) = (overlay_rect(sim, o)?, doc.world_bounds(o.id)?);
            (placed.x0 - at.x0, placed.y0 - at.y0)
        }
        None if inside(sim.screen()) => (0.0, 0.0),
        None => return None,
    };
    let r = Rect::new(own.x0 + by.0 - base.x0, own.y0 + by.1 - base.y0, own.x1 + by.0 - base.x0, own.y1 + by.1 - base.y0);
    r.is_finite().then_some(r)
}

/// The prototype background of the page holding `id`.
fn background(sim: &Sim, id: NodeId) -> Option<Color> {
    let doc = sim.document();
    match &doc.node(doc.page_of(id)?)?.kind {
        NodeKind::Page { prototype, .. } => Some(prototype.background),
        _ => None,
    }
}

/// A colour as premultiplied RGBA bytes, as a pixmap holds its pixels.
fn premultiplied(c: Color) -> [u8; 4] {
    let [r, g, b, a] = c.to_rgba8();
    let pm = |v: u8| ((u32::from(v) * u32::from(a) + 127) / 255) as u8;
    [pm(r), pm(g), pm(b), a]
}

/// `src` over `dst` (both premultiplied).
fn over(dst: &mut [u8], src: &[u8]) {
    let keep = 255 - u32::from(src.get(3).copied().unwrap_or(0));
    for (d, s) in dst.iter_mut().zip(src) {
        *d = (u32::from(*s) + (u32::from(*d) * keep + 127) / 255).min(255) as u8;
    }
}

/// `dst` over `src` (both premultiplied): what is already drawn stays on top.
fn under(dst: &mut [u8], src: &[u8]) {
    let keep = 255 - u32::from(dst.get(3).copied().unwrap_or(0));
    for (d, s) in dst.iter_mut().zip(src) {
        *d = (u32::from(*d) + (u32::from(*s) * keep + 127) / 255).min(255) as u8;
    }
}

/// Draw `top` over `pix` with its top-left pixel at `(x, y)`; what falls outside is cut.
pub(crate) fn blend(pix: &mut Pixmap, top: &Pixmap, x: i64, y: i64) {
    let (w, h) = (i64::from(pix.width()), i64::from(pix.height()));
    let (tw, stride) = (top.width() as usize, pix.width() as usize);
    let data = pix.data_mut();
    for (row, line) in top.data().chunks_exact(tw.max(1) * 4).enumerate() {
        let py = y + row as i64;
        if !(0..h).contains(&py) {
            continue;
        }
        for (col, src) in line.chunks_exact(4).enumerate() {
            let px = x + col as i64;
            if !(0..w).contains(&px) {
                continue;
            }
            let at = (py as usize * stride + px as usize) * 4;
            if let Some(dst) = data.get_mut(at..at + 4) {
                over(dst, src);
            }
        }
    }
}

/// The simulated state as an image at `scale` pixels per page unit: the screen's box (its width
/// and height times `scale`, rounded up) on the page's prototype background, then each open
/// overlay, bottom first, over its dimming colour. `None` when the screen has no size or the
/// image would be larger than the renderer draws.
pub fn render(sim: &Sim, scale: f64) -> Option<Pixmap> {
    let doc = sim.document();
    // The scale the renderer would settle on itself: overlays are placed with the same one.
    let scale = if scale.is_finite() && scale > 0.0 { scale.min(64.0) } else { 1.0 };
    let base = doc.world_bounds(sim.screen())?;
    let mut pix = figcraft_render::render_area(doc, &[sim.screen()], base, scale)?;
    if let Some(bg) = background(sim, sim.screen()) {
        let bg = premultiplied(bg);
        pix.data_mut().chunks_exact_mut(4).for_each(|px| under(px, &bg));
    }
    for o in sim.overlays() {
        if let Some(dim) = o.background {
            let dim = premultiplied(dim);
            pix.data_mut().chunks_exact_mut(4).for_each(|px| over(px, &dim));
        }
        // The overlay with what it paints past its box (a shadow), placed by its box.
        let (Some(placed), Some(own), Some(painted)) = (overlay_rect(sim, o), doc.world_bounds(o.id), figcraft_render::export_bounds(doc, o.id))
        else {
            continue;
        };
        let Some(top) = figcraft_render::render_area(doc, &[o.id], painted, scale) else { continue };
        let px = |page: f64| (page * scale).round() as i64;
        blend(&mut pix, &top, px(placed.x0 + painted.x0 - own.x0 - base.x0), px(placed.y0 + painted.y0 - own.y0 - base.y0));
    }
    Some(pix)
}

/// [`render`] as a PNG file (tagged with the document's colour profile).
pub fn render_png(sim: &Sim, scale: f64) -> Option<Vec<u8>> {
    figcraft_render::encode_export(&render(sim, scale)?, ExportFormat::Png, sim.document().color_profile).ok()
}
