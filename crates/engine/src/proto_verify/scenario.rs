//! Stored scenarios (`proto.scenario.*`): walks through the prototype kept in the file with what
//! should be true along the way, run headless on the simulator; and the rules that report on
//! them (`scenario.*`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use figcraft_doc::design::{MAX_ENTRIES, Scenario, Severity, StepAction};
use figcraft_doc::{Document, NodeId};
use serde_json::{Value, json};

use super::flow::{Graph, page_subject};
use super::parse;
use super::run::{Play, Run, run, run_watched, steps_json};
use crate::check::Found;
use crate::design::{actor, agent, author_name};
use crate::params::{get, req_id, req_string};
use crate::proto_hit::{Detail, Look, Reason, Verdict};
use crate::proto_sim::label;
use crate::{Result, Session, bad};

pub(super) const FAILS: &str = "scenario.fails";
pub(super) const NONE: &str = "scenario.none";
pub(super) const UNVISITED: &str = "scenario.unvisited";
pub(super) const BLOCKED: &str = "scenario.blocked";

/// The longest evidence one failing scenario gives (characters).
const MAX_EVIDENCE: usize = 600;

/// `key` as trimmed text, when given.
fn text(cmd: &str, p: &Value, key: &str) -> Result<Option<String>> {
    get(p, key).map(|v| parse::text(cmd, v, key).map(|s| s.trim().to_string())).transpose()
}

fn name(cmd: &str, p: &Value) -> Result<Option<String>> {
    match text(cmd, p, "name")? {
        Some(n) if n.is_empty() => Err(bad(cmd, "`name` can't be empty")),
        n => Ok(n),
    }
}

pub(super) fn find<'a>(cmd: &str, doc: &'a Document, id: &str) -> Result<&'a Scenario> {
    let known = || doc.design.scenarios.iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join(", ");
    doc.design.scenarios.iter().find(|s| s.id == id).ok_or_else(|| {
        let id = figcraft_format::clip(id, 40);
        bad(
            cmd,
            if doc.design.scenarios.is_empty() {
                format!("`id`: no scenario `{id}` (none are stored)")
            } else {
                format!("`id`: no scenario `{id}` (stored: {})", known())
            },
        )
    })
}

/// Refuse an AI agent a change to a scenario somebody else wrote: a scenario is what its author
/// says the prototype must do, and editing or removing it would make its failure go away.
pub(super) fn own(cmd: &str, me: Option<&str>, sc: &Scenario, doing: &str) -> Result<()> {
    match me {
        Some(me) if sc.author != me => Err(bad(
            cmd,
            format!(
                "`id`: {} was written by {}; an AI agent ({me}) {doing} only its own scenarios. Add your own scenario (proto.scenario.add) or ask them to change it",
                sc.id,
                author_name(&sc.author)
            ),
        )),
        _ => Ok(()),
    }
}

pub(super) fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.scenario.add";
    let mut scenario = Scenario {
        id: String::new(),
        name: name(cmd, p)?.ok_or_else(|| bad(cmd, "`name` is required"))?,
        purpose: text(cmd, p, "purpose")?.unwrap_or_default(),
        author: actor(s),
        start: req_id(cmd, p, "start")?,
        steps: parse::steps(cmd, get(p, "steps").ok_or_else(|| bad(cmd, "`steps` is required (a list, which may be empty)"))?, "steps")?,
        expect: get(p, "expect").map(|v| parse::expect(cmd, v, "expect")).transpose()?.unwrap_or_default(),
    };
    let doc = s.doc()?;
    parse::validate(cmd, doc, &scenario, None)?;
    if doc.design.scenarios.len() >= MAX_ENTRIES {
        return Err(bad(cmd, format!("the file holds {MAX_ENTRIES} scenarios already, the most it keeps")));
    }
    let peer = s.doc()?.client_id();
    let design = Arc::make_mut(&mut s.doc_mut()?.design);
    scenario.id = design.next_id("S", peer);
    let id = scenario.id.clone();
    design.scenarios.push(scenario);
    Ok(json!({"id": id}))
}

pub(super) fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.scenario.set";
    let id = req_string(cmd, p, "id")?;
    let mut scenario = find(cmd, s.doc()?, &id)?.clone();
    own(cmd, agent(s), &scenario, "changes")?;
    let before = scenario.clone();
    if let Some(n) = name(cmd, p)? {
        scenario.name = n;
    }
    if let Some(purpose) = text(cmd, p, "purpose")? {
        scenario.purpose = purpose;
    }
    if get(p, "start").is_some() {
        scenario.start = req_id(cmd, p, "start")?;
    }
    if let Some(v) = get(p, "steps") {
        scenario.steps = parse::steps(cmd, v, "steps")?;
    }
    if let Some(v) = get(p, "expect") {
        scenario.expect = parse::expect(cmd, v, "expect")?;
    }
    parse::validate(cmd, s.doc()?, &scenario, Some(&before))?;
    // Nothing to change is no edit (and no undo step).
    if scenario != before
        && let Some(slot) = Arc::make_mut(&mut s.doc_mut()?.design).scenarios.iter_mut().find(|x| x.id == id)
    {
        *slot = scenario.clone();
    }
    Ok(json!({"id": id, "scenario": scenario}))
}

pub(super) fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.scenario.remove";
    let id = req_string(cmd, p, "id")?;
    own(cmd, agent(s), find(cmd, s.doc()?, &id)?, "removes")?;
    Arc::make_mut(&mut s.doc_mut()?.design).scenarios.retain(|x| x.id != id);
    Ok(json!({"removed": id}))
}

pub(super) fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let scenarios: Vec<Value> = doc
        .design
        .scenarios
        .iter()
        .map(|sc| {
            let mut v = json!(sc);
            let gone = super::steps::missing_json(doc, sc);
            if let (Some(o), false) = (v.as_object_mut(), gone.is_empty()) {
                o.insert("missing".into(), json!(gone));
            }
            v
        })
        .collect();
    Ok(json!({"scenarios": scenarios}))
}

fn play(doc: &Document, s: &Scenario, how: Play<'_>) -> Run {
    run(doc, s.start, &s.steps, &s.expect, how)
}

/// One stored scenario as it ran: where it went and how far.
pub(crate) struct Walk {
    pub id: String,
    pub name: String,
    pub start: NodeId,
    pub passed: bool,
    pub steps_taken: usize,
    /// The screens it went through, each once, in order (see [`Run::screens`]).
    pub screens: Vec<NodeId>,
}

/// Every stored scenario, run headless as `proto.scenario.run` runs it.
pub(crate) fn walks(doc: &Document) -> Vec<Walk> {
    doc.design
        .scenarios
        .iter()
        .map(|sc| {
            let r = play(doc, sc, Play::PLAIN);
            Walk {
                id: sc.id.clone(),
                name: sc.name.clone(),
                start: sc.start,
                passed: r.passed,
                steps_taken: r.steps.len(),
                screens: r.screens(sc.start),
            }
        })
        .collect()
}

/// What a run of one scenario gave, for a record of it.
pub(crate) struct Played {
    pub passed: bool,
    /// What went wrong, else how far it went and what a pointer reaches on the way.
    pub says: String,
    /// The screens and overlays it showed, each once.
    pub shown: Vec<NodeId>,
}

/// Scenario `sc` run headless as `proto.scenario.run` runs it, each step looked at as a pointer
/// would make it.
pub(crate) fn played(doc: &Document, sc: &Scenario) -> Played {
    let look = Look::default();
    let r = play(doc, sc, Play { look: Some((&look, Detail::Quick)), ..Play::PLAIN });
    let mut shown = Vec::new();
    for id in r.shown(sc.start) {
        if doc.contains(id) && !shown.contains(&id) {
            shown.push(id);
        }
    }
    let blocked = super::hit::totals([&r])["contradicted"].as_u64().unwrap_or(0);
    let mut says = match r.passed {
        true => format!("{} steps, {} screens", r.steps.len(), r.screens(sc.start).len()),
        false => figcraft_format::clip(&r.first_failures().join("; "), 1000),
    };
    if blocked > 0 {
        says.push_str(&format!("; {blocked} of its steps can't be made with a pointer: something is in the way"));
    }
    Played { passed: r.passed, says, shown }
}

pub(super) fn run_stored(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.scenario.run";
    let doc = s.doc()?;
    let chosen: Vec<&Scenario> = match get(p, "id") {
        Some(_) => vec![find(cmd, doc, &req_string(cmd, p, "id")?)?],
        None => doc.design.scenarios.iter().collect(),
    };
    let look = super::hit::option(cmd, p)?;
    let how = Play { stop_on_failure: true, look: look.as_ref().map(|l| (l, Detail::Full)), ..Play::PLAIN };
    let runs: Vec<Run> = chosen.iter().map(|sc| play(doc, sc, how)).collect();
    let mut failed = 0;
    let results: Vec<Value> = chosen
        .iter()
        .zip(&runs)
        .map(|(sc, r)| {
            failed += usize::from(!r.passed);
            let mut v = json!({
                "id": sc.id,
                "name": sc.name,
                "passed": r.passed,
                "failures": r.first_failures(),
                "steps": steps_json(&sc.steps, r),
                "stepsTaken": r.steps.len(),
                "screens": r.screens(sc.start),
                "screenCount": r.screens(sc.start).len(),
            });
            if let (Some(o), Some(i)) = (v.as_object_mut(), r.failed_step) {
                o.insert("failedStep".into(), json!(i));
            }
            if let (Some(o), Some(_)) = (v.as_object_mut(), &look) {
                o.insert("hitTest".into(), super::hit::totals([r]));
            }
            v
        })
        .collect();
    let mut out = json!({
        "passed": failed == 0,
        "simulated": true,
        "notModelled": super::run::NOT_MODELLED,
        "knownDifferences": super::run::known_differences(),
        "total": results.len(),
        "failed": failed,
        "results": results,
    });
    if let (Some(o), Some(_)) = (out.as_object_mut(), &look) {
        o.insert("hitTest".into(), super::hit::totals(&runs));
    }
    Ok(out)
}

/// What a step does, in a few words.
fn describe(doc: &Document, a: &StepAction) -> String {
    match a {
        StepAction::Gesture { node, gesture } => format!("{} on {}", crate::proto_sim::gesture_name(*gesture), label(doc, *node)),
        StepAction::Key { key } => format!("key `{}`", figcraft_format::clip(key, 40)),
        StepAction::Wait => "wait".into(),
        StepAction::ClickOutside => "click outside the overlay".into(),
        StepAction::SetVariable { variable, .. } => format!("set variable `{}`", figcraft_format::clip(variable, 40)),
    }
}

/// Why scenario `sc` doesn't pass, as one finding.
pub(super) fn failure(doc: &Document, sc: &Scenario, r: &Run) -> Found {
    let step = r.failed_step.and_then(|i| Some((i, sc.steps.get(i)?)));
    let (place, layer) = match step {
        Some((i, step)) => (format!("steps[{i}] ({})", describe(doc, &step.action)), step.action.node()),
        None if r.state.is_none() => ("before the first step".to_string(), None),
        None => ("after the last step".to_string(), None),
    };
    // Where to look: the failing step's layer, then the start. The finding is the scenario's
    // whichever step fails; a layer that is gone would put it out of every scope.
    let mut nodes: Vec<NodeId> = layer.into_iter().chain([sc.start]).filter(|n| doc.contains(*n)).collect();
    nodes.dedup();
    Found {
        rule: FAILS,
        severity: Severity::Major,
        nodes,
        subject: format!("scenario:{}", sc.id),
        message: format!("scenario {} \"{}\" doesn't pass", sc.id, figcraft_format::clip(&sc.name, 80)),
        evidence: figcraft_format::clip(&format!("{place}: {}", r.first_failures().join("; ")), MAX_EVIDENCE),
        suggestion: format!(
            "Run proto.scenario.run {{id: \"{}\"}} to see every step; fix the prototype, or the scenario if what it expects has changed on purpose.",
            sc.id
        ),
    }
}

/// The steps of the stored scenarios that pass on their layer while a pointer over it doesn't
/// reach it, gathered by the layer and what is in the way: one covered button is one finding
/// however many scenarios press it.
#[derive(Default)]
struct Blocked(BTreeMap<(NodeId, Option<NodeId>), Vec<BlockedStep>>);

struct BlockedStep {
    scenario: String,
    index: usize,
    why: String,
}

impl Blocked {
    fn add(&mut self, sc: &Scenario, r: &Run) {
        for (i, step) in r.steps.iter().enumerate() {
            // A step that fails is `scenario.fails`' to report; one behind a dialog fails.
            let (Some(hit), true) = (&step.hit, step.outcome.fired) else { continue };
            let Some(target) = hit.target.as_ref().filter(|_| hit.verdict == Verdict::Contradicted && hit.reason != Reason::UnderOverlay) else {
                continue;
            };
            let by = hit.blockers.first().map(|b| b.layer.id);
            self.0.entry((target.id, by)).or_default().push(BlockedStep { scenario: sc.id.clone(), index: i, why: hit.message.clone() });
        }
    }

    fn found(self, doc: &Document) -> Vec<Found> {
        self.0
            .into_iter()
            .filter_map(|((target, by), steps)| {
                let BlockedStep { scenario: first, index: i, why } = steps.first()?;
                let more = if steps.len() > 1 { format!(" ({} scenario steps in all)", steps.len()) } else { String::new() };
                Some(Found {
                    rule: BLOCKED,
                    severity: Severity::Major,
                    nodes: std::iter::once(target).chain(by).collect(),
                    subject: String::new(),
                    message: match by {
                        Some(by) => format!("a pointer over {} doesn't reach it: {} takes the input", label(doc, target), label(doc, by)),
                        None => format!("a pointer can't reach {}: it isn't on the part of the screen that shows", label(doc, target)),
                    },
                    evidence: figcraft_format::clip(&format!("scenario {first} steps[{i}]: {why}{more}"), MAX_EVIDENCE),
                    suggestion: format!(
                        "Move or remove what is in the way, or bring the layer onto the screen; if it is meant to be blocked there, change the scenario. proto.hitTest {{target: {target}}} shows how much of it is reached (with `steps` for the state it is in)."
                    ),
                })
            })
            .collect()
    }
}

/// What running the stored scenarios of one page gave.
pub(crate) struct ScenarioFacts {
    /// What the `scenario.*` rules find.
    pub found: Vec<Found>,
    /// The declared states (by their place in the file's list) the runs showed, with the
    /// scenarios that showed each (see [`super::states`]).
    pub covered: BTreeMap<usize, Vec<String>>,
}

/// What the `scenario.*` rules find for the graph's page, and which declared states the runs
/// show: the stored scenarios starting on it are run (a scenario whose start is gone belongs to
/// every page, so that it is reported somewhere).
pub(super) fn findings(doc: &Document, g: &Graph) -> ScenarioFacts {
    let here: Vec<&Scenario> = doc.design.scenarios.iter().filter(|s| doc.page_of(s.start) == Some(g.page)).collect();
    let orphans = doc.design.scenarios.iter().filter(|s| !doc.contains(s.start));
    let mut out = Vec::new();
    let mut shown = BTreeSet::new();
    let mut covered: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let mut blocked = Blocked::default();
    let look = Look::default();
    let how = Play { look: Some((&look, Detail::Quick)), ..Play::PLAIN };
    for sc in here.iter().copied().chain(orphans) {
        let mut seen = BTreeSet::new();
        let r = run_watched(doc, sc.start, &sc.steps, &sc.expect, how, &mut |sim| super::states::showing(doc, sim, &mut seen));
        for i in seen {
            covered.entry(i).or_default().push(sc.id.clone());
        }
        shown.extend(r.shown(sc.start));
        if !r.passed {
            out.push(failure(doc, sc, &r));
        }
        blocked.add(sc, &r);
    }
    out.extend(blocked.found(doc));
    let out = scenario_found(doc, g, &here, &shown, out);
    ScenarioFacts { found: out, covered }
}

/// The `scenario.none` and `scenario.unvisited` findings of the graph's page, after `out` (the
/// failures): `here` are the scenarios starting on it, `shown` what their runs showed.
fn scenario_found(doc: &Document, g: &Graph, here: &[&Scenario], shown: &BTreeSet<NodeId>, mut out: Vec<Found>) -> Vec<Found> {
    if here.is_empty() {
        if let Some(start) = g.starts.first().filter(|_| g.has_flow) {
            out.push(Found {
                rule: NONE,
                severity: Severity::Note,
                nodes: vec![start.frame],
                subject: page_subject(g.page),
                message: "the page has a flow but no stored scenario, so nothing checks that the flow works".into(),
                evidence: format!("{} flow start(s), the first at {}; 0 scenarios start on this page", g.starts.len(), label(doc, start.frame)),
                suggestion: "Store the walk a viewer is meant to take, with what should be true at the end, with proto.scenario.add.".into(),
            });
        }
        return out;
    }
    let unvisited: Vec<NodeId> = g.screens.iter().filter(|s| s.reachable && !shown.contains(&s.id)).map(|s| s.id).collect();
    if !unvisited.is_empty() {
        let names: Vec<String> = unvisited.iter().map(|id| label(doc, *id)).collect();
        out.push(Found {
            rule: UNVISITED,
            severity: Severity::Note,
            nodes: unvisited.clone(),
            subject: page_subject(g.page),
            message: format!("{} screen(s) the flows reach are never shown by a stored scenario", unvisited.len()),
            evidence: figcraft_format::clip(&names.join(", "), MAX_EVIDENCE),
            suggestion: "Add a scenario that goes there (proto.scenario.add), or check by hand what no scenario covers.".into(),
        });
    }
    out
}
