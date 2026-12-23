//! `design.waiting`: what only a person can settle, in one list, with the command that settles
//! each. An agent reads it to know what to ask, and what not to build on as if it were decided.

use figcraft_doc::design::{AssumptionStatus, DecisionStatus, DesignContext, EndStateStatus, FindingKind, FindingStatus};
use figcraft_doc::{Document, NodeId};
use serde_json::{Value, json};

use super::input::{agent, author_name, shown};
use crate::cmd::CommandSpec;
use crate::params::get;
use crate::{Result, Session, bad, spec};

const CMD: &str = "design.waiting";
const LIMIT: usize = 30;
const MAX_LIMIT: usize = 200;
const MAX_TEXT: usize = 160;
const KINDS: [&str; 7] = ["choice", "decision", "required", "state", "endState", "assumption", "review"];

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        CMD,
        "What waits for a person",
        "{kind?: choice|decision|required|state|endState|assumption|review, limit? (1–200, default 30), offset?}  what is proposed or taken for granted and no agent may settle → {waiting: [{kind (choice: an agent's pick among alternatives; decision, required, state, endState: an agent's proposal; assumption: untested; review: an opinion or a person's feedback that is still open), id?, text, by, nodes, settle: {command, params} (what the person runs, or tells an agent to ask them about; `…` marks what they fill in)}], total, nextOffset?, counts: {kind: n}, youMaySettle (false for an AI agent)}. Nothing here is an error: say it in the report, and don't build on it as if it were decided",
        false,
        waiting
    )]
}

fn entry(kind: &'static str, text: &str, by: &str, nodes: Vec<NodeId>, settle: (&str, Value)) -> (&'static str, Value) {
    let nodes: Vec<NodeId> = nodes.into_iter().take(10).collect();
    let v = json!({
        "kind": kind,
        "text": figcraft_format::clip(text, MAX_TEXT),
        "by": author_name(by),
        "nodes": nodes,
        "settle": {"command": settle.0, "params": settle.1},
    });
    (kind, v)
}

pub(super) fn all(doc: &Document, c: &DesignContext) -> Vec<(&'static str, Value)> {
    let name = |id: NodeId| doc.node(id).map(|n| n.name.clone()).unwrap_or_default();
    let mut out = Vec::new();
    let mut add = |id: &str, (kind, mut v): (&'static str, Value)| {
        if !id.is_empty() {
            v["id"] = json!(id);
        }
        out.push((kind, v));
    };
    for set in &c.alternatives {
        let Some(pick) = &set.proposal else { continue };
        let by = c.decisions.iter().find(|d| d.id == pick.decision).map(|d| d.author.as_str()).unwrap_or_default();
        let text = format!("\"{}\": {}", name(pick.node), set.question);
        let settle = ("design.decision.accept", json!({"id": pick.decision}));
        add(&set.id, entry("choice", &text, by, vec![pick.node, set.source], settle));
    }
    let picks: Vec<&str> = c.alternatives.iter().filter_map(|s| s.proposal.as_ref()).map(|p| p.decision.as_str()).collect();
    for d in c.decisions.iter().filter(|d| d.status == DecisionStatus::Proposed && !picks.contains(&d.id.as_str())) {
        add(&d.id, entry("decision", &d.title, &d.author, d.links.clone(), ("design.decision.accept", json!({"id": d.id}))));
    }
    for r in c.brief.required.iter().filter(|r| !r.status.is_accepted()) {
        add(&r.id, entry("required", &r.text, &r.author, r.nodes.clone(), ("design.required.accept", json!({"id": r.id}))));
    }
    for st in c.states.iter().filter(|st| !st.status.is_accepted()) {
        let mut params = json!({"frame": st.frame, "kind": st.kind});
        if !st.name.is_empty() {
            params["name"] = json!(st.name);
        }
        let text = format!("{} of \"{}\"", st.label(), name(st.frame));
        add("", entry("state", &text, &st.author, vec![st.frame], ("proto.state.accept", params)));
    }
    for e in c.end_states.iter().filter(|e| e.status == EndStateStatus::Proposed) {
        let text = format!("the flow ends at \"{}\": {}", name(e.node), e.reason);
        add("", entry("endState", &text, &e.author, vec![e.node], ("proto.endState.accept", json!({"id": e.node}))));
    }
    for a in c.assumptions.iter().filter(|a| a.status == AssumptionStatus::Untested) {
        let settle = ("design.assumption.set", json!({"id": a.id, "status": "supported", "evidence": "…"}));
        add(&a.id, entry("assumption", &a.text, "", a.links.clone(), settle));
    }
    let open = |s: FindingStatus| matches!(s, FindingStatus::Open | FindingStatus::Addressed);
    for f in c.findings.iter().filter(|f| f.kind != FindingKind::Check && open(f.status)) {
        let settle = ("design.finding.verify", json!({"id": f.id, "evidence": "…"}));
        add(&f.id, entry("review", &f.message, &f.source, f.nodes.clone(), settle));
    }
    out
}

fn waiting(s: &mut Session, p: &Value) -> Result<Value> {
    let whole = |key: &str, or: usize| match get(p, key) {
        None => Ok(or),
        Some(v) => {
            v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(CMD, format!("`{key}` must be a whole number (got {})", shown(v))))
        }
    };
    let (limit, offset) = (whole("limit", LIMIT)?.clamp(1, MAX_LIMIT), whole("offset", 0)?);
    let kind = match get(p, "kind") {
        None => None,
        Some(v) => Some(
            v.as_str().filter(|k| KINDS.contains(k)).ok_or_else(|| bad(CMD, format!("`kind` must be {} (got {})", KINDS.join(", "), shown(v))))?,
        ),
    };
    let doc = s.doc()?;
    let all = all(doc, &doc.design);
    let counts: serde_json::Map<String, Value> =
        KINDS.iter().map(|k| (k.to_string(), json!(all.iter().filter(|(kind, _)| kind == k).count()))).collect();
    let picked: Vec<Value> = all.into_iter().filter(|(k, _)| kind.is_none_or(|want| want == *k)).map(|(_, v)| v).collect();
    let total = picked.len();
    let list: Vec<Value> = picked.into_iter().skip(offset).take(limit).collect();
    let next = offset.saturating_add(list.len());
    let more = !list.is_empty() && next < total;
    let mut out = json!({"waiting": list, "total": total, "counts": counts, "youMaySettle": agent(s).is_none()});
    if more {
        out["nextOffset"] = json!(next);
    }
    Ok(out)
}
