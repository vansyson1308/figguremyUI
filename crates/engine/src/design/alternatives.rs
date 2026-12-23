//! Alternatives: copies of a screen or component reworked side by side, each under a stated
//! constraint, compared by what can be counted and chosen from by a recorded decision.
//!
//! The source is never changed and nothing is deleted unless asked. A set says what it is
//! trying to find out and the limits every member has to respect, both stated before the
//! members are made; each member says what it was made under and what it gives up.
//!
//! Choosing is a person's: when an AI agent chooses, the set keeps what was chosen before and
//! records the agent's pick as a proposal with a proposed decision; a person makes it the choice
//! by accepting that decision, or chooses themselves.

use std::sync::Arc;

use figcraft_doc::design::{Alternative, AlternativeSet, ChoiceProposal, DecisionStatus, DesignContext, MAX_TEXT};
use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::{Value, json};

use super::compare::{Difference, Facts};
use super::context::new_decision;
use super::input::{agent, edit, flag, req_entry_id, req_layer, req_layer_id, req_text, room_for, text, text_not_empty, texts};
use crate::cmd::CommandSpec;
use crate::params::get;
use crate::{Result, Session, bad, spec};

/// The space left between the source, or the last alternative, and a new one (as Duplicate
/// leaves between top-level frames).
const GAP: f64 = 100.0;

/// Up to this many members are also compared with each other (each is always compared with the
/// source): the pairs grow with the square of the members.
const MAX_PAIRED: usize = 12;

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "design.alternative.create",
            "Create alternative",
            "{source (a top-level frame, or a component that isn't a variant), name, constraint (the limit this one is made under: \"one thumb, no scrolling\"), changes? (the one thing it changes to answer the question: \"one form instead of three steps\"), intent? (who or what situation it serves best), set? (the set to add it to; default: the source's set, made when there is none), question? (what the set is trying to find out; stored when the set is made), constraints?: [text] (limits every member respects; stored when the set is made)}  copies the source next to it (to the right of the source and the alternatives already there, 100 px apart, same parent), names the copy \"<source name> / <name>\" and records it; instances in the copy keep their overrides and interactions inside it point into it; the source isn't changed; a component's copy is a component of its own → {set, node}",
            true,
            create
        ),
        spec!(
            "design.alternative.update",
            "Edit alternative",
            "{set, node, name?, constraint?, changes?, intent?, tradeoffs? (what it gives up)}  only the given fields change; the layer keeps its name → {alternative}",
            true,
            update
        ),
        spec!(
            "design.alternative.question",
            "Edit alternatives' question",
            "{set, question?, constraints?: [text]}  what the set is trying to find out and the limits every member respects → {set, question, constraints}",
            true,
            question
        ),
        spec!(
            "design.alternative.compare",
            "Compare alternatives",
            "{set}  facts only, no ranking → {set, question, constraints, chosen, decision, proposal: {node, decision} | null (an AI agent's pending proposal to choose), members: [{node, name, isSource, constraint, changes, intent, tradeoffs, exists, metrics: {width, height, layers (inside it), depth, textLayers, words, characters, interactive (layers with interactions), instances, components (distinct main components), images, density (area of the layers that hold no others, inside the frame, over the frame's area; 0–1, overlaps count twice)}, readingOrder: [up to 40 texts, top to bottom then left to right, each cut to 80 chars], actions: [names of layers with a click interaction], stepsToGoal: {attributed, why? (when not attributed: only a top-level frame that isn't a component is walked by a scenario), scenarios: [{id, name, via: start|path (it starts on the frame, or shows it as a screen on the way), passed, stepsTaken, screens, screenCount}] (each stored scenario run headless, as proto.scenario.run; its steps and screens are the whole walk's, from its start)}, againstSource? (a member's: {changed: [structure|order|content|actions|size|layout|paint], same: [the others that could be compared], textsKept, textsInOtherStates: [up to 20: held by hidden layers, such as a later step], textsDropped: [up to 20], textsAdded: [up to 20], dropped, added (how many)})}] (the source first; hidden layers aren't counted), differences: [{a, b, structure (kinds, nesting or number of layers), order (the texts in reading order, ignoring case and spacing), content (the set of texts), actions (what reacts and what it does), size, layout (places and sizes of layers) and paint (fills, strokes, effects, fonts): null when the structure differs (layers can't be matched one to one), paintOnly, identical}] (each member with the source; members with each other up to 12 members), warnings: [text] (a member that differs from the source only in paint, or not at all; layers that are gone)}",
            false,
            compare
        ),
        spec!(
            "design.alternative.choose",
            "Choose alternative",
            "{set, node (a member, or the source), rationale}  the user's choice marks it as chosen and records an accepted decision linked to it. An AI agent's records a proposal only: a proposed decision, kept on the set as `proposal`; what is chosen doesn't change until a person accepts that decision (design.decision.accept) or chooses themselves. Nothing is deleted → {decision, status: accepted|proposed, chosen (the set's choice after the call; null: none), proposed? (the layer an agent proposed)}",
            true,
            choose
        ),
        spec!(
            "design.alternative.remove",
            "Remove alternative",
            "{set, node? (the member to forget; without it the whole set), deleteLayer? (also delete the forgotten members' layers; default false; the source is never deleted)} → {removed: [layer ids], deleted: [layer ids]}",
            true,
            remove
        ),
    ]
}

fn set_index(cmd: &str, ctx: &DesignContext, id: &str) -> Result<usize> {
    ctx.alternatives.iter().position(|v| v.id == id).ok_or_else(|| bad(cmd, format!("`set`: no set of alternatives {id}")))
}

fn set_mut<'a>(cmd: &str, ctx: &'a mut DesignContext, id: &str) -> Result<&'a mut AlternativeSet> {
    ctx.alternatives.iter_mut().find(|v| v.id == id).ok_or_else(|| bad(cmd, format!("`set`: no set of alternatives {id}")))
}

/// What alternatives can be made of: a screen (a top-level frame) or a component. A variant only
/// makes sense among the others of its set, so the set is what to copy.
fn check_source(cmd: &str, doc: &Document, id: NodeId) -> Result<()> {
    let n = doc.get(id)?;
    let component = matches!(n.kind, NodeKind::Component { .. });
    if component && crate::components::variant_set(doc, id).is_some() {
        return Err(bad(cmd, format!("`source`: {id} (`{}`) is a variant; make alternatives of its component set", n.name)));
    }
    if component || doc.top_level_frame(id) == Some(id) {
        return Ok(());
    }
    Err(bad(cmd, format!("`source`: {id} (`{}`) isn't a top-level frame or a component", n.name)))
}

/// Copy `source` under its parent, after and to the right of `beside` (the source and the
/// alternatives already made of it), level with the source, at the first place on that row where
/// it covers none of the other layers beside it (the other screens of the page, for a screen),
/// [`GAP`] from the one it would have covered. The copy is a deep copy: unlike Duplicate, a
/// component's is a component of its own, since an instance couldn't be reworked.
fn copy_beside(doc: &mut Document, source: NodeId, beside: &[NodeId]) -> Result<NodeId> {
    let parent = doc.get(source)?.parent.ok_or(crate::EngineError::NoNode(source))?;
    let row: Vec<NodeId> = beside.iter().copied().filter(|i| doc.node(*i).is_some_and(|n| n.parent == Some(parent))).collect();
    let index = row.last().and_then(|last| doc.index_in_parent(*last)).map(|i| i + 1);
    let copy = doc.duplicate_into(source, parent, index)?;
    let right = row.iter().filter_map(|i| doc.world_bounds(*i)).map(|b| b.x1).fold(f64::NEG_INFINITY, f64::max);
    if let (Some(from), Some(level)) = (doc.world_bounds(copy), doc.world_bounds(source))
        && right.is_finite()
    {
        let others: Vec<figcraft_geom::Rect> =
            doc.get(parent)?.children.iter().filter(|i| **i != copy).filter_map(|i| doc.world_bounds(*i)).filter(|b| b.is_finite()).collect();
        let x = free_x(&others, right + GAP, level.y0, from.width(), from.height());
        crate::cmd::arrange::move_world(doc, copy, x - from.x0, level.y0 - from.y0)?;
    }
    crate::library::count_inserted(doc, &[copy]);
    Ok(copy)
}

/// The first x from `x` on where a `w`×`h` box at height `y` overlaps none of `others`: past each
/// one it would cover, [`GAP`] from it. Each layer moves the box at most once to the right of it,
/// so this ends after as many steps as there are layers.
fn free_x(others: &[figcraft_geom::Rect], mut x: f64, y: f64, w: f64, h: f64) -> f64 {
    for _ in 0..=others.len() {
        let at = figcraft_geom::Rect::new(x, y, x + w, y + h);
        // Touching edges don't overlap; a box with no area covers nothing.
        let hit =
            others.iter().filter(|b| b.x0 < at.x1 && at.x0 < b.x1 && b.y0 < at.y1 && at.y0 < b.y1).map(|b| b.x1).fold(f64::NEG_INFINITY, f64::max);
        if !hit.is_finite() {
            return x;
        }
        x = hit + GAP;
    }
    x
}

/// `given` for a set that exists already: it may repeat what the set says, not change it here.
fn same_as_set<T: PartialEq>(cmd: &str, key: &str, given: Option<T>, stored: &T, set: &str) -> Result<()> {
    match given {
        Some(g) if g != *stored => Err(bad(cmd, format!("`{key}`: set {set} exists already; change it with design.alternative.question"))),
        _ => Ok(()),
    }
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "design.alternative.create";
    let name = req_text(cmd, p, "name")?;
    let constraint = req_text(cmd, p, "constraint")?;
    let changes = text(cmd, p, "changes")?.unwrap_or_default();
    let intent = text(cmd, p, "intent")?.unwrap_or_default();
    let question = text(cmd, p, "question")?;
    let constraints = texts(cmd, p, "constraints")?;
    let wanted = get(p, "set").map(|_| req_entry_id(cmd, p, "set")).transpose()?;
    let doc = s.doc()?;
    let source = req_layer(cmd, doc, p, "source")?;
    check_source(cmd, doc, source)?;
    let source_name = doc.get(source)?.name.clone();
    let mut ctx = DesignContext::clone(&doc.design);
    let found = match &wanted {
        Some(id) => Some(set_index(cmd, &ctx, id)?),
        None => ctx.alternatives.iter().position(|v| v.source == source),
    };
    let at = match found {
        Some(at) => {
            let set = ctx.alternatives.get(at).ok_or_else(|| bad(cmd, "`set`: no such set"))?;
            if set.source != source {
                return Err(bad(cmd, format!("`set`: {} holds alternatives of layer {}, not of `source` {source}", set.id, set.source)));
            }
            same_as_set(cmd, "question", question, &set.question, &set.id)?;
            same_as_set(cmd, "constraints", constraints, &set.constraints, &set.id)?;
            at
        }
        None => {
            room_for(cmd, "sets of alternatives", ctx.alternatives.len(), 1)?;
            let id = ctx.next_id("V", doc.client_id());
            ctx.alternatives.push(AlternativeSet {
                id,
                source,
                question: question.unwrap_or_default(),
                constraints: constraints.unwrap_or_default(),
                members: Vec::new(),
                chosen: None,
                decision: String::new(),
                proposal: None,
            });
            ctx.alternatives.len() - 1
        }
    };
    let set = ctx.alternatives.get_mut(at).ok_or_else(|| bad(cmd, "`set`: no such set"))?;
    room_for(cmd, "alternatives in this set", set.members.len(), 1)?;
    let beside: Vec<NodeId> = std::iter::once(source).chain(set.members.iter().map(|m| m.node)).collect();
    let doc = s.doc_mut()?;
    let copy = copy_beside(doc, source, &beside)?;
    doc.get_mut(copy)?.name = format!("{source_name} / {name}");
    set.members.push(Alternative { node: copy, name, constraint, changes, intent, tradeoffs: String::new() });
    let out = json!({"set": set.id, "node": copy});
    doc.design = Arc::new(ctx);
    Ok(out)
}

fn update(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "design.alternative.update";
    let id = req_entry_id(cmd, p, "set")?;
    let node = req_layer_id(cmd, p, "node")?;
    let name = text_not_empty(cmd, p, "name")?;
    let constraint = text_not_empty(cmd, p, "constraint")?;
    let changes = text(cmd, p, "changes")?;
    let intent = text(cmd, p, "intent")?;
    let tradeoffs = text(cmd, p, "tradeoffs")?;
    edit(s, |ctx, _| {
        let set = set_mut(cmd, ctx, &id)?;
        let m = set
            .members
            .iter_mut()
            .find(|m| m.node == node)
            .ok_or_else(|| bad(cmd, format!("`node`: layer {node} isn't an alternative in set {id}")))?;
        if let Some(n) = name {
            m.name = n;
        }
        if let Some(c) = constraint {
            m.constraint = c;
        }
        if let Some(c) = changes {
            m.changes = c;
        }
        if let Some(i) = intent {
            m.intent = i;
        }
        if let Some(t) = tradeoffs {
            m.tradeoffs = t;
        }
        Ok(json!({"alternative": m}))
    })
}

fn question(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "design.alternative.question";
    let id = req_entry_id(cmd, p, "set")?;
    let asked = text(cmd, p, "question")?;
    let constraints = texts(cmd, p, "constraints")?;
    edit(s, |ctx, _| {
        let set = set_mut(cmd, ctx, &id)?;
        if let Some(q) = asked {
            set.question = q;
        }
        if let Some(c) = constraints {
            set.constraints = c;
        }
        Ok(json!({"set": set.id, "question": set.question, "constraints": set.constraints}))
    })
}

/// One frame of a comparison: the source or a member, with its facts when its layer exists.
struct Row<'a> {
    node: NodeId,
    name: String,
    member: Option<&'a Alternative>,
    facts: Option<Facts>,
}

/// The stored scenarios that walk through frame `node` of a comparison, each with its steps and
/// screens as facts: those that start on it (`via: start`) or show it as a screen on the way
/// (`via: path`). Only a top-level frame that isn't a component is a screen a scenario walks; for
/// anything else nothing is attributed, and it says so rather than counting another frame's walk.
fn steps_to_goal(doc: &Document, node: NodeId, walks: &[crate::proto_verify::Walk]) -> Value {
    let screen = doc.top_level_frame(node) == Some(node)
        && !doc.node(node).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. }));
    if !screen {
        let why = if doc.contains(node) {
            "not attributed: it isn't a top-level frame a scenario walks through (a component or a layer inside a screen)"
        } else {
            "not attributed: the layer no longer exists"
        };
        return json!({"attributed": false, "why": why, "scenarios": []});
    }
    let mine: Vec<Value> = walks
        .iter()
        .filter_map(|w| {
            let via = if w.start == node {
                "start"
            } else if w.screens.contains(&node) {
                "path"
            } else {
                return None;
            };
            Some(json!({"id": w.id, "name": w.name, "via": via, "passed": w.passed, "stepsTaken": w.steps_taken, "screens": w.screens, "screenCount": w.screens.len()}))
        })
        .collect();
    json!({"attributed": true, "scenarios": mine})
}

impl Row<'_> {
    fn json(&self) -> Value {
        let said = |pick: fn(&Alternative) -> &String| self.member.map(pick).cloned().unwrap_or_default();
        json!({
            "node": self.node,
            "name": self.name,
            "isSource": self.member.is_none(),
            "constraint": said(|m| &m.constraint),
            "changes": said(|m| &m.changes),
            "intent": said(|m| &m.intent),
            "tradeoffs": said(|m| &m.tradeoffs),
            "exists": self.facts.is_some(),
            "metrics": self.facts.as_ref().map(Facts::metrics),
            "readingOrder": self.facts.as_ref().map(Facts::reading_order).unwrap_or_default(),
            "actions": self.facts.as_ref().map(Facts::actions).unwrap_or_default(),
        })
    }
}

fn compare(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "design.alternative.compare";
    let id = req_entry_id(cmd, p, "set")?;
    let doc = s.doc()?;
    let set = doc.design.alternatives.iter().find(|v| v.id == id).ok_or_else(|| bad(cmd, format!("`set`: no set of alternatives {id}")))?;
    // Instances play their main component's interactions, as the prototype player has them.
    let mut played = doc.clone();
    crate::proto_run::play_interactions(&mut played);
    let source_name = doc.node(set.source).map(|n| n.name.clone()).unwrap_or_default();
    let mut rows = vec![Row { node: set.source, name: source_name, member: None, facts: Facts::of(&played, set.source) }];
    rows.extend(set.members.iter().map(|m| Row { node: m.node, name: m.name.clone(), member: Some(m), facts: Facts::of(&played, m.node) }));

    // Steps-to-goal: the stored scenarios through each frame, run headless once each.
    let walks = if doc.design.scenarios.is_empty() { Vec::new() } else { crate::proto_verify::walks(doc) };
    let mut warnings = Vec::new();
    for r in &rows {
        match (&r.facts, r.member) {
            (None, None) => warnings.push(format!("the source (layer {}) no longer exists: nothing can be compared with it", r.node)),
            (None, Some(_)) => warnings.push(format!("`{}` (layer {}) no longer exists", r.name, r.node)),
            (Some(f), _) if f.cut_short => warnings.push(format!("`{}` holds more layers than are compared: only the first were", r.name)),
            _ => {}
        }
    }
    let mut differences = Vec::new();
    let mut against = std::collections::BTreeMap::new();
    let (source, members) = match rows.split_first() {
        Some((source, members)) => (source, members),
        None => return Err(bad(cmd, "`set`: nothing to compare")),
    };
    for m in members {
        let (Some(a), Some(b)) = (&source.facts, &m.facts) else { continue };
        let d = Difference::between(a, b);
        if d.identical {
            warnings.push(format!("`{}` is identical to the source (same layers, text, layout and paint): nothing was changed yet.", m.name));
        } else if d.paint_only {
            warnings.push(format!(
                "`{}` differs from the source only in paint (fills, strokes, effects, fonts): it is a restyle, not a structural alternative.",
                m.name
            ));
        }
        // A text said otherwise is one gone and one added: only what isn't replaced is left out.
        let dropped = b.missing_from(a).0.len().saturating_sub(b.texts_not_in(a, false).len());
        let of = a.texts();
        if dropped >= 2 && dropped * 4 > of {
            warnings.push(format!(
                "`{}` leaves out {dropped} of the source's {of} texts: say in its tradeoffs that it shows less, or put them back, so the two can be compared on the same task.",
                m.name
            ));
        }
        against.insert(m.node, d.against(a, b));
        differences.push(d.json(source.node, m.node));
    }
    if members.len() > MAX_PAIRED {
        warnings.push(format!("the set has more than {MAX_PAIRED} members: each is compared with the source, not with the others"));
    } else {
        for (i, a) in members.iter().enumerate() {
            for b in members.iter().skip(i + 1) {
                if let (Some(fa), Some(fb)) = (&a.facts, &b.facts) {
                    differences.push(Difference::between(fa, fb).json(a.node, b.node));
                }
            }
        }
    }
    Ok(json!({
        "set": set.id,
        "question": set.question,
        "constraints": set.constraints,
        "chosen": set.chosen,
        "decision": set.decision,
        "proposal": set.proposal,
        "members": rows
            .iter()
            .map(|r| {
                let mut v = r.json();
                if let Some(o) = v.as_object_mut() {
                    o.insert("stepsToGoal".into(), steps_to_goal(doc, r.node, &walks));
                    if let Some(a) = against.remove(&r.node) {
                        o.insert("againstSource".into(), a);
                    }
                }
                v
            })
            .collect::<Vec<_>>(),
        "differences": differences,
        "warnings": warnings,
    }))
}

fn choose(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "design.alternative.choose";
    let id = req_entry_id(cmd, p, "set")?;
    let rationale = req_text(cmd, p, "rationale")?;
    let agent = agent(s).map(str::to_string);
    edit(s, |ctx, doc| {
        let node = req_layer(cmd, doc, p, "node")?;
        let set = set_mut(cmd, ctx, &id)?;
        let name = match set.members.iter().find(|m| m.node == node) {
            Some(m) => m.name.clone(),
            None if node == set.source => doc.get(node)?.name.clone(),
            None => return Err(bad(cmd, format!("`node`: layer {node} is neither the source of set {id} nor one of its alternatives"))),
        };
        let asked = if set.question.is_empty() { String::new() } else { format!(": {}", set.question) };
        let title: String = format!("Chose \"{name}\"{asked}").chars().take(MAX_TEXT).collect();
        room_for(cmd, "decisions", ctx.decisions.len(), 1)?;
        let decision = new_decision(ctx, doc, agent.as_deref(), title, rationale, vec![node]);
        let set = set_mut(cmd, ctx, &id)?;
        let out = match &agent {
            // A person's choice stands, and settles whatever an agent had proposed.
            None => {
                set.chosen = Some(node);
                set.decision = decision.id.clone();
                set.proposal = None;
                json!({"decision": decision.id, "status": decision.status, "chosen": node})
            }
            // An agent proposes: what is chosen stays as a person left it.
            Some(me) => {
                let earlier = set.proposal.replace(ChoiceProposal { node, decision: decision.id.clone() });
                let out = json!({"decision": decision.id, "status": decision.status, "chosen": set.chosen, "proposed": node});
                // Its own earlier proposal for the set, still pending, is replaced by this one.
                if let Some(old) = earlier {
                    ctx.decisions.retain(|d| !(d.id == old.decision && d.status == DecisionStatus::Proposed && d.author == *me));
                }
                out
            }
        };
        ctx.decisions.push(decision);
        Ok(out)
    })
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "design.alternative.remove";
    let id = req_entry_id(cmd, p, "set")?;
    let node = get(p, "node").map(|_| req_layer_id(cmd, p, "node")).transpose()?;
    let delete = flag(cmd, p, "deleteLayer")?.unwrap_or(false);
    let doc = s.doc()?;
    let mut ctx = DesignContext::clone(&doc.design);
    let (source, removed): (NodeId, Vec<NodeId>) = match node {
        Some(n) => {
            let set = set_mut(cmd, &mut ctx, &id)?;
            if n == set.source {
                return Err(bad(
                    cmd,
                    format!("`node`: layer {n} is the source of set {id}, not an alternative (leave `node` out to forget the whole set)"),
                ));
            }
            if !set.members.iter().any(|m| m.node == n) {
                return Err(bad(cmd, format!("`node`: layer {n} isn't an alternative in set {id}")));
            }
            set.members.retain(|m| m.node != n);
            if set.chosen == Some(n) {
                set.chosen = None;
                set.decision.clear();
            }
            // A proposal to choose what is forgotten has nothing left to propose.
            if set.proposal.as_ref().is_some_and(|p| p.node == n) {
                set.proposal = None;
            }
            (set.source, vec![n])
        }
        None => {
            let set = set_mut(cmd, &mut ctx, &id)?;
            let forgotten = (set.source, set.members.iter().map(|m| m.node).collect());
            ctx.alternatives.retain(|v| v.id != id);
            forgotten
        }
    };
    let doc = s.doc_mut()?;
    let mut deleted = Vec::new();
    if delete {
        for layer in removed.iter().copied() {
            // Deleting one member can take another with it (one nested in the other), and a
            // layer that holds the source goes nowhere: the source is never deleted.
            if doc.contains(layer) && !doc.is_ancestor(layer, source) {
                doc.remove(layer)?;
                deleted.push(layer);
            }
        }
    }
    doc.design = Arc::new(ctx);
    Ok(json!({"removed": removed, "deleted": deleted}))
}
