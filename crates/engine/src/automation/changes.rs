//! What changed in the document since a revision somebody read it at: which layers, which of their
//! properties (as `inspect` names them, before and after) and who changed them. A refused
//! conditional change (`ifRevision`) lists the same layers, so whoever was refused can look at
//! those again and nothing else.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Document, NodeId, Sizing};
use serde_json::{Map, Value, json};

use crate::doc_state::DocState;
use crate::error::{bad, prose};
use crate::{EngineError, Result, Session, USER_AUTHOR, changed_nodes, inspect};

const CMD: &str = "doc.changes";
/// The layers one answer lists when it isn't told, and at most.
const PAGE: usize = 50;
const MAX_PAGE: usize = 200;
/// The longest value shown (chars of its JSON); a longer text is cut, anything else left out.
const MAX_VALUE: usize = 400;
/// Layers a refused change names.
const IN_CONFLICT: usize = 20;
/// Layers looked at for a refused change.
const LOOKED_AT: usize = 2_000;

/// One layer that isn't as it was.
#[derive(Clone, Debug, PartialEq)]
pub struct Changed {
    pub node: NodeId,
    pub name: String,
    /// `added`, `removed` or `changed`.
    pub kind: &'static str,
    /// The properties that differ (none for a layer added or removed).
    pub fields: Vec<String>,
    /// Who made a change to it since: agents by name, [`USER_AUTHOR`].
    pub by: Vec<String>,
}

impl Changed {
    pub fn to_json(&self) -> Value {
        json!({"id": self.node, "name": self.name, "change": self.kind, "fields": self.fields, "by": self.by})
    }

    /// `12 "Consent" (characters)` for a message.
    pub fn say(&self) -> String {
        let what =
            if self.kind == "changed" { self.fields.iter().take(4).map(String::as_str).collect::<Vec<_>>().join(", ") } else { self.kind.into() };
        format!("{} \"{}\" ({what})", self.node, prose(&self.name))
    }
}

/// The layers changed between two revisions of a tab that are still remembered, in file order,
/// those removed last.
fn between(ds: &DocState, from: u64, to: u64) -> Option<Layers<'_>> {
    let states = ds.states_between(from, to);
    let (first, last) = (states.first()?, states.last()?);
    if first.0 != from || last.0 != to {
        return None;
    }
    let mut by: BTreeMap<NodeId, BTreeSet<String>> = BTreeMap::new();
    for pair in states.windows(2) {
        let [(_, a), (revision, b)] = pair else { continue };
        let who = ds.author_of(*revision).unwrap_or_else(|| USER_AUTHOR.to_string());
        for id in changed_nodes(b, a).into_iter().chain(changed_nodes(a, b).into_iter().filter(|id| !b.contains(*id))) {
            by.entry(id).or_default().insert(who.clone());
        }
    }
    Some(Layers { before: first.1, now: last.1, by })
}

struct Layers<'a> {
    before: &'a Document,
    now: &'a Document,
    by: BTreeMap<NodeId, BTreeSet<String>>,
}

impl Layers<'_> {
    /// The layers somebody changed, in file order; those gone last.
    fn ids(&self) -> Vec<NodeId> {
        let mut out: Vec<NodeId> = Vec::with_capacity(self.by.len());
        let mut stack: Vec<NodeId> = self.now.pages.iter().rev().copied().collect();
        // A file whose layers link in a circle must not hang this.
        let mut left = self.now.node_count().saturating_add(self.now.pages.len());
        while let Some(id) = stack.pop() {
            if left == 0 {
                break;
            }
            left -= 1;
            if self.by.contains_key(&id) {
                out.push(id);
            }
            stack.extend(self.now.node(id).into_iter().flat_map(|n| n.children.iter().rev().copied()));
        }
        out.extend(self.by.keys().filter(|id| !self.now.contains(**id) && self.before.contains(**id)));
        out
    }

    /// What differs about `id`, with both values; `None` when nothing does (changed and changed
    /// back, or changed by nothing a layer says).
    fn differs(&self, id: NodeId) -> Option<(&'static str, Map<String, Value>)> {
        let (a, b) = match (self.before.node(id), self.now.node(id)) {
            (Some(a), Some(b)) => (a, b),
            (None, Some(_)) => return Some(("added", Map::new())),
            (Some(_), None) => return Some(("removed", Map::new())),
            (None, None) => return None,
        };
        if a == b {
            return None;
        }
        let read = |doc: &Document| match inspect::node_json(doc, id, 0) {
            Value::Object(o) => o,
            _ => Map::new(),
        };
        let (was, is) = (read(self.before), read(self.now));
        let mut out = Map::new();
        // Where it is on the page follows from what is listed anyway; children are named below.
        for key in was.keys().chain(is.keys()).filter(|k| !["absoluteBounds", "childCount"].contains(&k.as_str())) {
            let (x, y) = (was.get(key).unwrap_or(&Value::Null), is.get(key).unwrap_or(&Value::Null));
            if x != y && !out.contains_key(key) {
                out.insert(key.clone(), json!({"before": shown(x), "after": shown(y)}));
            }
        }
        if a.children != b.children {
            out.insert("children".into(), json!({"before": shown(&json!(a.children)), "after": shown(&json!(b.children))}));
        }
        if a.parent != b.parent {
            out.insert("parent".into(), json!({"before": a.parent, "after": b.parent}));
        }
        (!out.is_empty()).then_some(("changed", out))
    }

    fn name(&self, id: NodeId) -> String {
        self.now.node(id).or_else(|| self.before.node(id)).map(|n| n.name.clone()).unwrap_or_default()
    }

    fn authors(&self, id: NodeId) -> Vec<String> {
        self.by.get(&id).into_iter().flatten().cloned().collect()
    }
}

/// A value as the answer shows it.
fn shown(v: &Value) -> Value {
    match v {
        Value::String(s) if s.chars().count() > MAX_VALUE => Value::String(s.chars().take(MAX_VALUE).chain(['…']).collect()),
        Value::Array(_) | Value::Object(_) if v.to_string().len() > MAX_VALUE => json!("(long: read the layer)"),
        v => v.clone(),
    }
}

/// The parts of the file beside its layers that differ.
fn file_parts(a: &Document, b: &Document) -> Vec<String> {
    let mut out: Vec<String> = [
        ("name", a.name != b.name),
        ("pages", a.pages != b.pages),
        ("styles", a.styles != b.styles),
        ("variables", a.variables != b.variables),
        ("comments", a.comments != b.comments),
        ("libraries", a.libraries != b.libraries),
    ]
    .into_iter()
    .filter(|(_, differs)| *differs)
    .map(|(name, _)| name.to_string())
    .collect();
    if a.design != b.design {
        let read = |d: &Document| serde_json::to_value(&*d.design).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let (x, y) = (read(a), read(b));
        let keys: BTreeSet<&String> = x.keys().chain(y.keys()).filter(|k| !["counters", "briefRevision"].contains(&k.as_str())).collect();
        out.extend(keys.into_iter().filter(|k| x.get(*k) != y.get(*k)).map(|k| format!("design.{k}")));
    }
    out
}

/// The layers a refused change names ([`crate::error::Conflict`]): those changed between the two
/// revisions, and whether there are more.
pub(crate) fn for_conflict(ds: &DocState, expected: u64, actual: u64) -> (Vec<Changed>, bool) {
    let Some(l) = between(ds, expected, actual) else { return (Vec::new(), false) };
    let ids = l.ids();
    let mut out = Vec::new();
    let mut more = ids.len() > LOOKED_AT;
    for id in ids.into_iter().take(LOOKED_AT) {
        let Some((kind, fields)) = l.differs(id) else { continue };
        if out.len() == IN_CONFLICT {
            more = true;
            break;
        }
        out.push(Changed { node: id, name: l.name(id), kind, fields: fields.keys().cloned().collect(), by: l.authors(id) });
    }
    (out, more)
}

/// `doc.changes`.
pub(crate) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let since =
        p.get("since").and_then(Value::as_u64).ok_or_else(|| bad(CMD, "`since` must be a revision number (from `doc.list`, or a tool's result)"))?;
    let count = |key: &str, or: usize| match p.get(key) {
        None | Some(Value::Null) => Ok(or),
        Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(CMD, format!("`{key}` must be a whole number"))),
    };
    let (offset, limit) = (count("offset", 0)?, count("limit", PAGE)?.clamp(1, MAX_PAGE));
    let others = match p.get("others") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(CMD, "`others` must be a boolean"))?,
    };
    let me = s.agent.clone().unwrap_or_else(|| USER_AUTHOR.to_string());
    let ds = s.ds()?;
    let now = ds.doc_revision();
    if since > now {
        return Err(bad(
            CMD,
            format!(
                "`since`: the document has never been at revision {since}; it is at {now} (was another document meant, or was the app restarted?)"
            ),
        ));
    }
    let made: Vec<Value> = ds.changes_since(since).iter().map(crate::Change::to_json).collect();
    let mut out = json!({"document": {"id": ds.uid, "name": ds.doc.name}, "since": since, "revision": now, "changes": made});
    let Some(l) = between(ds, since, now) else {
        out["known"] = json!(false);
        out["note"] = json!(format!("revision {since} is no longer remembered: read the document again"));
        return Ok(out);
    };
    let mut layers: Vec<Value> = Vec::new();
    let (mut total, mut next) = (0usize, None);
    for id in l.ids() {
        let by = l.authors(id);
        if others && by.iter().all(|a| *a == me) {
            continue;
        }
        let Some((kind, properties)) = l.differs(id) else { continue };
        total += 1;
        if total <= offset {
            continue;
        }
        if layers.len() == limit {
            next = next.or(Some(offset.saturating_add(limit)));
            continue;
        }
        let mut e = json!({"id": id, "name": l.name(id), "change": kind, "by": by});
        if let Some(n) = l.now.node(id).or_else(|| l.before.node(id)) {
            e["type"] = json!(n.kind.type_name());
        }
        let doc = if l.now.contains(id) { l.now } else { l.before };
        if let Some(f) = doc.top_level_frame(id).filter(|f| *f != id) {
            e["screen"] = json!(f);
        }
        if !properties.is_empty() {
            e["properties"] = Value::Object(properties);
        }
        layers.push(e);
    }
    out["known"] = json!(true);
    out["layers"] = json!(layers);
    out["total"] = json!(total);
    if let Some(n) = next {
        out["nextOffset"] = json!(n);
    }
    out["file"] = json!(file_parts(l.before, l.now));
    Ok(out)
}

/// An AI agent doesn't change a layer somebody locked, or anything in it: refuse what it did to
/// one (`before` → `now`), unless it took the lock off. What follows from a change around the
/// layer is no change to it: this runs before the file is laid out again, and a frame resized
/// with the layer inside takes it along.
pub(crate) fn check_locks(cmd: &str, before: &Document, now: &Document) -> Result<()> {
    let refuse = |id: NodeId| {
        let holder = std::iter::once(id).chain(before.ancestors(id)).find(|a| before.node(*a).is_some_and(|n| n.locked)).unwrap_or(id);
        let name = before.node(holder).map(|n| n.name.clone()).unwrap_or_default();
        Err(EngineError::Locked { cmd: cmd.to_string(), node: holder, name })
    };
    let locked = |doc: &Document, id: NodeId| std::iter::once(id).chain(doc.ancestors(id)).any(|a| doc.node(a).is_some_and(|n| n.locked));
    for id in changed_nodes(before, now) {
        let Some(a) = before.node(id).filter(|_| locked(before, id)) else { continue };
        let Some(b) = now.node(id) else { return refuse(id) };
        if !locked(now, id) {
            continue;
        }
        if a == b {
            continue;
        }
        // The frame around it was resized or laid out otherwise and took it along.
        let around = a.parent.and_then(|p| before.node(p).zip(now.node(p)));
        let carried = around.is_some_and(|(p, q)| p.layout != q.layout || (p.width, p.height) != (q.width, q.height));
        // Its place in an auto layout frame, and its size where it fills one, follow from the rest.
        let laid_out = around.is_some_and(|(p, q)| p.layout.is_some() && q.layout.is_some()) && !a.child_layout.absolute;
        let mut rest = b.clone();
        if carried || laid_out {
            rest.transform = a.transform;
        }
        if carried || (laid_out && a.child_layout.sizing_h == Sizing::Fill) {
            rest.width = a.width;
        }
        if carried || (laid_out && a.child_layout.sizing_v == Sizing::Fill) {
            rest.height = a.height;
        }
        if *a != rest {
            return refuse(id);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
