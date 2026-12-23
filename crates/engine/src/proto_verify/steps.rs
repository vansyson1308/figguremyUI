//! Editing a stored scenario one step at a time (`proto.scenario.step.*`), and pointing it at
//! another layer when the one it names was deleted (`proto.scenario.retarget`).
//!
//! A layer that is gone stays where the scenario says it, and is listed as missing: which layer
//! took its place is for a person to say, never worked out from a name. So a step can be edited
//! while another still names a layer that is gone; no edit can add one.

use std::collections::BTreeSet;
use std::sync::Arc;

use figcraft_doc::design::{Gesture, MAX_ENTRIES, Scenario, Step};
use figcraft_doc::{Document, NodeId, VariableType};
use serde_json::{Value, json};

use super::parse;
use super::scenario::{find, own};
use crate::design::agent;
use crate::params::{get, req_id, req_index, req_string};
use crate::{Result, Session, bad};

/// The layers scenario `sc` names that aren't in the file, each with where it says so.
pub fn missing(doc: &Document, sc: &Scenario) -> Vec<(String, NodeId)> {
    let mut out = Vec::new();
    parse::each_layer(&mut sc.clone(), &mut |at, id| {
        if !doc.contains(*id) {
            out.push((at.to_string(), *id));
        }
    });
    out
}

/// [`missing`] as answers carry it.
pub(super) fn missing_json(doc: &Document, sc: &Scenario) -> Vec<Value> {
    missing(doc, sc).into_iter().map(|(at, id)| json!({"at": at, "id": id})).collect()
}

/// The layer a step made on `layer` is about: the one that reacts to `gesture` there (`layer`
/// itself or the nearest around it: the button, when its label was pointed at), as the player
/// finds it. `layer` when nothing around it reacts.
pub fn step_target(doc: &Document, layer: NodeId, gesture: Gesture) -> NodeId {
    let Some(root) = doc.top_level_frame(layer) else { return layer };
    let mut played = doc.clone();
    crate::proto_run::play_interactions(&mut played);
    crate::proto_sim::reacting(&played, root, layer, gesture).map_or(layer, |(id, _)| id)
}

/// What a person typed for the value of `variable` (its id, `Collection/name` or name), as the
/// JSON a scenario holds: a number or a yes and no when the variable is one, else the text. What
/// doesn't read as the variable's kind stays text, for the engine to refuse in its words.
pub fn value_from_text(doc: &Document, variable: &str, text: &str) -> Value {
    let kind = crate::proto_sim::vars::find_variable(doc, variable).map(|v| v.kind);
    let said = text.trim();
    let as_kind = match kind {
        Ok(VariableType::Number) => said.replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| json!(n)),
        Ok(VariableType::Boolean) => match said.to_lowercase().as_str() {
            "yes" | "true" | "on" | "1" | "có" | "đúng" | "bật" => Some(json!(true)),
            "no" | "false" | "off" | "0" | "không" | "sai" | "tắt" => Some(json!(false)),
            _ => None,
        },
        _ => None,
    };
    as_kind.unwrap_or_else(|| json!(text))
}

/// Every variable of the file as a scenario names it (`Collection/name`), in the file's order.
pub fn variable_names(doc: &Document) -> Vec<String> {
    doc.variables.variables.iter().map(|v| crate::proto_sim::vars::full_name(doc, v)).collect()
}

/// Store scenario `id` as `change` leaves it, checked as `proto.scenario.set` checks one. Nothing
/// changed is no edit (and no undo step).
fn edit(cmd: &str, s: &mut Session, id: &str, change: impl FnOnce(&mut Scenario) -> Result<Value>) -> Result<Value> {
    let before = find(cmd, s.doc()?, id)?.clone();
    own(cmd, agent(s), &before, "changes")?;
    let mut sc = before.clone();
    let out = change(&mut sc)?;
    parse::validate(cmd, s.doc()?, &sc, Some(&before))?;
    if sc != before
        && let Some(slot) = Arc::make_mut(&mut s.doc_mut()?.design).scenarios.iter_mut().find(|x| x.id == id)
    {
        *slot = sc;
    }
    Ok(out)
}

/// `key` as the index of one of `n` steps.
fn index(cmd: &str, p: &Value, key: &str, n: usize) -> Result<usize> {
    match req_index(cmd, p, key)? {
        i if i < n => Ok(i),
        i => Err(bad(cmd, format!("`{key}`: no step {i} (the scenario has {n}, counted from 0)"))),
    }
}

fn room(cmd: &str, sc: &Scenario) -> Result<()> {
    if sc.steps.len() >= MAX_ENTRIES {
        return Err(bad(cmd, format!("the scenario has {MAX_ENTRIES} steps already, the most one keeps")));
    }
    Ok(())
}

pub(super) fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.scenario.step.add";
    let id = req_string(cmd, p, "id")?;
    let step = parse::step(cmd, get(p, "step").ok_or_else(|| bad(cmd, "`step` is required"))?, "step")?;
    edit(cmd, s, &id, |sc| {
        room(cmd, sc)?;
        // One past the last is the end, as when no index is given.
        let at = get(p, "index").map_or(Ok(sc.steps.len()), |_| index(cmd, p, "index", sc.steps.len() + 1))?;
        sc.steps.insert(at, step);
        Ok(json!({"id": id, "index": at, "steps": sc.steps.len()}))
    })
}

pub(super) fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.scenario.step.set";
    let id = req_string(cmd, p, "id")?;
    edit(cmd, s, &id, |sc| {
        let at = index(cmd, p, "index", sc.steps.len())?;
        let Some(step) = sc.steps.get_mut(at) else { return Err(bad(cmd, "`index`: no such step")) };
        if let Some(v) = get(p, "action") {
            let Step { action, expect, note } = parse::step(cmd, v, "action")?;
            if !expect.is_empty() || !note.is_empty() {
                return Err(bad(cmd, "`action` says only what is done: give `expect` and `note` beside it"));
            }
            step.action = action;
        }
        if let Some(v) = get(p, "expect") {
            step.expect = parse::expect(cmd, v, "expect")?;
        }
        if let Some(v) = get(p, "note") {
            step.note = parse::text(cmd, v, "note")?.trim().to_string();
        }
        Ok(json!({"id": id, "index": at, "step": step}))
    })
}

pub(super) fn shift(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.scenario.step.move";
    let id = req_string(cmd, p, "id")?;
    edit(cmd, s, &id, |sc| {
        let (at, to) = (index(cmd, p, "index", sc.steps.len())?, index(cmd, p, "to", sc.steps.len())?);
        let step = sc.steps.remove(at);
        sc.steps.insert(to, step);
        Ok(json!({"id": id, "index": to}))
    })
}

pub(super) fn duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.scenario.step.duplicate";
    let id = req_string(cmd, p, "id")?;
    edit(cmd, s, &id, |sc| {
        room(cmd, sc)?;
        let at = index(cmd, p, "index", sc.steps.len())?;
        let copy = sc.steps.get(at).cloned().into_iter();
        sc.steps.splice(at + 1..at + 1, copy);
        Ok(json!({"id": id, "index": at + 1, "steps": sc.steps.len()}))
    })
}

pub(super) fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.scenario.step.remove";
    let id = req_string(cmd, p, "id")?;
    edit(cmd, s, &id, |sc| {
        let at = index(cmd, p, "index", sc.steps.len())?;
        sc.steps.remove(at);
        Ok(json!({"id": id, "removed": at, "steps": sc.steps.len()}))
    })
}

pub(super) fn retarget(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.scenario.retarget";
    let (from, to) = (req_id(cmd, p, "from")?, req_id(cmd, p, "to")?);
    let doc = s.doc()?;
    if !doc.contains(to) {
        return Err(bad(cmd, format!("`to`: no layer {to}")));
    }
    let chosen: Vec<String> = match get(p, "id") {
        Some(_) => vec![find(cmd, doc, &req_string(cmd, p, "id")?)?.id.clone()],
        None => doc.design.scenarios.iter().map(|sc| sc.id.clone()).collect(),
    };
    // All of them are worked out and checked before any is stored: a refusal changes nothing.
    let (mut changed, mut stored) = (Vec::new(), Vec::new());
    for id in chosen {
        let before = find(cmd, doc, &id)?;
        let mut sc = before.clone();
        let mut places = Vec::new();
        parse::each_layer(&mut sc, &mut |at, layer| {
            if *layer == from {
                *layer = to;
                places.push(at.to_string());
            }
        });
        if places.is_empty() {
            continue;
        }
        own(cmd, agent(s), before, "changes")?;
        parse::validate(cmd, doc, &sc, Some(before))?;
        changed.push(json!({"id": id, "places": places}));
        stored.push(sc);
    }
    if stored.is_empty() {
        return Err(bad(cmd, format!("`from`: no scenario names layer {from}")));
    }
    if from != to {
        let design = Arc::make_mut(&mut s.doc_mut()?.design);
        for sc in stored {
            if let Some(slot) = design.scenarios.iter_mut().find(|x| x.id == sc.id) {
                *slot = sc;
            }
        }
    }
    Ok(json!({"changed": changed}))
}

/// The layers `sc` names, to tell what an edit adds from what was there.
pub(super) fn named(sc: &Scenario) -> BTreeSet<NodeId> {
    let mut out = BTreeSet::new();
    parse::each_layer(&mut sc.clone(), &mut |_, id| {
        out.insert(*id);
    });
    out
}
