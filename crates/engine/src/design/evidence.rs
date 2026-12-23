//! `design.evidence.*`: what is known about the design, how it became known and whether that
//! still holds. A record keeps a digest of everything it depends on (the screens it was about,
//! the components, styles and variables they use, the steps of its scenario); when one of those
//! changes the record is `stale` and says nothing about the design as it is now.
//!
//! The kinds are never mixed: the simulator's word, a picture somebody looked at, the prototype
//! played, a person watched. An AI agent records what it computed or looked at as its own, and
//! what somebody else saw only in their name.

use std::collections::BTreeSet;

use figcraft_doc::design::{Evidence, EvidenceKind, Scenario};
use figcraft_doc::proto::{Action, walk};
use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::{Value, json};

use super::input::{actor, agent, author_name, edit, entry_ids, flag, layers, req_choice, req_entry_id, req_text, room_for, text};
use crate::cmd::CommandSpec;
use crate::params::get;
use crate::{Result, Session, bad, spec};

/// Who the simulator's records are by.
const SIMULATOR: &str = "simulator";
/// Layers one digest looks at: past this it is of the first ones (a file can hold any number).
const MAX_LAYERS: usize = 50_000;

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "design.evidence.simulate",
            "Record scenario results",
            "{scenarios?: [ids] (default: every stored one)}  run them on the simulator and keep each result as evidence of kind `simulated`, in place of the last one for that scenario; a failure is kept as a failure → {evidence: [as design.evidence.list], passed, failed}",
            true,
            simulate
        ),
        spec!(
            "design.evidence.add",
            "Record what was seen",
            "{kind: rendered (somebody looked at a picture) | player (somebody played the prototype in the app) | human (somebody watched a person use it), claim (what it is evidence for), passed: true|false (whether it held), result? (what was seen), nodes?: [the screens and layers looked at], scenario? (its id; at least one of the two), source? (who saw it; default: whoever runs this)}  An AI agent must name the `source` of player and human evidence: it passes on what somebody else saw, and can't have seen it → {evidence}",
            true,
            add
        ),
        spec!(
            "design.evidence.list",
            "List evidence",
            "{stale?: true (only what no longer holds) | false (only what does)}  → {evidence: [{id, kind: simulated|rendered|player|human, claim, scenario?, nodes?, passed, result?, source, recordedBy?, at (seconds since 1970, UTC), stale (what it depends on changed since: the screens, or a component, style, variable or step they use), why? (what is gone)}], counts: {simulated, rendered, player, human, stale, failed}}",
            false,
            list
        ),
        spec!("design.evidence.remove", "Remove evidence", "{id}  an AI agent removes only what it recorded → {removed}", true, remove),
    ]
}

/// A digest (64-bit FNV-1a, in hex) that is the same on every machine and after a save and a reopen.
struct Digest(u64);

impl Digest {
    fn bytes(&mut self, b: &[u8]) {
        for x in b {
            self.0 = (self.0 ^ u64::from(*x)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.0 = (self.0 ^ 0xff).wrapping_mul(0x0000_0100_0000_01b3);
    }

    fn value(&mut self, v: &Value, words: &mut dyn FnMut(&str)) {
        match v {
            Value::Null => self.bytes(b"-"),
            Value::Bool(b) => self.bytes(if *b { b"t" } else { b"f" }),
            // As close as a file keeps them: writing and reading a number may move its last digit.
            Value::Number(n) => self.bytes(format!("{:.4}", n.as_f64().unwrap_or(0.0) + 0.0).as_bytes()),
            Value::String(s) => {
                words(s);
                self.bytes(s.as_bytes());
            }
            Value::Array(a) => {
                self.bytes(b"[");
                a.iter().for_each(|v| self.value(v, words));
                self.bytes(b"]");
            }
            Value::Object(o) => {
                self.bytes(b"{");
                // By name, whatever order they were written in.
                let sorted: std::collections::BTreeMap<&String, &Value> = o.iter().collect();
                for (k, v) in sorted {
                    words(k);
                    self.bytes(k.as_bytes());
                    self.value(v, words);
                }
                self.bytes(b"}");
            }
        }
    }
}

/// What of a layer doesn't show and does nothing: no reason for what was seen not to hold.
const UNSEEN: [&str; 8] = ["parent", "locked", "exports", "guides", "devStatus", "devChanged", "pluginData", "annotations"];

/// A digest of `roots` as they are: every layer in them, what it plays, and the components,
/// styles and variables it takes from; and of `scenario`'s steps. Where a screen stands on the
/// page and what its layers are called don't count.
pub(super) fn basis(doc: &Document, roots: &[NodeId], scenario: Option<&Scenario>) -> String {
    let mut d = Digest(0xcbf2_9ce4_8422_2325);
    let mut tokens: BTreeSet<String> = BTreeSet::new();
    let known = |s: &str| doc.variables.get_by_id(s).is_some() || doc.styles.iter().any(|st| st.id == *s);
    let mut seen: BTreeSet<NodeId> = BTreeSet::new();
    let mut queue: Vec<NodeId> = roots.iter().rev().copied().collect();
    let mut looked = 0usize;
    while let Some(root) = queue.pop() {
        if !seen.insert(root) {
            continue;
        }
        let Some(top) = doc.node(root) else {
            d.bytes(b"gone");
            continue;
        };
        let placed = top.parent.and_then(|p| doc.node(p)).is_some_and(|p| !p.is_page());
        for id in doc.subtree(root) {
            looked += 1;
            if looked > MAX_LAYERS {
                break;
            }
            let Some(n) = doc.node(id) else { continue };
            seen.insert(id);
            let main = |id: NodeId| match doc
                .node(id)
                .and_then(|n| n.parent)
                .filter(|p| doc.node(*p).is_some_and(|p| matches!(p.kind, NodeKind::ComponentSet { .. })))
            {
                Some(set) => set,
                None => id,
            };
            if let NodeKind::Instance { component, .. } = n.kind {
                queue.push(main(component));
            }
            for a in n.interactions.iter().flat_map(|i| walk(&i.actions)) {
                if let Action::ChangeTo { dest, .. } = a {
                    queue.push(main(*dest));
                }
            }
            let mut v = serde_json::to_value(n).unwrap_or(Value::Null);
            if let Some(o) = v.as_object_mut() {
                o.retain(|k, _| !UNSEEN.contains(&k.as_str()));
                // A component's name says which variant it is; another layer's is only a label.
                if !matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. }) {
                    o.remove("name");
                }
                if id == root && !placed {
                    o.remove("transform");
                }
            }
            d.value(&v, &mut |w| {
                if known(w) {
                    tokens.insert(w.to_string());
                }
            });
        }
    }
    if let Some(sc) = scenario {
        let v = json!({"start": sc.start, "steps": sc.steps, "expect": sc.expect});
        d.value(&v, &mut |_| {});
    }
    // What the tokens say, through any number of aliases.
    let mut done: BTreeSet<String> = BTreeSet::new();
    while let Some(id) = tokens.iter().find(|t| !done.contains(*t)).cloned() {
        let v = match doc.variables.get_by_id(&id) {
            Some(var) => serde_json::to_value(var),
            None => serde_json::to_value(doc.styles.iter().find(|s| s.id == id)),
        };
        d.value(&v.unwrap_or(Value::Null), &mut |w| {
            if known(w) {
                tokens.insert(w.to_string());
            }
        });
        done.insert(id);
    }
    format!("{:016x}", d.0)
}

/// What a record depends on that is no longer in the file.
fn gone(doc: &Document, e: &Evidence) -> Option<String> {
    if !e.scenario.is_empty() && !doc.design.scenarios.iter().any(|s| s.id == e.scenario) {
        return Some(format!("scenario {} is gone", e.scenario));
    }
    e.nodes.iter().find(|n| !doc.contains(**n)).map(|n| format!("layer {n} is gone"))
}

/// Whether what `e` depends on is no longer as it was, and what is missing when something is.
pub(super) fn stale(doc: &Document, e: &Evidence) -> (bool, Option<String>) {
    let why = gone(doc, e);
    let scenario = doc.design.scenarios.iter().find(|s| s.id == e.scenario);
    (why.is_some() || basis(doc, &e.nodes, scenario) != e.basis, why)
}

pub(super) fn as_json(doc: &Document, e: &Evidence) -> Value {
    let mut v = json!(e);
    let (stale, why) = stale(doc, e);
    if let Some(o) = v.as_object_mut() {
        o.remove("basis");
        o.insert("stale".into(), json!(stale));
        if let Some(why) = why {
            o.insert("why".into(), json!(why));
        }
    }
    v
}

fn simulate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "design.evidence.simulate";
    let only = entry_ids(cmd, p, "scenarios")?;
    let who = actor(s);
    edit(s, |ctx, doc| {
        if let Some(id) = only.iter().flatten().find(|id| !ctx.scenarios.iter().any(|sc| sc.id == **id)) {
            return Err(bad(cmd, format!("`scenarios`: no scenario {id}")));
        }
        let chosen: Vec<Scenario> = ctx.scenarios.iter().filter(|sc| only.as_ref().is_none_or(|o| o.contains(&sc.id))).cloned().collect();
        if chosen.is_empty() {
            return Err(bad(cmd, "no scenario is stored, so nothing was run (store one with proto.scenario.add)"));
        }
        let at = crate::cmd::comment::now_secs();
        let (mut out, mut failed) = (Vec::new(), 0usize);
        for sc in &chosen {
            let r = crate::proto_verify::played(doc, sc);
            failed += usize::from(!r.passed);
            let mut e = Evidence {
                kind: EvidenceKind::Simulated,
                claim: if sc.purpose.is_empty() { sc.name.clone() } else { format!("{}: {}", sc.name, sc.purpose) },
                scenario: sc.id.clone(),
                basis: basis(doc, &r.shown, Some(sc)),
                nodes: r.shown,
                passed: r.passed,
                result: r.says,
                source: SIMULATOR.into(),
                recorded_by: who.clone(),
                at,
                ..Evidence::default()
            };
            e.claim = figcraft_format::clip(&e.claim, 400);
            let mine = |x: &Evidence| x.kind == EvidenceKind::Simulated && x.scenario == sc.id;
            match ctx.evidence.iter().position(mine).and_then(|i| ctx.evidence.get(i).map(|x| (i, x.id.clone()))) {
                Some((i, id)) => {
                    e.id = id;
                    if let Some(old) = ctx.evidence.get_mut(i) {
                        *old = e.clone();
                    }
                }
                None => {
                    room_for(cmd, "pieces of evidence", ctx.evidence.len(), 1)?;
                    e.id = ctx.next_id("E", doc.client_id());
                    ctx.evidence.push(e.clone());
                }
            }
            out.push(as_json(doc, &e));
        }
        Ok(json!({"evidence": out, "passed": chosen.len() - failed, "failed": failed}))
    })
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "design.evidence.add";
    let kinds = [("rendered", EvidenceKind::Rendered), ("player", EvidenceKind::Player), ("human", EvidenceKind::Human)];
    if get(p, "kind").and_then(Value::as_str) == Some("simulated") {
        return Err(bad(cmd, "`kind`: what the simulator says is recorded by running it: design.evidence.simulate"));
    }
    let kind = req_choice(cmd, p, "kind", &kinds)?;
    let claim = req_text(cmd, p, "claim")?;
    let passed = flag(cmd, p, "passed")?.ok_or_else(|| bad(cmd, "`passed` is needed: whether what was claimed held (true or false)"))?;
    let result = text(cmd, p, "result")?.unwrap_or_default();
    let source = text(cmd, p, "source")?.filter(|t| !t.is_empty());
    let me = agent(s).map(str::to_string);
    let who = actor(s);
    if let Some(me) = &me
        && kind != EvidenceKind::Rendered
        && source.as_ref().is_none_or(|t| t == me)
    {
        return Err(bad(
            cmd,
            format!(
                "`source` is needed: {me} is an AI agent and can't have seen `{}` evidence itself. Name the person who did, or don't record it",
                kind.id()
            ),
        ));
    }
    let scenario = match get(p, "scenario") {
        Some(_) => req_entry_id(cmd, p, "scenario")?,
        None => String::new(),
    };
    edit(s, |ctx, doc| {
        let mut nodes = layers(cmd, doc, p, "nodes")?.unwrap_or_default();
        let sc = ctx.scenarios.iter().find(|sc| sc.id == scenario).cloned();
        if !scenario.is_empty() && sc.is_none() {
            return Err(bad(cmd, format!("`scenario`: no scenario {scenario}")));
        }
        if let Some(sc) = &sc {
            nodes.extend(crate::proto_verify::played(doc, sc).shown);
            let mut seen = BTreeSet::new();
            nodes.retain(|n| seen.insert(*n));
        }
        if nodes.is_empty() {
            return Err(bad(cmd, "`nodes` or `scenario` is needed: what was looked at, so that a change to it shows that this no longer holds"));
        }
        room_for(cmd, "pieces of evidence", ctx.evidence.len(), 1)?;
        let source = source.unwrap_or_else(|| who.clone());
        let e = Evidence {
            id: ctx.next_id("E", doc.client_id()),
            kind,
            claim,
            scenario,
            basis: basis(doc, &nodes, sc.as_ref()),
            nodes,
            passed,
            result,
            recorded_by: if source == who { String::new() } else { who.clone() },
            source,
            at: crate::cmd::comment::now_secs(),
        };
        let out = as_json(doc, &e);
        ctx.evidence.push(e);
        Ok(json!({"evidence": out}))
    })
}

/// Every record as listed, with how many there are of each kind.
pub(super) fn all(doc: &Document) -> (Vec<Value>, Value) {
    let list: Vec<Value> = doc.design.evidence.iter().map(|e| as_json(doc, e)).collect();
    let count = |f: &dyn Fn(&Value) -> bool| list.iter().filter(|v| f(v)).count();
    let mut counts = serde_json::Map::new();
    for k in EvidenceKind::ALL {
        counts.insert(k.id().into(), json!(count(&|v| v["kind"] == k.id())));
    }
    counts.insert("stale".into(), json!(count(&|v| v["stale"] == true)));
    counts.insert("failed".into(), json!(count(&|v| v["passed"] == false)));
    (list, Value::Object(counts))
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let only = flag("design.evidence.list", p, "stale")?;
    let (mut list, counts) = all(s.doc()?);
    list.retain(|v| only.is_none_or(|want| v["stale"] == want));
    Ok(json!({"evidence": list, "counts": counts}))
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "design.evidence.remove";
    let id = req_entry_id(cmd, p, "id")?;
    let me = agent(s).map(str::to_string);
    edit(s, |ctx, _| {
        let e = ctx.evidence.iter().find(|e| e.id == id).ok_or_else(|| bad(cmd, format!("`id`: no evidence {id}")))?;
        let by = if e.recorded_by.is_empty() { &e.source } else { &e.recorded_by };
        if let Some(me) = &me
            && by != me
        {
            return Err(bad(cmd, format!("{id} was recorded by {}; an AI agent ({me}) removes only what it recorded", author_name(by))));
        }
        ctx.evidence.retain(|e| e.id != id);
        Ok(json!({"removed": id}))
    })
}
