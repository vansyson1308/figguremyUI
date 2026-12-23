//! `design.finding.reproduce`: how to see a finding again with as little as it takes. For what a
//! rule measures on layers, the rule on those layers and a picture cut round them; for a
//! scenario that fails, the fewest steps that still fail; for a covered control, the state where
//! it is covered and the pointer test there. The calls it gives are the engine's own commands.

use figcraft_doc::NodeId;
use figcraft_doc::design::{Finding, FindingKind};
use serde_json::{Value, json};

use super::checks::shows;
use super::findings::{Again, again};
use super::input::{req_entry_id, req_text};
use crate::check::Facts;
use crate::cmd::CommandSpec;
use crate::params::{get, id_of};
use crate::proto_verify::reduce::{self, Reduced};
use crate::{Result, Session, bad, spec};

const CMD: &str = "design.finding.reproduce";
/// Layers listed.
const MAX_LAYERS: usize = 10;

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        CMD,
        "Smallest reproduction of a finding",
        "{id? (a stored finding), rule?, nodes?: [layer ids], subject? (instead of `id`: the rule with the layers or the subject, as design.check and proto.check report them)}  the least it takes to see the problem again; nothing is changed or stored → {finding: {id?, rule, subject?, nodes}, stillThere (true | false | null: a judgement, feedback or a rule this version doesn't have), detail (what is measured now), layers: [{id, name, type, screen}] (at most 10), measure? ({command, params}: the rule on nothing but these layers), walk? ({scenario?, start, steps, says, stepsLeftOut}: the fewest steps that still go wrong, the last one where it does), run? ({command, params}: plays the walk, or tests the pointer at its end), picture? ({command, params}: that state, cut round the layer)}. Each {command, params} runs as it is",
        false,
        reproduce
    )]
}

fn call(command: &str, params: Value) -> Value {
    json!({"command": command, "params": params})
}

/// The finding asked about: a stored one, or one as a check reported it.
fn asked(s: &Session, p: &Value) -> Result<Finding> {
    let doc = s.doc()?;
    if get(p, "id").is_some() {
        let id = req_entry_id(CMD, p, "id")?;
        return doc.design.findings.iter().find(|f| f.id == id).cloned().ok_or_else(|| bad(CMD, format!("`id`: no finding {id}")));
    }
    let rule = req_text(CMD, p, "rule")?;
    let nodes: Vec<NodeId> = match get(p, "nodes") {
        None => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| id_of(v).filter(|id| doc.contains(*id)).ok_or_else(|| bad(CMD, "`nodes` must be a list of the ids of layers that exist")))
            .collect::<Result<_>>()?,
        Some(_) => return Err(bad(CMD, "`nodes` must be a list of layer ids")),
    };
    let subject = get(p, "subject").map(|_| req_text(CMD, p, "subject")).transpose()?.unwrap_or_default();
    if nodes.is_empty() && subject.is_empty() {
        return Err(bad(CMD, "give `id`, or `rule` with `nodes` or `subject` as the check reported them"));
    }
    Ok(Finding { rule, nodes, subject, kind: FindingKind::Check, ..Finding::default() })
}

fn walk(r: &Reduced, scenario: &str) -> Value {
    let mut v = json!({"scenario": scenario, "start": r.start, "steps": r.steps, "says": r.says, "stepsLeftOut": r.left_out});
    if !r.expect.is_empty() {
        v["expect"] = json!(r.expect);
    }
    v
}

/// The picture of the state after `steps`, cut round `around`.
fn picture(start: NodeId, steps: &[figcraft_doc::design::Step], around: Option<NodeId>) -> Value {
    let actions: Vec<Value> = steps.iter().map(|s| json!(s.action)).collect();
    let mut params = json!({"start": start, "steps": actions});
    if let Some(id) = around {
        params["around"] = json!(id);
    }
    call("proto.snapshot", params)
}

fn reproduce(s: &mut Session, p: &Value) -> Result<Value> {
    let f = asked(s, p)?;
    let page = s.page()?;
    let doc = s.doc()?;
    let facts = Facts::new(doc);
    let (still, detail) = match f.kind {
        FindingKind::Check => match again(&facts, page, &f) {
            Again::Passed(detail) => (json!(false), detail),
            Again::Failed(detail, _) => (json!(true), detail),
            Again::NoRule => (Value::Null, format!("rule `{}` isn't one this version checks", figcraft_format::clip(&f.rule, 60))),
        },
        _ => (Value::Null, "somebody's words, not a measurement: only a person says whether it is met".to_string()),
    };
    let live: Vec<NodeId> = f.nodes.iter().copied().filter(|n| doc.contains(*n)).collect();
    let mut about = json!({"rule": f.rule, "nodes": f.nodes});
    if !f.id.is_empty() {
        about["id"] = json!(f.id);
    }
    if !f.subject.is_empty() {
        about["subject"] = json!(f.subject);
    }
    let mut out = json!({"finding": about, "stillThere": still, "detail": detail});
    let Some(o) = out.as_object_mut() else { return Ok(out) };
    let layers: Vec<Value> = live
        .iter()
        .take(MAX_LAYERS)
        .filter_map(|id| {
            let n = doc.node(*id)?;
            Some(json!({"id": id, "name": n.name, "type": n.kind.type_name(), "screen": doc.top_level_frame(*id)}))
        })
        .collect();
    o.insert("layers".into(), json!(layers));
    if f.kind == FindingKind::Check && !still.is_null() {
        let mut params = json!({"rules": [f.rule]});
        if !live.is_empty() && f.subject.is_empty() {
            params["scope"] = json!(live);
        }
        o.insert("measure".into(), call("design.check", params));
    }
    let scenario = f.subject.strip_prefix("scenario:").and_then(|id| doc.design.scenarios.iter().find(|sc| sc.id == id));
    if let Some((sc, r)) = scenario.and_then(|sc| reduce::failing(doc, sc).map(|r| (sc, r))) {
        o.insert("walk".into(), walk(&r, &sc.id));
        let mut params = json!({"start": r.start, "steps": r.steps});
        if !r.expect.is_empty() {
            params["expect"] = json!(r.expect);
        }
        o.insert("run".into(), call("proto.simulate", params));
        // Around the layer the step names, when it is in the picture at all.
        let around = if r.expect.is_empty() { reduce::last_layer(&r.steps) } else { None };
        o.insert("picture".into(), picture(r.start, r.before(), around));
        return Ok(out);
    }
    if f.rule == "scenario.blocked"
        && let Some(target) = live.first()
        && let Some((id, r)) = reduce::blocked(doc, *target)
    {
        o.insert("walk".into(), walk(&r, &id));
        o.insert("run".into(), call("proto.hitTest", json!({"start": r.start, "steps": r.before(), "target": target})));
        o.insert("picture".into(), picture(r.start, r.before(), Some(*target)));
        return Ok(out);
    }
    // A layer on its screen as the file has it: enough when it shows there.
    if let Some((id, frame)) = live.first().and_then(|id| Some((*id, doc.top_level_frame(*id)?))).filter(|(id, _)| shows(doc, *id)) {
        o.insert("picture".into(), picture(frame, &[], (id != frame).then_some(id)));
    }
    Ok(out)
}
