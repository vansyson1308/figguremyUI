//! `design.handover.*`: the design as somebody who has to build it needs it, put together from
//! what the file says now, with what each statement rests on: a screen, a state, a scenario, a
//! piece of evidence. What stands in for something real in the prototype (a variable set where a
//! person would type, a timer where a server would answer) is said, and evidence that no longer
//! holds is marked. The `.figcraft` file stays the source: this is a reading of it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use figcraft_doc::design::{AssumptionStatus, DecisionStatus, Handover, ScreenMark, Severity, StepAction};
use figcraft_doc::proto::{Action, Trigger, walk};
use figcraft_doc::{Document, Node, NodeId, NodeKind};
use serde_json::{Map, Value, json};

use super::evidence::{self, basis};
use super::input::{actor, author_name, choice, edit, req_text, room_for, texts};
use super::{checks, reuse, waiting};
use crate::check::{Facts, Scope};
use crate::cmd::CommandSpec;
use crate::params::get;
use crate::{Result, Session, bad, spec};

/// The version of what `design.handover.get` answers.
const FORMAT: u32 = 1;
const SECTIONS: [&str; 12] =
    ["task", "entryPoints", "screens", "components", "tokens", "prototypeOnly", "scenarios", "evidence", "checks", "open", "limits", "history"];
const SCREENS: usize = 20;
const MAX_SCREENS: usize = 100;
/// Texts, interactions and parts listed for one screen.
const COPY: usize = 40;
const ACTIONS: usize = 40;
const LISTED: usize = 60;
const TEXT: usize = 200;

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "design.handover.get",
            "Hand-off",
            "{sections?: [task, entryPoints, screens, components, tokens, prototypeOnly, scenarios, evidence, checks, open, limits, history] (default: all), limit? (screens, 1–100, default 20), offset?, format?: json (default) | markdown}  the design as whoever builds it needs it, worked out from the file as it is now → {format, file, latest? (the last version kept), task (the brief, required elements), entryPoints, screens: [{id, name, page, size, reachable, endState, layout, states, components, actions, copy, evidence: [ids], changed? (since the last version)}], nextOffset?, components, tokens, prototypeOnly: [{kind: input|timer|memory|server, says, nodes?, scenarios?}] (what stands in for something real), scenarios (each run now: `simulated`), evidence (with `stale`), checks (what the rules find now, and those that didn't run), open (what waits for a person), limits, history (versions, decisions)}; with markdown {markdown, nextOffset?}. Nothing is changed or stored",
            false,
            get_handover
        ),
        spec!(
            "design.handover.keep",
            "Keep this version",
            "{note (what this version is, or what is new in it)}  record that the design was handed over as it is now, so that the next hand-off says which screens changed since → {version: {id, note, author, at, screens (how many)}, changed: [screens that differ from the version before]}",
            true,
            keep
        ),
    ]
}

/// The screens of the file in page and reading order: top-level frames that aren't components.
fn screens(doc: &Document) -> Vec<NodeId> {
    let part = |id: &NodeId| doc.node(*id).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. }));
    doc.pages.iter().flat_map(|p| doc.top_frames(*p)).filter(|id| !part(id)).collect()
}

fn marks(doc: &Document) -> Vec<ScreenMark> {
    let mark = |id: NodeId| ScreenMark { id, name: doc.node(id).map(|n| n.name.clone()).unwrap_or_default(), basis: basis(doc, &[id], None) };
    screens(doc).into_iter().map(mark).collect()
}

/// What differs from `last`: (screen, `new` | `changed` | `removed`, name).
fn since(last: &Handover, now: &[ScreenMark]) -> Vec<(NodeId, &'static str, String)> {
    let old: BTreeMap<NodeId, &ScreenMark> = last.screens.iter().map(|m| (m.id, m)).collect();
    let mut out: Vec<_> = now
        .iter()
        .filter_map(|m| match old.get(&m.id) {
            None => Some((m.id, "new", m.name.clone())),
            Some(was) if was.basis != m.basis => Some((m.id, "changed", m.name.clone())),
            Some(_) => None,
        })
        .collect();
    let here: BTreeSet<NodeId> = now.iter().map(|m| m.id).collect();
    out.extend(last.screens.iter().filter(|m| !here.contains(&m.id)).map(|m| (m.id, "removed", m.name.clone())));
    out
}

fn since_json(changes: &[(NodeId, &'static str, String)]) -> Vec<Value> {
    changes.iter().map(|(id, change, name)| json!({"id": id, "name": name, "change": change})).collect()
}

fn name_of(doc: &Document, id: NodeId) -> String {
    doc.node(id).map(|n| n.name.clone()).unwrap_or_default()
}

/// How a frame lays out what is in it, in the file's own terms.
fn layout(n: &Node) -> Value {
    let mut o = Map::new();
    if let Some(l) = &n.layout {
        o.insert("auto".into(), json!({"mode": l.mode, "gap": l.gap, "padding": l.padding, "wrap": l.wrap, "align": [l.main_align, l.cross_align]}));
    }
    let c = &n.child_layout;
    o.insert("sizing".into(), json!([c.sizing_h, c.sizing_v]));
    for (key, v) in [("minWidth", c.min_w), ("maxWidth", c.max_w), ("minHeight", c.min_h), ("maxHeight", c.max_h)] {
        if let Some(v) = v {
            o.insert(key.into(), json!(v));
        }
    }
    o.insert("scrolls".into(), json!(n.overflow));
    Value::Object(o)
}

/// One screen; `graph` is what `proto.check` says of it.
fn screen(doc: &Document, id: NodeId, graph: Option<&Value>, states: &[Value]) -> Value {
    let Some(n) = doc.node(id) else { return Value::Null };
    let shown = super::shown_layers(doc, &[id]);
    let inside = |id: NodeId| doc.node(id);
    let (mut copy, mut parts, mut areas) = (Vec::new(), BTreeMap::<NodeId, usize>::new(), Vec::new());
    for n in shown.iter().filter_map(|i| inside(*i)) {
        match &n.kind {
            NodeKind::Text(text) if !text.characters.trim().is_empty() => {
                let mut v = json!({"node": n.id, "text": figcraft_format::clip(&text.characters, TEXT)});
                if let Some(var) = n.bound.get("characters").and_then(|id| doc.variables.get_by_id(id)) {
                    v["variable"] = json!(crate::proto_sim::vars::full_name(doc, var));
                }
                copy.push(v);
            }
            NodeKind::Instance { component, .. } => *parts.entry(*component).or_default() += 1,
            _ if n.parent == Some(id) && n.layout.is_some() && areas.len() < 12 => {
                areas.push(json!({"node": n.id, "name": n.name, "layout": layout(n)}));
            }
            _ => {}
        }
    }
    let texts = copy.len();
    copy.truncate(COPY);
    let actions = graph.and_then(|g| g["out"].as_array()).cloned().unwrap_or_default();
    let mut v = json!({
        "id": id,
        "name": n.name,
        "page": doc.page_of(id).map(|p| name_of(doc, p)),
        "size": [n.width, n.height],
        "layout": layout(n),
        "areas": areas,
        "states": states,
        "components": parts.iter().take(LISTED).map(|(c, k)| json!({"id": c, "name": name_of(doc, *c), "count": k})).collect::<Vec<_>>(),
        "actions": actions.iter().take(ACTIONS).collect::<Vec<_>>(),
        "copy": copy,
    });
    for (key, total, listed) in [("moreCopy", texts, COPY), ("moreActions", actions.len(), ACTIONS)] {
        if total > listed {
            v[key] = json!(total - listed);
        }
    }
    for key in ["reachable", "endState", "deadEnd", "overlay"] {
        if let Some(x) = graph.and_then(|g| g.get(key)) {
            v[key] = x.clone();
        }
    }
    v
}

fn tokens(doc: &Document) -> Value {
    let uses: BTreeMap<String, Value> =
        reuse::variables(doc).into_iter().filter_map(|(_, v)| Some((v["id"].as_str()?.to_string(), v["uses"].clone()))).collect();
    let collections: Vec<Value> = doc
        .variables
        .collections
        .iter()
        .map(|c| {
            let mine: Vec<_> = doc.variables.variables.iter().filter(|v| v.collection == c.id).collect();
            let list: Vec<Value> = mine
                .iter()
                .take(LISTED)
                .map(|v| {
                    let values: Vec<Value> = c.modes.iter().map(|m| json!({"mode": m.name, "value": v.values.get(&m.id)})).collect();
                    json!({"id": v.id, "name": v.name, "type": v.kind, "uses": uses.get(v.id.as_str()), "values": values})
                })
                .collect();
            json!({"id": c.id, "name": c.name, "modes": c.modes.iter().map(|m| &m.name).collect::<Vec<_>>(), "variables": list, "total": mine.len()})
        })
        .collect();
    let styles: Vec<Value> = reuse::styles(doc).into_iter().take(LISTED).map(|(_, v)| v).collect();
    json!({"collections": collections, "styles": styles, "totalStyles": doc.styles.len()})
}

/// What the prototype does in place of something real, found by what it is made of: a step that
/// sets a variable, a timer, a variable an interaction sets or asks.
fn prototype_only(doc: &Document) -> Vec<Value> {
    let mut out = Vec::new();
    let mut typed: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for sc in &doc.design.scenarios {
        for st in &sc.steps {
            if let StepAction::SetVariable { variable, .. } = &st.action {
                let name = doc.variables.find(variable).map(|v| crate::proto_sim::vars::full_name(doc, v)).unwrap_or_else(|_| variable.clone());
                typed.entry(name).or_default().insert(sc.id.clone());
            }
        }
    }
    if !typed.is_empty() {
        let scenarios: BTreeSet<&String> = typed.values().flatten().collect();
        out.push(json!({
            "kind": "input",
            "says": "Typing isn't in the prototype. Its scenarios set these variables where a person would type or choose: the real screen needs the field, its keyboard, its limits and its validation",
            "variables": typed.keys().collect::<Vec<_>>(),
            "scenarios": scenarios,
        }));
    }
    let (mut timers, mut set, mut links) = (Vec::new(), BTreeSet::new(), Vec::new());
    for n in doc.nodes() {
        for i in &n.interactions {
            if let Trigger::AfterDelay { ms } = i.trigger {
                timers.push(json!({"node": n.id, "name": n.name, "ms": ms}));
            }
            for a in walk(&i.actions) {
                match a {
                    Action::SetVariable { variable, .. } => {
                        set.insert(
                            doc.variables.find(variable).map(|v| crate::proto_sim::vars::full_name(doc, v)).unwrap_or_else(|_| variable.clone()),
                        );
                    }
                    Action::OpenUrl { url, .. } => links.push(json!({"node": n.id, "url": figcraft_format::clip(url, TEXT)})),
                    _ => {}
                }
            }
        }
    }
    if !timers.is_empty() {
        let more = timers.len().saturating_sub(LISTED);
        timers.truncate(LISTED);
        out.push(json!({
            "kind": "timer",
            "says": "These go on by themselves after a fixed time. Where one stands for something that takes as long as it takes (loading, a server, a sensor), the real screen waits for that, and needs what shows when it never comes",
            "nodes": timers,
            "more": more,
        }));
    }
    if !set.is_empty() {
        out.push(json!({
            "kind": "memory",
            "says": "What the prototype remembers is in these variables, for one play: nothing is kept when it is closed or started again",
            "variables": set,
        }));
    }
    if !links.is_empty() {
        links.truncate(LISTED);
        out.push(
            json!({"kind": "link", "says": "Links to other addresses: the player opens them, the simulator doesn't follow them", "nodes": links}),
        );
    }
    out.push(json!({
        "kind": "server",
        "says": "Nothing is sent, checked or stored anywhere. Signing in, paying, permissions, answers from a server and from the device are drawn states, not behaviour",
    }));
    out
}

fn task(doc: &Document) -> Value {
    let mut v = json!(doc.design.brief);
    if let Some(o) = v.as_object_mut() {
        o.insert("stage".into(), json!(doc.design.stage));
        if doc.design.brief.is_empty() {
            o.insert("missing".into(), json!("no brief is recorded: who this is for and what they need isn't known from the file"));
        }
    }
    v
}

fn checked(facts: &Facts<'_>, pages: &[NodeId]) -> Value {
    let mut found = Vec::new();
    let mut skipped = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        let r = checks::run(facts, Scope::of_page(*page), None);
        for f in r.found {
            let v =
                json!({"rule": f.rule, "severity": f.severity, "nodes": f.nodes, "subject": f.subject, "message": f.message, "evidence": f.evidence});
            // A rule about the whole file says the same on every page.
            if !found.contains(&v) {
                found.push(v);
            }
        }
        if i == 0 {
            skipped = r.skipped.into_iter().map(|(rule, _)| rule).collect();
        }
    }
    let count = |s: Severity| found.iter().filter(|v| v["severity"] == json!(s)).count();
    let counts =
        json!({"blocker": count(Severity::Blocker), "major": count(Severity::Major), "minor": count(Severity::Minor), "note": count(Severity::Note)});
    let total = found.len();
    found.truncate(LISTED);
    json!({"findings": found, "total": total, "counts": counts, "notRun": skipped})
}

fn history(doc: &Document, changes: &[(NodeId, &'static str, String)]) -> Value {
    let versions: Vec<Value> = doc
        .design
        .handovers
        .iter()
        .rev()
        .take(10)
        .map(|h| json!({"id": h.id, "note": h.note, "author": author_name(&h.author), "at": h.at, "screens": h.screens.len()}))
        .collect();
    let decisions: Vec<Value> = doc
        .design
        .decisions
        .iter()
        .rev()
        .take(LISTED)
        .map(|d| {
            json!({"id": d.id, "title": d.title, "why": figcraft_format::clip(&d.rationale, 400), "rejected": figcraft_format::clip(&d.rejected, 400), "status": d.status, "author": author_name(&d.author), "links": d.links})
        })
        .collect();
    json!({"versions": versions, "changedSince": since_json(changes), "decisions": decisions})
}

fn get_handover(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "design.handover.get";
    let only = texts(cmd, p, "sections")?;
    if let Some(x) = only.iter().flatten().find(|x| !SECTIONS.contains(&x.as_str())) {
        return Err(bad(cmd, format!("`sections`: no section `{}` (have: {})", figcraft_format::clip(x, 40), SECTIONS.join(", "))));
    }
    let markdown = choice(cmd, p, "format", &[("json", false), ("markdown", true)])?.unwrap_or(false);
    let whole = |key: &str, or: usize| match get(p, key) {
        None => Ok(or),
        Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, format!("`{key}` must be a whole number"))),
    };
    let (limit, offset) = (whole("limit", SCREENS)?.clamp(1, MAX_SCREENS), whole("offset", 0)?);
    let wants = |name: &str| only.as_ref().is_none_or(|o| o.iter().any(|x| x == name));
    let file = s.ds()?.doc.name.clone();
    let doc = s.doc()?;
    let facts = Facts::new(doc);
    let now = marks(doc);
    let last = doc.design.handovers.last();
    let changes = last.map(|l| since(l, &now)).unwrap_or_default();
    let mut out = Map::new();
    out.insert("format".into(), json!(FORMAT));
    out.insert("file".into(), json!(file));
    if let Some(l) = last {
        out.insert("latest".into(), json!({"id": l.id, "note": l.note, "at": l.at, "unchanged": changes.is_empty()}));
    }
    let pages: Vec<(NodeId, Value)> = match wants("entryPoints") || wants("screens") {
        true => doc.pages.iter().map(|p| (*p, crate::proto_verify::page_facts(&facts, *p))).collect(),
        false => Vec::new(),
    };
    let (seen, counts) = match wants("evidence") || wants("screens") || wants("scenarios") {
        true => evidence::all(doc),
        false => (Vec::new(), Value::Null),
    };
    let about = |key: &str, id: &Value| -> Vec<Value> {
        let names = |e: &&Value| e[key] == *id || e[key].as_array().is_some_and(|a| a.contains(id));
        seen.iter().filter(names).map(|e| e["id"].clone()).collect()
    };
    if wants("task") {
        out.insert("task".into(), task(doc));
    }
    if wants("entryPoints") {
        let starts = pages.iter().flat_map(|(_, g)| g["starts"].as_array().cloned().unwrap_or_default());
        out.insert("entryPoints".into(), starts.collect());
    }
    if wants("screens") {
        let all = screens(doc);
        let list: Vec<Value> = all
            .iter()
            .skip(offset)
            .take(limit)
            .map(|id| {
                let page = doc.page_of(*id);
                let of = pages.iter().find(|(p, _)| Some(*p) == page).map(|(_, g)| g);
                let me = json!(id);
                let graph = of.and_then(|g| g["screens"].as_array()?.iter().find(|x| x["id"] == me));
                let states: Vec<Value> =
                    of.and_then(|g| g["states"].as_array()).into_iter().flatten().filter(|x| x["frame"] == me).cloned().collect();
                let mut v = screen(doc, *id, graph, &states);
                v["evidence"] = json!(about("nodes", &me));
                if let Some((_, change, _)) = changes.iter().find(|(x, ..)| x == id) {
                    v["changed"] = json!(change);
                }
                v
            })
            .collect();
        let next = offset.saturating_add(list.len());
        if next < all.len() && !list.is_empty() {
            out.insert("nextOffset".into(), json!(next));
        }
        out.insert("screens".into(), json!(list));
        out.insert("totalScreens".into(), json!(all.len()));
    }
    if wants("components") {
        let mut list = reuse::components(doc);
        list.sort_by_key(|x| std::cmp::Reverse(x.0));
        let total = list.len();
        out.insert("components".into(), json!({"items": list.into_iter().take(LISTED).map(|(_, v)| v).collect::<Vec<_>>(), "total": total}));
    }
    if wants("tokens") {
        out.insert("tokens".into(), tokens(doc));
    }
    if wants("prototypeOnly") {
        out.insert("prototypeOnly".into(), json!(prototype_only(doc)));
    }
    if wants("scenarios") {
        let list: Vec<Value> = doc
            .design
            .scenarios
            .iter()
            .map(|sc| {
                let r = crate::proto_verify::played(doc, sc);
                json!({"id": sc.id, "name": sc.name, "purpose": sc.purpose, "simulated": true, "passed": r.passed, "says": r.says, "screens": r.shown, "steps": sc.steps.len(), "evidence": about("scenario", &json!(sc.id))})
            })
            .collect();
        out.insert("scenarios".into(), json!(list));
    }
    if wants("evidence") {
        out.insert("evidence".into(), json!({"items": seen, "counts": counts}));
    }
    if wants("checks") {
        out.insert("checks".into(), checked(&facts, &doc.pages));
    }
    if wants("open") {
        let mut all: Vec<Value> = waiting::all(doc, &doc.design).into_iter().map(|(_, v)| v).collect();
        let total = all.len();
        all.truncate(LISTED);
        out.insert("open".into(), json!({"items": all, "total": total}));
    }
    if wants("limits") {
        let refuted: Vec<&String> = doc.design.assumptions.iter().filter(|a| a.status == AssumptionStatus::Refuted).map(|a| &a.text).collect();
        out.insert(
            "limits".into(),
            json!({
                "notModelled": crate::proto_verify::NOT_MODELLED,
                "knownDifferences": crate::proto_verify::KNOWN_DIFFERENCES.iter().map(|(_, says)| *says).collect::<Vec<_>>(),
                "refutedAssumptions": refuted,
                "source": "The .figcraft file is the source and stays editable. An exported picture, a snippet from the inspector and a working application are other things, each with its own checking.",
            }),
        );
    }
    if wants("history") {
        out.insert("history".into(), history(doc, &changes));
    }
    if !markdown {
        return Ok(Value::Object(out));
    }
    let next = out.get("nextOffset").cloned();
    let mut v = json!({"markdown": as_markdown(&Value::Object(out))});
    if let Some(n) = next {
        v["nextOffset"] = n;
    }
    Ok(v)
}

fn keep(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "design.handover.keep";
    let note = req_text(cmd, p, "note")?;
    let author = actor(s);
    edit(s, |ctx, doc| {
        let screens = marks(doc);
        if screens.is_empty() {
            return Err(bad(cmd, "the file has no screens to hand over"));
        }
        room_for(cmd, "versions", ctx.handovers.len(), 1)?;
        let changed = ctx.handovers.last().map(|l| since_json(&since(l, &screens))).unwrap_or_default();
        let h = Handover { id: ctx.next_id("H", doc.client_id()), note, author, at: crate::cmd::comment::now_secs(), screens };
        let out = json!({"version": {"id": h.id, "note": h.note, "author": h.author, "at": h.at, "screens": h.screens.len()}, "changed": changed});
        ctx.handovers.push(h);
        Ok(out)
    })
}

/// Text on one line of Markdown, with nothing in it read as Markdown (a file's words are content).
fn plain(v: &Value) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    };
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' | '\r' | '\t' => out.push(' '),
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' | '#' | '!' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

fn list_of(v: &Value) -> String {
    v.as_array().into_iter().flatten().map(plain).collect::<Vec<_>>().join(", ")
}

/// Whether a piece of evidence still says something, in a few words.
fn standing(e: &Value) -> &'static str {
    match (e["stale"] == true, e["passed"] == true) {
        (true, _) => "out of date: what it is about has changed since",
        (false, true) => "held",
        (false, false) => "did not hold",
    }
}

fn kind_words(kind: &Value) -> &'static str {
    match kind.as_str() {
        Some("simulated") => "simulated (state rules, nobody looked)",
        Some("rendered") => "seen in a picture",
        Some("player") => "played in the app",
        Some("human") => "a person was watched using it",
        _ => "unknown",
    }
}

/// One line of the document. Writing to a String doesn't fail.
macro_rules! line {
    ($o:expr, $($t:tt)*) => {{
        let _ = writeln!($o, $($t)*);
    }};
}

fn each(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

/// The hand-off as a document to read. Everything in it is in the JSON; ids are in brackets.
fn as_markdown(v: &Value) -> String {
    type Section = fn(&mut String, &Value);
    let mut o = String::new();
    line!(o, "# {}", plain(&v["file"]));
    for (key, write) in [("latest", latest_md as Section), ("task", task_md as Section), ("entryPoints", entry_md as Section)] {
        if let Some(x) = v.get(key) {
            write(&mut o, x);
        }
    }
    if let Some(all) = v.get("screens") {
        screens_md(&mut o, all, v.get("nextOffset"));
    }
    for (key, write) in [
        ("components", components_md as Section),
        ("tokens", tokens_md as Section),
        ("prototypeOnly", only_md as Section),
        ("scenarios", scenarios_md as Section),
        ("evidence", evidence_md as Section),
        ("checks", checks_md as Section),
        ("open", open_md as Section),
        ("limits", limits_md as Section),
        ("history", history_md as Section),
    ] {
        if let Some(x) = v.get(key) {
            write(&mut o, x);
        }
    }
    o
}

fn latest_md(o: &mut String, l: &Value) {
    let same = if l["unchanged"] == true { "the screens are as in that version" } else { "screens have changed since: see History" };
    line!(o, "\nLast version kept: {} ({}), {same}.", plain(&l["id"]), plain(&l["note"]));
}

fn task_md(o: &mut String, t: &Value) {
    line!(o, "\n## Task\n");
    if let Some(m) = t.get("missing") {
        line!(o, "- {}", plain(m));
    }
    for (key, says) in [
        ("audience", "For"),
        ("job", "They need to"),
        ("context", "Where and when"),
        ("sponsor", "Asked for by"),
        ("content", "Must say"),
        ("tone", "Voice"),
    ] {
        if let Some(x) = t.get(key) {
            line!(o, "- {says}: {}", plain(x));
        }
    }
    for (key, says) in [("constraints", "Limits"), ("success", "Success looks like")] {
        for x in each(&t[key]) {
            line!(o, "- {says}: {}", plain(&x));
        }
    }
    for r in each(&t["required"]) {
        let status = if r["status"] == "proposed" { " (proposed, not accepted)" } else { "" };
        line!(o, "- Must show {}: {}{status} [layers {}]", plain(&r["id"]), plain(&r["text"]), list_of(&r["nodes"]));
    }
}

fn entry_md(o: &mut String, e: &Value) {
    line!(o, "\n## Entry points\n");
    for x in each(e) {
        line!(
            o,
            "- {} [{}]{}",
            plain(&x["name"]),
            x["frame"],
            x["flow"].as_str().map(|f| format!(", flow \"{}\"", plain(&json!(f)))).unwrap_or_default()
        );
    }
}

fn screen_md(o: &mut String, s: &Value) {
    let size = |i: usize| s["size"][i].as_f64().unwrap_or(0.0).round();
    line!(o, "### {} [{}]\n", plain(&s["name"]), s["id"]);
    let mut facts = vec![format!("{}×{}", size(0), size(1))];
    for (key, yes, no) in [
        ("reachable", "reached by the flow", "not reached by the flow"),
        ("endState", "the flow may end here", ""),
        ("overlay", "opens over another screen", ""),
    ] {
        match s.get(key).and_then(Value::as_bool) {
            Some(true) => facts.push(yes.into()),
            Some(false) if !no.is_empty() => facts.push(no.into()),
            _ => {}
        }
    }
    if let Some(c) = s.get("changed") {
        facts.push(format!("{} since the last version", plain(c)));
    }
    line!(o, "{}.", facts.join(", "));
    if let Some(a) = s["layout"].get("auto") {
        line!(o, "- Layout: {}, gap {}, padding {}", plain(&a["mode"]), a["gap"], a["padding"]);
    }
    screen_parts_md(o, s);
}

fn screen_parts_md(o: &mut String, s: &Value) {
    for a in each(&s["areas"]) {
        let l = &a["layout"];
        line!(
            o,
            "- Area {} [{}]: {}, gap {}, sizing {}",
            plain(&a["name"]),
            a["node"],
            plain(&l["auto"]["mode"]),
            l["auto"]["gap"],
            list_of(&l["sizing"])
        );
    }
    for st in each(&s["states"]) {
        let how = match (st["designed"] == true, each(&st["coveredBy"]).is_empty()) {
            (false, _) => "not designed yet".to_string(),
            (true, true) => "designed; no scenario shows it".to_string(),
            (true, false) => format!("designed; shown by {}", list_of(&st["coveredBy"])),
        };
        line!(o, "- State {} {}: {how}", plain(&st["kind"]), plain(&st["name"]));
    }
    for a in each(&s["actions"]) {
        let to = a.get("toName").map(|t| format!(" → {} [{}]", plain(t), a["to"]));
        let to = to.or_else(|| a.get("url").map(|u| format!(" → {}", plain(u)))).unwrap_or_default();
        line!(o, "- {} [{}]: {} → {}{to}", plain(&a["fromName"]), a["from"], plain(&a["trigger"]), plain(&a["action"]));
    }
    if !each(&s["components"]).is_empty() {
        let parts: Vec<String> = each(&s["components"]).iter().map(|c| format!("{} [{}] ×{}", plain(&c["name"]), c["id"], c["count"])).collect();
        line!(o, "- Components: {}", parts.join(", "));
    }
    for c in each(&s["copy"]) {
        let from = c.get("variable").map(|x| format!(" (from {})", plain(x))).unwrap_or_default();
        line!(o, "- Text [{}]: \"{}\"{from}", c["node"], plain(&c["text"]));
    }
    match each(&s["evidence"]).is_empty() {
        true => line!(o, "- Evidence: none recorded"),
        false => line!(o, "- Evidence: {}", list_of(&s["evidence"])),
    }
    line!(o, "");
}

fn screens_md(o: &mut String, all: &Value, next: Option<&Value>) {
    line!(o, "\n## Screens\n");
    for s in each(all) {
        screen_md(o, &s);
    }
    if let Some(n) = next {
        line!(o, "More screens follow: ask again with offset {n}.");
    }
}

fn components_md(o: &mut String, c: &Value) {
    line!(o, "\n## Components\n");
    for x in each(&c["items"]) {
        let variants =
            x["variants"].as_object().map(|m| m.iter().map(|(k, v)| format!("{}: {}", plain(&json!(k)), list_of(v))).collect::<Vec<_>>().join("; "));
        line!(o, "- {} [{}], used {} times{}", plain(&x["name"]), x["id"], x["uses"], variants.map(|t| format!(". {t}")).unwrap_or_default());
    }
}

fn tokens_md(o: &mut String, t: &Value) {
    line!(o, "\n## Tokens\n");
    for c in each(&t["collections"]) {
        line!(o, "### {} (modes: {})\n", plain(&c["name"]), list_of(&c["modes"]));
        for x in each(&c["variables"]) {
            let values: Vec<String> = each(&x["values"]).iter().map(|m| format!("{} = {}", plain(&m["mode"]), plain(&m["value"]))).collect();
            line!(o, "- {} ({}), used {} times: {}", plain(&x["name"]), plain(&x["type"]), x["uses"], values.join("; "));
        }
        line!(o, "");
    }
    for x in each(&t["styles"]) {
        line!(o, "- Style {} ({}), used {} times", plain(&x["name"]), plain(&x["type"]), x["uses"]);
    }
}

fn only_md(o: &mut String, all: &Value) {
    line!(o, "\n## Only in the prototype\n");
    for x in each(all) {
        let of = if x.get("variables").is_some() { format!(": {}", list_of(&x["variables"])) } else { String::new() };
        line!(o, "- {}{of}.", plain(&x["says"]));
    }
}

fn scenarios_md(o: &mut String, all: &Value) {
    line!(o, "\n## Scenarios (run by the simulator just now)\n");
    for x in each(all) {
        let says = if x["passed"] == true { "passes".to_string() } else { format!("FAILS: {}", plain(&x["says"])) };
        line!(o, "- {} {}: {says}. {}", plain(&x["id"]), plain(&x["name"]), plain(&x["purpose"]));
    }
    if each(all).is_empty() {
        line!(o, "- None is stored: nothing was run.");
    }
}

fn evidence_md(o: &mut String, e: &Value) {
    line!(o, "\n## Evidence\n");
    for x in each(&e["items"]) {
        line!(
            o,
            "- {} {}, by {}: {}. {}. {}",
            plain(&x["id"]),
            kind_words(&x["kind"]),
            plain(&x["source"]),
            plain(&x["claim"]),
            standing(&x),
            plain(&x["result"])
        );
    }
    for (key, says) in [
        ("rendered", "nobody recorded looking at a picture of it"),
        ("player", "nobody recorded playing it"),
        ("human", "no person was watched using it"),
    ] {
        if e["counts"][key] == json!(0) {
            line!(o, "- Not known: {says}.");
        }
    }
}

fn checks_md(o: &mut String, c: &Value) {
    let n = &c["counts"];
    line!(o, "\n## Checks\n\nBlocker {}, major {}, minor {}, notes {}.\n", n["blocker"], n["major"], n["minor"], n["note"]);
    for f in each(&c["findings"]) {
        line!(o, "- {} ({}) [{}]: {}", plain(&f["rule"]), plain(&f["severity"]), list_of(&f["nodes"]), plain(&f["message"]));
    }
    if !each(&c["notRun"]).is_empty() {
        line!(o, "- Not run at this stage: {}", list_of(&c["notRun"]));
    }
}

fn open_md(o: &mut String, all: &Value) {
    line!(o, "\n## Open: only a person can settle these\n");
    for x in each(&all["items"]) {
        line!(o, "- {} {}: {} (by {})", plain(&x["kind"]), plain(&x["id"]), plain(&x["text"]), plain(&x["by"]));
    }
    if each(&all["items"]).is_empty() {
        line!(o, "- Nothing.");
    }
}

fn limits_md(o: &mut String, l: &Value) {
    line!(o, "\n## Limits\n");
    for x in each(&l["refutedAssumptions"]) {
        line!(o, "- Found not to be true: {}", plain(&x));
    }
    line!(o, "- The simulator leaves out: {}.", list_of(&l["notModelled"]));
    for x in each(&l["knownDifferences"]) {
        line!(o, "- The player differs: {}.", plain(&x));
    }
    line!(o, "- {}", plain(&l["source"]));
}

fn history_md(o: &mut String, h: &Value) {
    line!(o, "\n## History\n");
    for x in each(&h["changedSince"]) {
        line!(o, "- Since the last version, {}: {} [{}]", plain(&x["change"]), plain(&x["name"]), x["id"]);
    }
    for x in each(&h["versions"]) {
        line!(o, "- Version {} by {}: {}", plain(&x["id"]), plain(&x["author"]), plain(&x["note"]));
    }
    for d in each(&h["decisions"]) {
        let status = if d["status"] == json!(DecisionStatus::Accepted) { "accepted" } else { "proposed, not accepted" };
        line!(
            o,
            "- {} ({status}): {}. {}{}",
            plain(&d["id"]),
            plain(&d["title"]),
            plain(&d["why"]),
            if d["rejected"] == "" { String::new() } else { format!(" Instead of: {}", plain(&d["rejected"])) }
        );
    }
}
