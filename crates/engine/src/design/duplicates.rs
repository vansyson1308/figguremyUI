//! Components that say the same thing twice, and what making them one would do.
//!
//! `design.duplicates` pairs main components (and frames that repeat a component without being an
//! instance of it) by what they are made of: the same tree of layers, and beside it the same
//! variables and styles bound to the same places, or the same layer and property names. Looking
//! alike is never a reason to list a pair, and looking different never hides one: how they are
//! painted is told as a difference. Two parts may be alike on purpose, so nothing here decides.
//!
//! `design.consolidate.preview` does the swap on a copy and says what each instance would lose or
//! change; `design.consolidate` makes it, only when nothing would be lost. The component that is
//! replaced stays in the file.

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use figcraft_doc::design::StepAction;
use figcraft_doc::{Document, ExportFormat, Node, NodeId, NodeKind};
use figcraft_render::{Pixmap, render_area};
use serde_json::{Value, json};

use super::input::{flag, req_layer, shown};
use crate::assets::components::{inside_instance, instances_of, owning_component, prop_list, variant_set};
use crate::cmd::CommandSpec;
use crate::cmd::component::swap_instance;
use crate::error::bad_param;
use crate::params::get;
use crate::{EngineError, Result, Session, bad, spec};

const FIND: &str = "design.duplicates";
const PREVIEW: &str = "design.consolidate.preview";
const APPLY: &str = "design.consolidate";

/// Layers of one component that are read; a larger one isn't compared.
const MAX_LAYERS: usize = 2_000;
/// A tree of fewer layers than this is too common to be a sign of anything (a box with a text).
const MIN_LAYERS: usize = 2;
const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 200;
/// Differences spelled out per pair; the rest are counted.
const MAX_DIFFERENCES: usize = 20;
/// Instances drawn in the picture of a preview, and the most pixels a side of it may have.
const MAX_DRAWN: usize = 6;
const MAX_SIDE: f64 = 4096.0;

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            FIND,
            "Find near-duplicate components",
            "{page? (only pairs with a part on this page), limit? (1–200, default 20)}  main components (a component set counts as one), and frames outside components that repeat one, paired by structure and bindings, never by looks alone → {pairs: [{a, b: {id, name, kind: component|componentSet|frame, instances, page}, evidence: [structure (always: the same tree of layers), bindings (the same variables and styles on the same places), layerNames, properties (the same property names)], bindings: {same, different}, differences: [{a, b, name, what: [bindings|text|type|paint|size|layout|corners|interactions]}], moreDifferences, preview? ({command, params} to see what making them one would do; the one with more instances is kept)}], more, looked (how many were compared), note}. A pair may be alike on purpose: a person decides",
            false,
            duplicates
        ),
        spec!(
            PREVIEW,
            "Preview making components one",
            "{keep (the main component or component set to keep), replace (the one whose instances would show it instead), picture? (true: a PNG of up to 6 of the instances, now on the left and after on the right)}  done on a copy, the file doesn't change → {keep, replace, safe (nothing would be lost), evidence, instances: [{node, name, screen, textsLost: [text], size?: {from, to} (when it changes), looks? (true: layers are painted or rounded otherwise)}], linksLost: [{from: interaction|scenario, by (the layer or the scenario), layer, name}] (what points at a layer that would be gone), variantsLost: [name] (variants in use that `keep` has none of the same name for; its first would show), scenarios: [{id, name}] (to run again after), unused (the replaced component would have no instances left; it stays in the file), format?, width?, height?, data? (base64)}",
            false,
            preview
        ),
        spec!(
            APPLY,
            "Make components one",
            "{keep, replace}  every instance of `replace` becomes an instance of `keep` (a variant's becomes the variant of the same name), with its texts and overrides on the layers of the same names; refused, changing nothing, when the preview says a text, a link or a variant would be lost or when the two aren't made alike (design.duplicates). The replaced component stays in the file → {swapped: [ids], keep, replace, scenarios (run them again)}",
            true,
            consolidate
        ),
    ]
}

/// What a component is made of, layer by layer in tree order.
struct Made {
    id: NodeId,
    /// Depth and kind of every layer.
    tree: Vec<(usize, &'static str)>,
    layers: Vec<NodeId>,
    names: Vec<String>,
    /// Per layer: what is bound to what (variables by field, styles by slot).
    bound: Vec<BTreeSet<String>>,
    properties: BTreeSet<String>,
}

fn component_like(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. })
}

/// The property names of a component (a set's are those its first variant lists), without the
/// suffix that keeps each unique in its component.
fn properties(doc: &Document, n: &Node) -> BTreeSet<String> {
    let of = match &n.kind {
        NodeKind::Component { .. } => Some(n.id),
        NodeKind::ComponentSet { .. } => n.children.first().copied(),
        _ => None,
    };
    let list = of.map(|c| prop_list(doc, c)).unwrap_or_default();
    list.iter().map(|(k, _)| k.split('#').next().unwrap_or(k).trim().to_lowercase()).collect()
}

fn bindings(n: &Node) -> BTreeSet<String> {
    let s = &n.styles;
    let styles = [("fill", &s.fill), ("stroke", &s.stroke), ("effect", &s.effect), ("grid", &s.grid), ("text", &s.text)];
    let styles = styles.into_iter().filter_map(|(slot, id)| id.as_ref().map(|id| format!("style {slot} {id}")));
    n.bound.iter().map(|(field, v)| format!("{field} {v}")).chain(styles).collect()
}

impl Made {
    fn of(doc: &Document, root: NodeId) -> Option<Made> {
        let top = doc.node(root)?;
        let mut m = Made { id: root, tree: Vec::new(), layers: Vec::new(), names: Vec::new(), bound: Vec::new(), properties: properties(doc, top) };
        let mut stack = vec![(root, 0usize)];
        while let Some((id, depth)) = stack.pop() {
            let Some(n) = doc.node(id) else { continue };
            if m.layers.len() >= MAX_LAYERS {
                return None;
            }
            // A component and a frame that repeats it differ only in what they are called.
            let kind = if id == root && !matches!(n.kind, NodeKind::ComponentSet { .. }) { "ROOT" } else { n.kind.type_name() };
            m.tree.push((depth, kind));
            m.layers.push(id);
            m.names.push(if id == root { String::new() } else { n.name.trim().to_lowercase() });
            m.bound.push(bindings(n));
            stack.extend(n.children.iter().rev().map(|c| (*c, depth + 1)));
        }
        Some(m)
    }

    /// The bindings the two share and those only one has, place by place.
    fn bindings_with(&self, o: &Made) -> (usize, usize) {
        let pairs = || self.bound.iter().zip(&o.bound);
        (pairs().map(|(a, b)| a.intersection(b).count()).sum(), pairs().map(|(a, b)| a.symmetric_difference(b).count()).sum())
    }

    /// Why the two may be the same part made twice; `None` without structure and one more reason.
    fn evidence(&self, o: &Made) -> Option<Vec<&'static str>> {
        if self.tree != o.tree || self.tree.len() < MIN_LAYERS {
            return None;
        }
        let (same, different) = self.bindings_with(o);
        let mut why = vec!["structure"];
        // Swapping one binding for another counts twice in `different`: half shared at least.
        if same > 0 && same * 2 >= different {
            why.push("bindings");
        }
        if self.names.len() > 1 && self.names == o.names {
            why.push("layerNames");
        }
        if !self.properties.is_empty() && self.properties == o.properties {
            why.push("properties");
        }
        (why.len() > 1).then_some(why)
    }
}

/// In what layers `a` and `b` of two components differ.
fn differs(doc: &Document, a: NodeId, b: NodeId, bound: bool, root: bool) -> Vec<&'static str> {
    let (Some(x), Some(y)) = (doc.node(a), doc.node(b)) else { return Vec::new() };
    let json = |v: &dyn Fn(&Node) -> Value| v(x) != v(y);
    let mut out = Vec::new();
    if bound {
        out.push("bindings");
    }
    if let (Some(s), Some(t)) = (x.kind.text(), y.kind.text()) {
        if s.characters != t.characters {
            out.push("text");
        }
        let face = |s: &figcraft_doc::TextStyle| json!([s.font_family, s.font_style, s.font_size, s.line_height, s.letter_spacing]);
        if face(&s.style) != face(&t.style) {
            out.push("type");
        }
    }
    if json(&|n| json!([n.fills, n.strokes, n.effects, n.opacity])) {
        out.push("paint");
    }
    if (x.width - y.width).abs() > 0.5 || (x.height - y.height).abs() > 0.5 {
        out.push("size");
    }
    if json(&|n| json!([n.layout, n.child_layout])) {
        out.push("layout");
    }
    if json(&|n| json!(n.corners)) {
        out.push("corners");
    }
    if x.interactions.len() != y.interactions.len() {
        out.push("interactions");
    }
    // Which of the two frames is the component is no difference between them.
    if root && x.name != y.name && out.is_empty() {
        out.push("name");
    }
    out
}

/// The main components that can be swapped as one: sets, and components outside a set.
fn mains(doc: &Document) -> Vec<NodeId> {
    let whole = |n: &&Node| component_like(n) && variant_set(doc, n.id).is_none();
    doc.nodes().filter(whole).map(|n| n.id).collect()
}

/// The instances that show `main`, a component or any variant of a set.
fn instances(doc: &Document, main: NodeId) -> Vec<NodeId> {
    match doc.node(main) {
        Some(n) if matches!(n.kind, NodeKind::ComponentSet { .. }) => n.children.iter().flat_map(|c| instances_of(doc, *c)).collect(),
        Some(n) if matches!(n.kind, NodeKind::Component { .. }) => instances_of(doc, main),
        _ => Vec::new(),
    }
}

fn named(doc: &Document, id: NodeId) -> Value {
    json!({"id": id, "name": doc.node(id).map(|n| n.name.as_str()).unwrap_or_default()})
}

fn part(doc: &Document, id: NodeId) -> Value {
    let kind = match doc.node(id).map(|n| &n.kind) {
        Some(NodeKind::Component { .. }) => "component",
        Some(NodeKind::ComponentSet { .. }) => "componentSet",
        _ => "frame",
    };
    let mut v = named(doc, id);
    if let Some(o) = v.as_object_mut() {
        o.insert("kind".into(), json!(kind));
        o.insert("instances".into(), json!(instances(doc, id).len()));
        o.insert("page".into(), json!(doc.page_of(id)));
    }
    v
}

fn pair(doc: &Document, a: &Made, b: &Made, why: &[&str]) -> Value {
    let layers = a.layers.iter().zip(&b.layers).zip(a.bound.iter().zip(&b.bound)).enumerate();
    let mut list: Vec<Value> = layers
        .filter_map(|(i, ((x, y), (bx, by)))| {
            let what = differs(doc, *x, *y, bx != by, i == 0);
            (!what.is_empty()).then(|| json!({"a": x, "b": y, "name": doc.node(*x).map(|n| n.name.as_str()).unwrap_or_default(), "what": what}))
        })
        .collect();
    let more = list.len().saturating_sub(MAX_DIFFERENCES);
    list.truncate(MAX_DIFFERENCES);
    let (same, different) = a.bindings_with(b);
    let mut v = json!({
        "a": part(doc, a.id),
        "b": part(doc, b.id),
        "evidence": why,
        "bindings": {"same": same, "different": different},
        "differences": list,
        "moreDifferences": more,
    });
    let swappable = |id: NodeId| doc.node(id).is_some_and(component_like);
    if let Some(o) = v.as_object_mut()
        && swappable(a.id)
        && swappable(b.id)
    {
        let (keep, replace) = if instances(doc, b.id).len() > instances(doc, a.id).len() { (b.id, a.id) } else { (a.id, b.id) };
        o.insert("preview".into(), json!({"command": PREVIEW, "params": {"keep": keep, "replace": replace}}));
    }
    v
}

fn duplicates(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let limit = match get(p, "limit") {
        None => DEFAULT_LIMIT,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=MAX_LIMIT).contains(n))
            .ok_or_else(|| bad_param(FIND, "limit", format!("`limit` must be a whole number from 1 to {MAX_LIMIT} (got {})", shown(v))))?,
    };
    let page = match get(p, "page") {
        None => None,
        Some(_) => {
            let id = req_layer(FIND, doc, p, "page")?;
            Some(id)
                .filter(|id| doc.node(*id).is_some_and(|n| matches!(n.kind, NodeKind::Page { .. })))
                .map(Some)
                .ok_or_else(|| bad_param(FIND, "page", format!("`page`: {id} isn't a page")))?
        }
    };
    let main: Vec<Made> = mains(doc).into_iter().filter_map(|id| Made::of(doc, id)).collect();
    // Frames that repeat a component by hand: outside components and instances, below a screen.
    let sizes: BTreeSet<usize> = main.iter().map(|m| m.tree.len()).collect();
    let loose = |n: &&Node| {
        matches!(n.kind, NodeKind::Frame)
            && !n.children.is_empty()
            && doc.top_level_frame(n.id) != Some(n.id)
            && !inside_instance(doc, n.id)
            && owning_component(doc, n.id).is_none()
            && sizes.contains(&doc.subtree(n.id).len())
    };
    let frames: Vec<Made> = doc.nodes().filter(loose).filter_map(|n| Made::of(doc, n.id)).collect();
    let on = |m: &Made| page.is_none_or(|p| doc.page_of(m.id) == Some(p));
    // Only parts with the same tree can pair: grouped by it, so a file of many components stays
    // far from comparing all with all.
    let mut by_tree: BTreeMap<_, (Vec<&Made>, Vec<&Made>)> = BTreeMap::new();
    main.iter().for_each(|m| by_tree.entry(&m.tree).or_default().0.push(m));
    frames.iter().for_each(|m| by_tree.entry(&m.tree).or_default().1.push(m));
    let mut found: Vec<(&Made, &Made, Vec<&'static str>)> = Vec::new();
    for (mains, frames) in by_tree.values() {
        for (i, a) in mains.iter().enumerate() {
            let others = mains.iter().skip(i + 1).chain(frames).filter(|b| on(a) || on(b));
            found.extend(others.filter_map(|b| a.evidence(b).map(|why| (*a, *b, why))));
        }
    }
    // The best founded first, then the ones that share most.
    found.sort_by_key(|(a, b, why)| (std::cmp::Reverse((why.len(), a.bindings_with(b).0)), a.id, b.id));
    Ok(json!({
        "pairs": found.iter().take(limit).map(|(a, b, why)| pair(doc, a, b, why)).collect::<Vec<_>>(),
        "more": found.len().saturating_sub(limit),
        "looked": main.len() + frames.len(),
        "note": "made alike, not judged: two parts may repeat each other on purpose (a delete button that must not follow the plain one). Ask before making them one",
    }))
}

/// `keep` and `replace` of a consolidation, and why they may be made one.
fn two(cmd: &str, doc: &Document, p: &Value) -> Result<(NodeId, NodeId, Vec<&'static str>)> {
    let main = |key: &str| {
        let id = req_layer(cmd, doc, p, key)?;
        let whole = doc.node(id).is_some_and(component_like) && variant_set(doc, id).is_none();
        whole.then_some(id).ok_or_else(|| {
            bad_param(
                cmd,
                key,
                format!("`{key}`: {} isn't a main component or a component set (a variant goes with its set)", crate::proto_sim::label(doc, id)),
            )
        })
    };
    let (keep, replace) = (main("keep")?, main("replace")?);
    if keep == replace {
        return Err(bad(cmd, "`keep` and `replace` are the same component"));
    }
    let made =
        |id: NodeId| Made::of(doc, id).ok_or_else(|| bad(cmd, format!("{} holds more than {MAX_LAYERS} layers", crate::proto_sim::label(doc, id))));
    let why = made(keep)?.evidence(&made(replace)?).unwrap_or_default();
    Ok((keep, replace, why))
}

/// What instances of `main` can show: a set's variants, or the component itself.
fn variants(doc: &Document, main: NodeId) -> Vec<&Node> {
    let one = doc.node(main);
    match one.map(|n| &n.kind) {
        Some(NodeKind::ComponentSet { .. }) => one.into_iter().flat_map(|n| &n.children).filter_map(|c| doc.node(*c)).collect(),
        _ => one.into_iter().collect(),
    }
}

/// Each instance of `replace` with the variant of `keep` it would show, and the variants in use
/// that `keep` has none of the same name for. An instance nested in another isn't listed: it
/// follows that one's main component.
fn targets(doc: &Document, keep: NodeId, replace: NodeId) -> (Vec<(NodeId, NodeId)>, Vec<String>) {
    let to = variants(doc, keep);
    let of_set = doc.node(keep).is_some_and(|n| matches!(n.kind, NodeKind::ComponentSet { .. }));
    let (mut pairs, mut lost) = (Vec::new(), Vec::new());
    for from in variants(doc, replace) {
        let used = || instances_of(doc, from.id).into_iter().filter(|i| !inside_instance(doc, *i));
        let same = to.iter().find(|t| t.name == from.name);
        if of_set && same.is_none() && used().next().is_some() {
            lost.push(from.name.clone());
        }
        if let Some(t) = same.or(to.first()) {
            pairs.extend(used().map(|i| (i, t.id)));
        }
    }
    (pairs, lost)
}

/// Make the swaps of [`targets`].
fn swap_all(cmd: &str, doc: &mut Document, pairs: &[(NodeId, NodeId)]) -> Result<()> {
    pairs.iter().try_for_each(|(i, to)| swap_instance(doc, *i, *to).map(|_| ()).map_err(|m| bad(cmd, m)))
}

/// The texts that show in `root`, sorted.
fn texts(doc: &Document, root: NodeId) -> Vec<String> {
    let mut out: Vec<String> = doc
        .subtree(root)
        .into_iter()
        .filter_map(|id| doc.node(id))
        .filter(|n| n.visible)
        .filter_map(|n| n.kind.text().map(|t| t.characters.clone()))
        .filter(|t| !t.trim().is_empty())
        .collect();
    out.sort();
    out
}

/// The entries of `a` that `b` lacks, each as often as it is missing (both sorted).
fn missing(a: Vec<String>, mut b: Vec<String>) -> Vec<String> {
    a.into_iter().filter(|t| b.iter().position(|x| x == t).map(|i| b.remove(i)).is_none()).collect()
}

/// What points at a layer: the interactions that lead to it and the scenarios that act on it.
fn links(doc: &Document) -> Vec<(&'static str, NodeId, Option<String>)> {
    let mut out = Vec::new();
    for n in doc.nodes() {
        let ends = n.interactions.iter().flat_map(|it| figcraft_doc::proto::walk(&it.actions)).filter_map(|a| a.dest());
        out.extend(ends.map(|d| ("interaction", d, Some(n.name.clone()))));
    }
    for sc in &doc.design.scenarios {
        let acts = sc.steps.iter().filter_map(|st| if let StepAction::Gesture { node, .. } = st.action { Some(node) } else { None });
        out.extend(acts.map(|id| ("scenario", id, Some(sc.id.clone()))));
    }
    out
}

struct Swapped {
    after: Document,
    ids: Vec<NodeId>,
    texts_lost: BTreeMap<NodeId, Vec<String>>,
    links_lost: Vec<Value>,
    /// Variants in use that the kept set has no variant of the same name for.
    variants_lost: Vec<String>,
}

impl Swapped {
    fn safe(&self) -> bool {
        self.texts_lost.is_empty() && self.links_lost.is_empty() && self.variants_lost.is_empty()
    }
}

/// The consolidation on a copy.
fn on_copy(cmd: &str, doc: &Document, keep: NodeId, replace: NodeId) -> Result<Swapped> {
    let mut after = doc.clone();
    let (pairs, variants_lost) = targets(doc, keep, replace);
    swap_all(cmd, &mut after, &pairs)?;
    let ids: Vec<NodeId> = pairs.iter().map(|(i, _)| *i).collect();
    crate::normalize(&mut after, doc);
    let texts_lost = ids.iter().map(|i| (*i, missing(texts(doc, *i), texts(&after, *i)))).filter(|(_, l)| !l.is_empty()).collect();
    let mut seen = BTreeSet::new();
    let gone = |(_, layer, _): &(&str, NodeId, Option<String>)| doc.contains(*layer) && !after.contains(*layer);
    let links_lost = links(doc)
        .into_iter()
        .filter(gone)
        .filter(|l| seen.insert((l.0, l.1, l.2.clone())))
        .map(
            |(from, layer, by)| json!({"from": from, "by": by, "layer": layer, "name": doc.node(layer).map(|n| n.name.as_str()).unwrap_or_default()}),
        )
        .collect();
    Ok(Swapped { after, ids, texts_lost, links_lost, variants_lost })
}

/// The stored scenarios that walk the screens of `ids`.
fn walked(doc: &Document, ids: &[NodeId]) -> Vec<Value> {
    let mut screens = BTreeMap::new();
    for f in ids.iter().filter_map(|i| doc.top_level_frame(*i)) {
        *screens.entry(f).or_insert(0) += 1;
    }
    super::impact::scenarios(doc, &screens)
}

/// How the layers of `root` are painted and rounded, in tree order.
fn looks(doc: &Document, root: NodeId) -> Vec<Value> {
    doc.subtree(root).into_iter().filter_map(|id| doc.node(id)).map(|n| json!([n.fills, n.strokes, n.effects, n.opacity, n.corners])).collect()
}

/// Up to [`MAX_DRAWN`] of the instances, one under the other: now on the left, after on the right.
fn picture(before: &Document, after: &Document, ids: &[NodeId]) -> Option<Pixmap> {
    const GAP: f64 = 24.0;
    let mut rows = Vec::new();
    let (mut half, mut height) = (0f64, GAP);
    for id in ids.iter().filter(|id| before.node(**id).is_some_and(|n| n.visible)).take(MAX_DRAWN) {
        let (Some(a), Some(b)) = (before.world_bounds(*id), after.world_bounds(*id)) else { continue };
        half = half.max(a.width()).max(b.width());
        rows.push((*id, a, b, height));
        height += a.height().max(b.height()) + GAP;
    }
    let width = half * 2.0 + GAP * 3.0;
    if rows.is_empty() || !(width.is_finite() && height.is_finite()) {
        return None;
    }
    let scale = (MAX_SIDE / width.max(height)).min(1.0);
    let px = |v: f64| (v * scale).round();
    let mut out = Pixmap::new(px(width) as u32, px(height) as u32)?;
    out.data_mut().chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&[0xE6, 0xE8, 0xEB, 0xFF]));
    for (id, a, b, y) in rows {
        for (doc, bounds, x) in [(before, a, GAP), (after, b, GAP * 2.0 + half)] {
            if let Some(drawn) = render_area(doc, &[id], bounds, scale) {
                crate::proto_sim::blend(&mut out, &drawn, px(x) as i64, px(y) as i64);
            }
        }
    }
    Some(out)
}

fn preview(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let (keep, replace, why) = two(PREVIEW, doc, p)?;
    let done = on_copy(PREVIEW, doc, keep, replace)?;
    let safe = !why.is_empty() && done.safe();
    let Swapped { after, ids, texts_lost, links_lost, variants_lost } = done;
    let size = |d: &Document, id: NodeId| d.node(id).map(|n| [n.width, n.height].map(|v| (v * 10.0).round() / 10.0));
    let list: Vec<Value> = ids
        .iter()
        .map(|id| {
            let mut v = json!({
                "node": id,
                "name": doc.node(*id).map(|n| n.name.as_str()).unwrap_or_default(),
                "screen": doc.top_level_frame(*id).map(|f| named(doc, f)),
                "textsLost": texts_lost.get(id).cloned().unwrap_or_default(),
            });
            if let Some(o) = v.as_object_mut() {
                let (from, to) = (size(doc, *id), size(&after, *id));
                if from != to {
                    o.insert("size".into(), json!({"from": from, "to": to}));
                }
                if looks(doc, *id) != looks(&after, *id) {
                    o.insert("looks".into(), json!(true));
                }
            }
            v
        })
        .collect();
    let mut out = json!({
        "keep": named(doc, keep),
        "replace": named(doc, replace),
        "safe": safe,
        "evidence": why,
        "instances": list,
        "linksLost": links_lost,
        "variantsLost": variants_lost,
        "scenarios": walked(doc, &ids),
        "unused": instances(&after, replace).is_empty(),
    });
    if flag(PREVIEW, p, "picture")?.unwrap_or(false)
        && let (Some(pix), Some(o)) = (picture(doc, &after, &ids), out.as_object_mut())
    {
        let bytes = figcraft_render::encode_export(&pix, ExportFormat::Png, doc.color_profile).map_err(EngineError::Other)?;
        o.insert("format".into(), json!("png"));
        o.insert("width".into(), json!(pix.width()));
        o.insert("height".into(), json!(pix.height()));
        o.insert("data".into(), json!(base64::engine::general_purpose::STANDARD.encode(&bytes)));
    }
    Ok(out)
}

fn consolidate(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let (keep, replace, why) = two(APPLY, doc, p)?;
    if why.is_empty() {
        return Err(bad(
            APPLY,
            format!(
                "{} and {} aren't made alike (their layers, and the bindings or names on them): looking alike isn't a reason to make them one",
                crate::proto_sim::label(doc, keep),
                crate::proto_sim::label(doc, replace)
            ),
        ));
    }
    let done = on_copy(APPLY, doc, keep, replace)?;
    let Swapped { ids, texts_lost, links_lost, variants_lost, .. } = &done;
    if !done.safe() {
        let texts: Vec<String> = texts_lost.values().flatten().take(5).map(|t| format!("\"{}\"", crate::error::prose(t))).collect();
        return Err(bad(
            APPLY,
            format!(
                "it would lose {} texts{}, {} links to layers inside and {} variants{}: give the layers and variants of both components the same names first ({PREVIEW} lists them)",
                texts_lost.values().map(Vec::len).sum::<usize>(),
                if texts.is_empty() { String::new() } else { format!(" ({})", texts.join(", ")) },
                links_lost.len(),
                variants_lost.len(),
                if variants_lost.is_empty() { String::new() } else { format!(" ({})", crate::error::prose(&variants_lost.join(", "))) }
            ),
        ));
    }
    let out = json!({"swapped": ids, "keep": named(doc, keep), "replace": named(doc, replace), "scenarios": walked(doc, ids)});
    let (pairs, _) = targets(doc, keep, replace);
    swap_all(APPLY, s.doc_mut()?, &pairs)?;
    Ok(out)
}
