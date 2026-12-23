//! `proto.reach`: can a person get to this action, at this size and with these texts? The
//! simulator is walked from the start, breadth first, trying what what shows reacts to, until a
//! pointer reaches the layer asked about. The answer is the shortest walk there, as steps
//! `proto.simulate` and a scenario take, or the closest the walk came and what was in the way.

use std::collections::{HashSet, VecDeque};

use figcraft_doc::design::{Gesture, StepAction};
use figcraft_doc::proto::Trigger;
use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::{Value, json};

use super::hit::viewport;
use super::{parse, run};
use crate::error::bad_param;
use crate::params::{get, opt_id, req_id};
use crate::proto_hit::{self, Detail, LIMITS, Look, Reason, Report, Verdict};
use crate::proto_sim::{Sim, reacting, shows_in, trigger_of};
use crate::{Result, Session, bad};

pub(super) const CMD: &str = "proto.reach";

/// The steps of a walk when the call doesn't say, and at most.
const STEPS: usize = 6;
const MAX_STEPS: usize = 12;
/// The states looked at, and the moves tried between them: a prototype that counts has no end of
/// states.
const MAX_STATES: usize = 200;
const MAX_MOVES: usize = 1_500;

/// Everything a person can do to what shows, in layer order: each gesture and key something
/// reacts to, a click outside a closing overlay, waiting for a delay.
fn moves(sim: &Sim) -> Vec<StepAction> {
    let (doc, root) = (sim.document(), sim.active_root());
    let (mut out, mut waits) = (Vec::new(), false);
    let mut add = |action: StepAction| {
        if !out.contains(&action) {
            out.push(action);
        }
    };
    for id in doc.subtree(root) {
        let Some(n) = doc.node(id).filter(|n| !n.interactions.is_empty()) else { continue };
        let shows = shows_in(doc, root, id).is_ok();
        for it in &n.interactions {
            match &it.trigger {
                Trigger::AfterDelay { .. } => waits = true,
                // Keys are looked up in hidden layers too, as the player does.
                Trigger::KeyPress { key } => add(StepAction::Key { key: key.clone() }),
                t if shows => {
                    let gestures = [
                        Gesture::Click,
                        Gesture::MouseDown,
                        Gesture::MouseUp,
                        Gesture::Drag,
                        Gesture::MouseEnter,
                        Gesture::MouseLeave,
                        Gesture::Hover,
                        Gesture::Press,
                    ];
                    if let Some(gesture) = gestures.into_iter().find(|g| trigger_of(*g) == *t) {
                        add(StepAction::Gesture { node: id, gesture });
                    }
                }
                _ => {}
            }
        }
    }
    if sim.overlays().last().is_some_and(|o| o.close_on_outside) {
        out.push(StepAction::ClickOutside);
    }
    if waits {
        out.push(StepAction::Wait);
    }
    out
}

/// What tells one state from another: what shows, what the prototype changed, where back leads.
fn key(sim: &Sim) -> String {
    let s = sim.state();
    let back = s.history.last().copied();
    format!("{}|{:?}|{:?}|{:?}|{:?}|{:?}|{}", s.screen, back, s.overlays, s.variables, s.modes, s.variants, sim.passing())
}

/// How near an answer that isn't "reached" is: the lower, the nearer.
fn distance(r: &Report) -> u8 {
    match (r.verdict, r.reason) {
        (Verdict::Verified, _) => 0,
        (Verdict::Inconclusive, _) => 1,
        (Verdict::Contradicted, Reason::UnderOverlay) => 3,
        (Verdict::Contradicted, _) => 2,
        (Verdict::Unsupported, Reason::NoReaction) => 4,
        (Verdict::Unsupported, _) => 5,
    }
}

fn whole(p: &Value, key: &str, or: usize, max: usize) -> Result<usize> {
    let Some(v) = get(p, key) else { return Ok(or) };
    v.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n <= max).ok_or_else(|| {
        bad_param(CMD, key, format!("`{key}` must be a whole number from 0 to {max} (got {})", figcraft_format::clip(&v.to_string(), 40)))
    })
}

/// Where a person enters the page `target` is on: its first flow, else its first frame. Never the
/// selection: the answer is the same whoever asks.
fn first_start(doc: &Document, target: NodeId) -> Option<NodeId> {
    let page = doc.page_of(target)?;
    let flows = match doc.node(page).map(|n| &n.kind) {
        Some(NodeKind::Page { flows, .. }) => flows.as_slice(),
        _ => &[],
    };
    flows.iter().find_map(|f| doc.top_level_frame(f.start)).or_else(|| doc.top_frames(page).first().copied())
}

pub(super) fn reach(s: &mut Session, p: &Value) -> Result<Value> {
    let target = req_id(CMD, p, "target")?;
    let gesture = get(p, "gesture").map(|v| parse::gesture(CMD, v, "gesture")).transpose()?.unwrap_or(Gesture::Click);
    let max_steps = whole(p, "maxSteps", STEPS, MAX_STEPS)?;
    let look = Look { viewport: viewport(CMD, p)?, scroll: None };
    let ds = s.ds()?;
    let Some(node) = ds.doc.node(target) else { return Err(bad_param(CMD, "target", format!("`target`: no layer {target}"))) };
    let name = node.name.clone();
    let start = match opt_id(CMD, p, "start")? {
        Some(id) => id,
        None => first_start(&ds.doc, target).ok_or_else(|| bad(CMD, "no frame to start at: the page has no top-level frame"))?,
    };
    let case = super::stress::case(CMD, &ds.doc, p)?;
    let copy = case.as_ref().map(|case| super::stress::copy_as(&ds.doc, start, case));
    let doc = copy.as_ref().unwrap_or(&ds.doc);
    let first = Sim::new(doc, start).map_err(|why| bad_param(CMD, "start", format!("`start`: {why}")))?.dressed(case.and_then(|c| c.dress()));

    let mut seen = HashSet::from([key(&first)]);
    let mut queue = VecDeque::from([(first, Vec::<StepAction>::new())]);
    let (mut looked, mut tried, mut out_of_reach, mut cut) = (0usize, 0usize, 0usize, false);
    // The nearest answer so far, and the first walk to it (the shortest: breadth first).
    let mut best: Option<(Report, Vec<StepAction>, Vec<NodeId>)> = None;
    while let Some((sim, walk)) = queue.pop_front() {
        looked += 1;
        let report = proto_hit::probe(&sim, target, gesture, None, &look, Detail::Full);
        let found = report.verdict == Verdict::Verified;
        if best.as_ref().is_none_or(|(b, ..)| distance(&report) < distance(b)) {
            let doc = sim.document();
            // Whose reaction it is, for a target that only holds the words of a button.
            let on = reacting(doc, sim.active_root(), target, gesture).map(|(id, _)| id);
            best = Some((report, walk.clone(), on.into_iter().collect()));
        }
        if found {
            break;
        }
        if walk.len() >= max_steps {
            cut |= !moves(&sim).is_empty();
            continue;
        }
        for action in moves(&sim) {
            if tried >= MAX_MOVES || seen.len() >= MAX_STATES {
                cut = true;
                break;
            }
            tried += 1;
            // A move nobody can make with a pointer leads nowhere for a person.
            let hit = proto_hit::probe_step(&sim, &action, &look, Detail::Quick);
            if hit.is_some_and(|h| h.verdict == Verdict::Contradicted) {
                out_of_reach += 1;
                continue;
            }
            let mut next = sim.clone();
            let did = next.step(&action);
            if did.problem.is_some() || !did.fired || !seen.insert(key(&next)) {
                continue;
            }
            let mut steps = walk.clone();
            steps.push(action);
            queue.push_back((next, steps));
        }
    }
    let Some((hit, steps, on)) = best else { return Err(bad(CMD, "the start has no size")) };
    let reached = hit.verdict == Verdict::Verified;
    let mut out = json!({
        "reached": reached,
        "target": {"id": target, "name": name},
        "gesture": hit.gesture,
        "start": start,
        "steps": steps,
        "stepsTaken": steps.len(),
        "hit": hit,
        "looked": {"states": looked, "moves": tried, "movesOutOfReach": out_of_reach, "maxSteps": max_steps, "everything": !cut},
        "simulated": true,
        "method": "geometry",
        "limits": LIMITS,
        "notModelled": run::NOT_MODELLED,
    });
    if let Some(o) = out.as_object_mut() {
        if let Some(id) = on.first().filter(|id| **id != target) {
            o.insert("reactsOn".into(), json!(id));
        }
        if !reached {
            let seen = if cut {
                format!(
                    "no walk of up to {max_steps} steps gets a pointer to it in what was looked at; there is more to look at (`maxSteps`, up to {MAX_STEPS})"
                )
            } else {
                "no walk through the prototype's own interactions gets a pointer to it".to_string()
            };
            o.insert("why".into(), json!(format!("{seen}. `steps` leads to the nearest state, and `hit` says what is in the way there. What a person would type isn't tried: a prototype takes typed text only as an interaction or a `setVariable` step.")));
        }
    }
    Ok(out)
}
