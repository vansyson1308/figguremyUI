//! `design.reusable`: what the file already has to build with, a page at a time and with how
//! much each is used, so that whoever designs next looks here before making another button.

use std::collections::BTreeMap;

use figcraft_doc::{Document, Node, NodeId, NodeKind, PropDef};
use serde_json::{Value, json};

use super::input::shown;
use crate::cmd::CommandSpec;
use crate::params::get;
use crate::{Result, Session, bad, spec};

const CMD: &str = "design.reusable";
const LIMIT: usize = 40;
const MAX_LIMIT: usize = 200;
/// Options and properties listed for one component.
const LISTED: usize = 12;
const KINDS: [&str; 3] = ["component", "style", "variable"];

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        CMD,
        "What is here to reuse",
        "{kind?: component|style|variable, query? (part of a name, any case), limit? (1–200, default 40), offset?}  before making a part, a colour or a text style: what the file has, most used first within each kind → {items: [{kind: component, id, name, uses (instances), variants? {property: [options]}, props? [names], library?} | {kind: style, id, name, type: paint|text|effect|grid, uses (layers)} | {kind: variable, id, name (Collection/name), type, uses (layers and styles bound to it), modes? (their number, when more than one)}], total, nextOffset?, counts: {component, style, variable}}. A component set is one item; place it with instance.create {component: id}. design.duplicates lists parts that were made twice",
        false,
        reusable
    )]
}

fn whole(p: &Value, key: &str, or: usize) -> Result<usize> {
    let Some(v) = get(p, key) else { return Ok(or) };
    v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(CMD, format!("`{key}` must be a whole number (got {})", shown(v))))
}

fn text<'a>(p: &'a Value, key: &str) -> Result<Option<&'a str>> {
    get(p, key).map(|v| v.as_str().ok_or_else(|| bad(CMD, format!("`{key}` must be text (got {})", shown(v))))).transpose()
}

/// The properties of a component: its variants' options, and the names of the others.
fn props(doc: &Document, n: &Node) -> (BTreeMap<String, Vec<String>>, Vec<String>) {
    let (mut variants, mut others) = (BTreeMap::<String, Vec<String>>::new(), Vec::new());
    let mains: Vec<&Node> = match n.kind {
        NodeKind::ComponentSet { .. } => n.children.iter().filter_map(|c| doc.node(*c)).collect(),
        _ => vec![n],
    };
    if matches!(n.kind, NodeKind::ComponentSet { .. }) {
        for m in &mains {
            for (key, value) in crate::components::variant_props(&m.name) {
                let options = variants.entry(key).or_default();
                if !options.contains(&value) && options.len() < LISTED {
                    options.push(value);
                }
            }
        }
    }
    for m in mains {
        let NodeKind::Component { props, .. } = &m.kind else { continue };
        for (name, def) in props {
            if !matches!(def, PropDef::Variant { .. }) && !others.contains(name) && others.len() < LISTED {
                others.push(name.clone());
            }
        }
    }
    (variants, others)
}

pub(super) fn components(doc: &Document) -> Vec<(usize, Value)> {
    let mut uses: BTreeMap<NodeId, usize> = BTreeMap::new();
    for n in doc.nodes() {
        if let NodeKind::Instance { component, .. } = n.kind {
            *uses.entry(component).or_default() += 1;
        }
    }
    let of = |id: &NodeId| uses.get(id).copied().unwrap_or(0);
    let in_set = |n: &Node| n.parent.and_then(|p| doc.node(p)).is_some_and(|p| matches!(p.kind, NodeKind::ComponentSet { .. }));
    doc.nodes()
        .filter(|n| match n.kind {
            NodeKind::ComponentSet { .. } => true,
            NodeKind::Component { .. } => !in_set(n),
            _ => false,
        })
        .map(|n| {
            let count = if matches!(n.kind, NodeKind::ComponentSet { .. }) { n.children.iter().map(of).sum() } else { of(&n.id) };
            let mut v = json!({"kind": "component", "id": n.id, "name": n.name, "uses": count});
            let (variants, others) = props(doc, n);
            if !variants.is_empty() {
                v["variants"] = json!(variants);
            }
            if !others.is_empty() {
                v["props"] = json!(others);
            }
            if let Some(library) = crate::library::library_of(doc, n.id) {
                v["library"] = json!(library);
            }
            (count, v)
        })
        .collect()
}

pub(super) fn styles(doc: &Document) -> Vec<(usize, Value)> {
    let mut uses: BTreeMap<&str, usize> = BTreeMap::new();
    for n in doc.nodes() {
        let s = &n.styles;
        for id in [&s.fill, &s.stroke, &s.effect, &s.grid, &s.text].into_iter().flatten() {
            *uses.entry(id.as_str()).or_default() += 1;
        }
    }
    doc.styles
        .iter()
        .map(|s| {
            let count = uses.get(s.id.as_str()).copied().unwrap_or(0);
            (count, json!({"kind": "style", "id": s.id, "name": s.name, "type": s.kind.type_name(), "uses": count}))
        })
        .collect()
}

pub(super) fn variables(doc: &Document) -> Vec<(usize, Value)> {
    let mut uses: BTreeMap<&str, usize> = BTreeMap::new();
    let bound = doc.nodes().flat_map(|n| n.bound.values()).chain(doc.styles.iter().flat_map(|s| s.bound.values()));
    for id in bound {
        *uses.entry(id.as_str()).or_default() += 1;
    }
    doc.variables
        .variables
        .iter()
        .map(|v| {
            let count = uses.get(v.id.as_str()).copied().unwrap_or(0);
            let mut out = json!({"kind": "variable", "id": v.id, "name": crate::proto_sim::vars::full_name(doc, v), "type": v.kind, "uses": count});
            if v.values.len() > 1 {
                out["modes"] = json!(v.values.len());
            }
            (count, out)
        })
        .collect()
}

fn reusable(s: &mut Session, p: &Value) -> Result<Value> {
    let kind = text(p, "kind")?;
    if let Some(k) = kind.filter(|k| !KINDS.contains(k)) {
        return Err(bad(CMD, format!("`kind` must be {} (got {})", KINDS.join(", "), shown(&json!(k)))));
    }
    let query = text(p, "query")?.map(|q| q.trim().to_lowercase()).filter(|q| !q.is_empty());
    let (limit, offset) = (whole(p, "limit", LIMIT)?.clamp(1, MAX_LIMIT), whole(p, "offset", 0)?);
    let doc = s.doc()?;
    let mut counts = serde_json::Map::new();
    let mut all = Vec::new();
    for (name, mut found) in KINDS.into_iter().zip([components(doc), styles(doc), variables(doc)]) {
        let called = |v: &Value| v["name"].as_str().unwrap_or_default().to_lowercase();
        found.retain(|(_, v)| query.as_ref().is_none_or(|q| called(v).contains(q.as_str())));
        counts.insert(name.into(), json!(found.len()));
        if kind.is_none_or(|k| k == name) {
            // Stable: as many uses keep the file's order.
            found.sort_by_key(|x| std::cmp::Reverse(x.0));
            all.extend(found.into_iter().map(|(_, v)| v));
        }
    }
    let total = all.len();
    let items: Vec<Value> = all.into_iter().skip(offset).take(limit).collect();
    let next = offset.saturating_add(items.len());
    let mut out = json!({"items": items, "total": total, "counts": counts});
    if next < total && next > offset {
        out["nextOffset"] = json!(next);
    }
    Ok(out)
}
