//! `design.impact`: what an edit to something shared would reach, before it is made. A main
//! component is mirrored by its instances, a variable is read by layers, styles, other variables
//! and interactions, a style is worn by layers: this lists them, says which copies keep a value
//! of their own (an override stays when its main component changes) and names the screens and the
//! stored scenarios to look at again. It reads the file and changes nothing.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Document, Node, NodeId, NodeKind};
use serde_json::{Value, json};

use super::input::{req_layer, shown};
use crate::assets::components::{OVERRIDE_GROUPS, instances_of};
use crate::cmd::CommandSpec;
use crate::error::{bad_param, prose};
use crate::params::get;
use crate::{Result, Session, bad, spec};

const CMD: &str = "design.impact";
const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 1000;

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "design.impact",
        "What an edit would reach",
        "{node (a main component, a component set, or a layer inside a main component) | variable (id, `Collection/name`, or a name only one has) | style (id or name): exactly one, fields?: [the property groups the edit would change: fills, strokes, characters, …] (with `node`: a copy that overrides one of them is `kept`), limit? (uses listed, 1–1000, default 100), offset? (default 0)}  before editing something shared: what uses it, without changing anything → {subject: {kind: component|componentSet|layer|variable|style, id, name}, total (uses), uses: [{node, name, via: instance (an instance of the component) | copy (the same layer inside an instance) | binding (a layer reads the variable) | style (a layer wears the style, or a style that reads the variable) | interaction (reads or sets the variable), fields? (what is bound), instance? (the instance it is in), screen: {id, name} | null, page: {id, name}, overrides? [property groups with a value of its own], kept? (with `fields`: true when it keeps its own value for one of them)}], more (uses after these), screens: [{id, name, uses}], through?: {variables: [{id, name}] (that read this one), styles: [{id, name}]}, scenarios: [{id, name}] (stored ones that start on or act on those screens: run them again after the edit), kept? (with `fields`: how many copies keep their own)}",
        false,
        impact
    )]
}

/// One thing that uses the subject.
struct Use {
    node: NodeId,
    via: &'static str,
    fields: Vec<String>,
    overrides: BTreeSet<String>,
}

/// What the edit is about, and what uses it.
struct Found {
    kind: &'static str,
    id: Value,
    name: String,
    uses: Vec<Use>,
    variables: Vec<Value>,
    styles: Vec<Value>,
}

/// The nearest instance around `id`, not `id` itself.
fn instance_around(doc: &Document, id: NodeId) -> Option<NodeId> {
    doc.ancestors(id).into_iter().find(|a| doc.node(*a).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. })))
}

/// The override groups of an instance, its own and those of the layers in it.
fn overrides_in(doc: &Document, instance: NodeId) -> BTreeSet<String> {
    doc.subtree(instance).into_iter().filter_map(|id| doc.node(id)).flat_map(|n| n.overrides.iter().cloned()).collect()
}

fn components(doc: &Document, node: &Node) -> Option<(&'static str, Vec<NodeId>)> {
    match &node.kind {
        NodeKind::Component { .. } => Some(("component", vec![node.id])),
        NodeKind::ComponentSet { .. } => {
            let variants = node.children.iter().copied();
            Some(("componentSet", variants.filter(|c| doc.node(*c).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. }))).collect()))
        }
        _ => None,
    }
}

fn of_node(doc: &Document, id: NodeId) -> Result<Found> {
    let Some(node) = doc.node(id) else { return Err(bad_param(CMD, "node", format!("`node`: no layer {id}"))) };
    let found = |kind, uses| Found { kind, id: json!(id), name: node.name.clone(), uses, variables: Vec::new(), styles: Vec::new() };
    if let Some((kind, mains)) = components(doc, node) {
        let uses = mains.into_iter().flat_map(|m| instances_of(doc, m));
        let uses = uses.map(|node| Use { node, via: "instance", fields: Vec::new(), overrides: overrides_in(doc, node) }).collect();
        return Ok(found(kind, uses));
    }
    if !doc.ancestors(id).into_iter().any(|a| doc.node(a).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. }))) {
        return Err(bad_param(
            CMD,
            "node",
            format!(
                "`node`: {} is used nowhere else: give a main component, a component set or a layer inside one",
                crate::proto_sim::label(doc, id)
            ),
        ));
    }
    // The copies of the layer, and the copies of those in instances of a component that holds one.
    let mut copies: BTreeMap<NodeId, Vec<&Node>> = BTreeMap::new();
    for n in doc.nodes() {
        if let Some(main) = n.source {
            copies.entry(main).or_default().push(n);
        }
    }
    let (mut uses, mut seen, mut from) = (Vec::new(), BTreeSet::from([id]), vec![id]);
    while let Some(main) = from.pop() {
        for n in copies.get(&main).into_iter().flatten() {
            if seen.insert(n.id) {
                uses.push(Use { node: n.id, via: "copy", fields: Vec::new(), overrides: n.overrides.clone() });
                from.push(n.id);
            }
        }
    }
    Ok(found("layer", uses))
}

/// The layers wearing one of `styles`.
fn wearing(doc: &Document, styles: &BTreeSet<&str>) -> Vec<Use> {
    let worn = |n: &Node| {
        let s = &n.styles;
        let slots = [("fill", &s.fill), ("stroke", &s.stroke), ("effect", &s.effect), ("grid", &s.grid), ("text", &s.text)];
        slots.into_iter().filter(|(_, id)| id.as_deref().is_some_and(|id| styles.contains(id))).map(|(slot, _)| slot.to_string()).collect::<Vec<_>>()
    };
    doc.nodes().map(|n| Use { node: n.id, via: "style", fields: worn(n), overrides: n.overrides.clone() }).filter(|u| !u.fields.is_empty()).collect()
}

fn of_variable(doc: &Document, key: &str) -> Result<Found> {
    let v = crate::proto_sim::find_variable(doc, key).map_err(|why| bad_param(CMD, "variable", format!("`variable`: {why}")))?;
    // What reads it through other variables sees the change too.
    let mut ids = BTreeSet::from([v.id.as_str()]);
    let mut variables = Vec::new();
    loop {
        let reads = |o: &figcraft_doc::Variable| {
            !ids.contains(o.id.as_str()) && o.values.values().flat_map(|x| x.references()).any(|r| ids.contains(r.as_str()))
        };
        let more: Vec<_> = doc.variables.variables.iter().filter(|o| reads(o)).collect();
        if more.is_empty() {
            break;
        }
        for o in more {
            ids.insert(&o.id);
            variables.push(json!({"id": o.id, "name": o.name}));
        }
    }
    let styles: Vec<_> = doc.styles.iter().filter(|s| s.bound.values().any(|b| ids.contains(b.as_str()))).collect();
    let mut uses: Vec<Use> = Vec::new();
    for n in doc.nodes() {
        let fields: Vec<String> = n.bound.iter().filter(|(_, b)| ids.contains(b.as_str())).map(|(f, _)| f.clone()).collect();
        if !fields.is_empty() {
            uses.push(Use { node: n.id, via: "binding", fields, overrides: n.overrides.clone() });
        }
        let named = |x: &str| ids.contains(x) || crate::proto_sim::find_variable(doc, x).is_ok_and(|v| ids.contains(v.id.as_str()));
        let acts = |it: &figcraft_doc::proto::Interaction| it.actions.iter().flat_map(|a| a.variables()).any(named);
        let on: Vec<String> = n.interactions.iter().filter(|it| acts(it)).map(|it| it.trigger.label().to_string()).collect();
        if !on.is_empty() {
            uses.push(Use { node: n.id, via: "interaction", fields: on, overrides: BTreeSet::new() });
        }
    }
    uses.extend(wearing(doc, &styles.iter().map(|s| s.id.as_str()).collect()));
    let styles = styles.iter().map(|s| json!({"id": s.id, "name": s.name})).collect();
    Ok(Found { kind: "variable", id: json!(v.id), name: v.name.clone(), uses, variables, styles })
}

fn of_style(doc: &Document, key: &str) -> Result<Found> {
    let mut named = doc.styles.iter().filter(|s| s.name == key);
    let style = match doc.styles.iter().find(|s| s.id == key) {
        Some(s) => s,
        None => match (named.next(), named.next()) {
            (Some(s), None) => s,
            (Some(_), Some(_)) => return Err(bad_param(CMD, "style", format!("`style`: several styles are named `{}`: give its id", prose(key)))),
            (None, _) => return Err(bad_param(CMD, "style", format!("`style`: there is no style `{}`", prose(key)))),
        },
    };
    let uses = wearing(doc, &BTreeSet::from([style.id.as_str()]));
    Ok(Found { kind: "style", id: json!(style.id), name: style.name.clone(), uses, variables: Vec::new(), styles: Vec::new() })
}

fn count(p: &Value, key: &str, default: usize, range: std::ops::RangeInclusive<usize>) -> Result<usize> {
    let Some(v) = get(p, key) else { return Ok(default) };
    let n = v.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| range.contains(n));
    n.ok_or_else(|| bad_param(CMD, key, format!("`{key}` must be a whole number from {} to {} (got {})", range.start(), range.end(), shown(v))))
}

fn fields(p: &Value) -> Result<Option<Vec<String>>> {
    let Some(v) = get(p, "fields") else { return Ok(None) };
    let known = |x: &Value| x.as_str().filter(|f| OVERRIDE_GROUPS.contains(f)).map(str::to_string);
    let list = v.as_array().and_then(|l| l.iter().map(known).collect::<Option<Vec<_>>>()).filter(|l| !l.is_empty());
    list.map(Some).ok_or_else(|| bad_param(CMD, "fields", format!("`fields` must be a list of {} (got {})", OVERRIDE_GROUPS.join(", "), shown(v))))
}

/// The stored scenarios that start on one of `screens` or act on a layer of one.
pub(super) fn scenarios(doc: &Document, screens: &BTreeMap<NodeId, usize>) -> Vec<Value> {
    let on = |id: NodeId| doc.top_level_frame(id).is_some_and(|f| screens.contains_key(&f));
    let touches = |s: &&figcraft_doc::design::Scenario| {
        on(s.start) || s.steps.iter().any(|st| matches!(st.action, figcraft_doc::design::StepAction::Gesture { node, .. } if on(node)))
    };
    doc.design.scenarios.iter().filter(touches).map(|s| json!({"id": s.id, "name": s.name})).collect()
}

fn impact(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let text = |key: &str| {
        let v = get(p, key)?;
        Some(
            v.as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or_else(|| bad_param(CMD, key, format!("`{key}` must be an id or a name (got {})", shown(v)))),
        )
    };
    let mut found = match (get(p, "node"), text("variable"), text("style")) {
        (Some(_), None, None) => of_node(doc, req_layer(CMD, doc, p, "node")?)?,
        (None, Some(v), None) => of_variable(doc, v?)?,
        (None, None, Some(v)) => of_style(doc, v?)?,
        _ => return Err(bad(CMD, "give exactly one of `node`, `variable` and `style`: what the edit would change")),
    };
    let fields = fields(p)?;
    let (limit, offset) = (count(p, "limit", DEFAULT_LIMIT, 1..=MAX_LIMIT)?, count(p, "offset", 0, 0..=usize::MAX)?);
    found.uses.sort_by_key(|u| (u.node, u.via));
    let kept = |u: &Use| fields.as_ref().map(|f| f.iter().any(|g| u.overrides.contains(g)));
    let name = |id: NodeId| json!({"id": id, "name": doc.node(id).map(|n| n.name.as_str()).unwrap_or_default()});
    let mut screens: BTreeMap<NodeId, usize> = BTreeMap::new();
    for f in found.uses.iter().filter_map(|u| doc.top_level_frame(u.node)) {
        *screens.entry(f).or_default() += 1;
    }
    let uses: Vec<Value> = found
        .uses
        .iter()
        .skip(offset)
        .take(limit)
        .map(|u| {
            let mut v = json!({
                "node": u.node,
                "name": doc.node(u.node).map(|n| n.name.as_str()).unwrap_or_default(),
                "via": u.via,
                "screen": doc.top_level_frame(u.node).map(name),
                "page": doc.page_of(u.node).map(name),
            });
            if let Some(o) = v.as_object_mut() {
                if !u.fields.is_empty() {
                    o.insert("fields".into(), json!(u.fields));
                }
                if let Some(i) = instance_around(doc, u.node) {
                    o.insert("instance".into(), json!(i));
                }
                if !u.overrides.is_empty() {
                    o.insert("overrides".into(), json!(u.overrides));
                }
                if let Some(k) = kept(u) {
                    o.insert("kept".into(), json!(k));
                }
            }
            v
        })
        .collect();
    let total = found.uses.len();
    let mut out = json!({
        "subject": {"kind": found.kind, "id": found.id, "name": found.name},
        "total": total,
        "more": total.saturating_sub(offset.saturating_add(uses.len())),
        "uses": uses,
        "screens": screens.iter().map(|(id, n)| json!({"id": id, "name": doc.node(*id).map(|n| n.name.as_str()).unwrap_or_default(), "uses": n})).collect::<Vec<_>>(),
        "scenarios": scenarios(doc, &screens),
    });
    if let Some(o) = out.as_object_mut() {
        if found.kind == "variable" {
            o.insert("through".into(), json!({"variables": found.variables, "styles": found.styles}));
        }
        if fields.is_some() {
            o.insert("kept".into(), json!(found.uses.iter().filter(|u| kept(u) == Some(true)).count()));
        }
    }
    Ok(out)
}
