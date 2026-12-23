//! The fewest steps that still show what is wrong with a stored scenario: the steps that have
//! nothing to do with the failure are left out one at a time, for as long as the same thing
//! still fails in the same words.

use figcraft_doc::design::{Expect, Scenario, Step, StepAction};
use figcraft_doc::{Document, NodeId};

use super::run::{self, Play, Run};
use crate::proto_hit::{Detail, Look, Verdict};

/// The most runs one reduction makes.
const MAX_RUNS: usize = 200;

/// A walk that shows the problem.
pub(crate) struct Reduced {
    pub start: NodeId,
    /// The last one is where it goes wrong, unless `expect` is.
    pub steps: Vec<Step>,
    /// What should hold after the steps and doesn't; empty when a step fails.
    pub expect: Expect,
    /// What the simulator says there.
    pub says: Vec<String>,
    /// How many of the scenario's own steps aren't needed for it.
    pub left_out: usize,
}

impl Reduced {
    /// The steps to the state where it goes wrong, before the one that does.
    pub fn before(&self) -> &[Step] {
        match self.steps.split_last() {
            Some((_, before)) if self.expect.is_empty() => before,
            _ => &self.steps,
        }
    }
}

/// `steps` with those left out that `shows` doesn't need, the last one aside when `keep_last`.
fn shorter(steps: &[Step], keep_last: bool, runs: &mut usize, shows: &dyn Fn(&[Step]) -> bool) -> Vec<Step> {
    let mut steps = steps.to_vec();
    let free = |steps: &[Step]| steps.len().saturating_sub(usize::from(keep_last));
    // Long stretches first: what opens something and closes it again goes together or not at all.
    let mut size = free(&steps);
    while size > 0 {
        let mut end = free(&steps);
        while end >= size {
            if *runs >= MAX_RUNS {
                return steps;
            }
            let mut fewer = steps.clone();
            fewer.drain(end - size..end);
            *runs += 1;
            if shows(&fewer) {
                steps = fewer;
                end = end.saturating_sub(size).min(free(&steps));
            } else {
                end -= 1;
            }
        }
        size -= 1;
    }
    steps
}

/// The shortest of the walks from each of `starts` that still `shows` it.
fn shortest(starts: &[NodeId], steps: &[Step], keep_last: bool, shows: &dyn Fn(NodeId, &[Step]) -> bool) -> Option<(NodeId, Vec<Step>)> {
    let mut runs = 0;
    let mut best: Option<(NodeId, Vec<Step>)> = None;
    for start in starts {
        // The shortest end of the walk that shows it from here.
        let from = (0..=steps.len().saturating_sub(usize::from(keep_last))).rev().find(|n| {
            runs += 1;
            runs <= MAX_RUNS && steps.get(*n..).is_some_and(|rest| shows(*start, rest))
        });
        let Some(rest) = from.and_then(|n| steps.get(n..)) else { continue };
        let fewer = shorter(rest, keep_last, &mut runs, &|s| shows(*start, s));
        if best.as_ref().is_none_or(|(_, b)| fewer.len() < b.len()) {
            best = Some((*start, fewer));
        }
    }
    best
}

/// The scenario's own start, and the screen that showed before step `at`.
fn starts(sc: &Scenario, r: &Run, at: usize) -> Vec<NodeId> {
    let mut out = vec![sc.start];
    out.extend(at.checked_sub(1).and_then(|i| r.steps.get(i)).map(|s| s.state.screen).filter(|s| *s != sc.start));
    out
}

/// Why scenario `sc` fails, in the fewest steps; `None` when it passes or can't start.
pub(crate) fn failing(doc: &Document, sc: &Scenario) -> Option<Reduced> {
    let r = run::run(doc, sc.start, &sc.steps, &sc.expect, Play::PLAIN);
    if r.passed || r.state.is_none() {
        return None;
    }
    let says = r.first_failures();
    let plain = Expect::default();
    let Some(at) = r.failed_step else {
        let (start, steps) = shortest(&starts(sc, &r, sc.steps.len()), &sc.steps, false, &|start, steps| {
            let r = run::run(doc, start, steps, &sc.expect, Play::PLAIN);
            r.failed_step.is_none() && r.failures == says
        })?;
        return Some(Reduced { start, left_out: sc.steps.len() - steps.len(), steps, expect: sc.expect.clone(), says });
    };
    let walk = sc.steps.get(..=at)?;
    let (start, steps) = shortest(&starts(sc, &r, at), walk, true, &|start, steps| {
        let r = run::run(doc, start, steps, &plain, Play::PLAIN);
        r.failed_step.is_some_and(|i| i + 1 == steps.len()) && r.first_failures() == says
    })?;
    Some(Reduced { start, left_out: walk.len() - steps.len(), steps, expect: plain, says })
}

/// The first step of a stored scenario on a page of `doc` that works on its layer while a
/// pointer over `target` doesn't reach it, in the fewest steps, with the scenario's id.
pub(crate) fn blocked(doc: &Document, target: NodeId) -> Option<(String, Reduced)> {
    let look = Look::default();
    let how = Play { look: Some((&look, Detail::Quick)), ..Play::PLAIN };
    let plain = Expect::default();
    let blocks = |r: &Run, i: usize| {
        let hit = r.steps.get(i).filter(|s| s.outcome.fired)?.hit.as_ref()?;
        let about = hit.target.as_ref().is_some_and(|t| t.id == target);
        (about && hit.verdict == Verdict::Contradicted).then(|| hit.message.clone())
    };
    doc.design.scenarios.iter().find_map(|sc| {
        let r = run::run(doc, sc.start, &sc.steps, &plain, how);
        let (at, why) = (0..r.steps.len()).find_map(|i| blocks(&r, i).map(|why| (i, why)))?;
        let walk: Vec<Step> = sc.steps.get(..=at)?.iter().map(|s| Step { expect: Expect::default(), ..s.clone() }).collect();
        let (start, steps) = shortest(&starts(sc, &r, at), &walk, true, &|start, steps| {
            let r = run::run(doc, start, steps, &plain, how);
            r.steps.len() == steps.len() && blocks(&r, steps.len().saturating_sub(1)).is_some()
        })?;
        let left_out = walk.len() - steps.len();
        Some((sc.id.clone(), Reduced { start, steps, expect: plain.clone(), says: vec![why], left_out }))
    })
}

/// The layer the last of `steps` is made on.
pub(crate) fn last_layer(steps: &[Step]) -> Option<NodeId> {
    steps.last().and_then(|s| match s.action {
        StepAction::Gesture { node, .. } => Some(node),
        _ => None,
    })
}
