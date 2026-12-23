//! The design context in a live session. It syncs as one value (`DocProp::Design`): a change by
//! one client reaches the others whole, and the server puts two changes made at the same time
//! together entry by entry ([`crate::design`]). A context a peer sends is held to the limits the
//! commands keep.

use std::sync::Arc;

use figcraft_doc::Document;
use figcraft_doc::design::{Assumption, Decision, DesignContext, MAX_ENTRIES, MAX_TEXT};

use crate::change::{Change, DocProp, Json};
use crate::replica::{Mode, Replica};
use crate::sim::Sim;
use crate::sim_tests::base;
use crate::{Error, Limits, NoRecompute, diff};

/// Client `i`'s document with its design context changed by `f`.
fn edited(sim: &Sim, i: usize, f: impl FnOnce(&mut DesignContext)) -> Document {
    let mut doc = sim.document(i).unwrap().clone();
    f(Arc::make_mut(&mut doc.design));
    doc
}

fn assumption(id: &str, text: &str) -> Assumption {
    Assumption { id: id.into(), text: text.into(), ..Assumption::default() }
}

#[test]
fn a_design_context_change_syncs_to_a_second_client() {
    let mut sim = Sim::new(base(), 2, 7, 3).unwrap();
    let doc = edited(&sim, 0, |ctx| {
        ctx.brief.audience = "Nurses on a night shift".into();
        ctx.assumptions.push(assumption("A1", "One hand is free"));
        ctx.counters.insert("A".into(), 1);
    });
    assert!(sim.edit(0, &doc).unwrap(), "the change goes out");
    sim.settle(&NoRecompute, 1000).unwrap();
    sim.converged().unwrap();
    let other = sim.document(1).unwrap();
    assert_eq!(other.design, doc.design);
    assert_eq!(other.design.brief.audience, "Nurses on a night shift");
    // It travels as one whole value.
    let (before, after) = (Replica::new(base()), Replica::new(doc));
    let d = diff(&before, &after.document().clone()).unwrap();
    assert!(matches!(d.changes.as_slice(), [Change::SetDoc { prop: DocProp::Design, .. }]), "{:?}", d.changes);
}

/// Everyone holds one context; its assumptions as `(id, text)`.
fn agreed(sim: &Sim) -> (DesignContext, Vec<(String, String)>) {
    sim.converged().unwrap();
    let ctx = DesignContext::clone(&sim.document(0).unwrap().design);
    assert_eq!(*sim.document(1).unwrap().design, ctx);
    let said = ctx.assumptions.iter().map(|a| (a.id.clone(), a.text.clone())).collect();
    (ctx, said)
}

fn texts(said: &[(String, String)]) -> Vec<&str> {
    let mut t: Vec<&str> = said.iter().map(|(_, t)| t.as_str()).collect();
    t.sort_unstable();
    t
}

/// Was `of_two_concurrent_design_context_edits_the_last_writer_wins_and_the_other_is_lost`.
#[test]
fn of_two_concurrent_design_context_edits_both_are_kept() {
    for seed in 0..40 {
        let mut sim = Sim::new(base(), 2, seed, 3).unwrap();
        // Both edit before either hears of the other: one adds an assumption, one a decision.
        let first = edited(&sim, 0, |ctx| ctx.assumptions.push(assumption("A1", "One hand is free")));
        let second = edited(&sim, 1, |ctx| {
            ctx.decisions.push(Decision { id: "D1".into(), title: "Bottom actions".into(), rationale: "Thumb".into(), ..Decision::default() })
        });
        sim.edit(0, &first).unwrap();
        sim.edit(1, &second).unwrap();
        sim.settle(&NoRecompute, 1000).unwrap();
        let (ctx, _) = agreed(&sim);
        assert_eq!((ctx.assumptions.len(), ctx.decisions.len()), (1, 1), "seed {seed}");
    }
}

/// Each types on without waiting: every edit rests on the one before it, which the server may
/// have put on top of somebody else's by then. The ids are those a peer from before session ids
/// makes, the same on both sides.
#[test]
fn runs_of_edits_from_both_sides_lose_nothing_and_ids_stay_apart() {
    for seed in 0..60 {
        let mut sim = Sim::new(base(), 2, seed, 5).unwrap();
        let mut typed: Vec<Vec<String>> = vec![Vec::new(), Vec::new()];
        for step in 0..12 {
            let i = sim.rng().below(2);
            let text = format!("{i}-{step}");
            let mine = typed[i].last().cloned().filter(|_| step % 3 == 2);
            let doc = edited(&sim, i, |ctx| match ctx.assumptions.iter_mut().find(|a| Some(&a.text) == mine.as_ref()) {
                Some(a) => a.text = text.clone(),
                None => {
                    let id = ctx.next_id("A", 0);
                    ctx.assumptions.push(assumption(&id, &text));
                }
            });
            if mine.is_some_and(|m| !doc.design.assumptions.iter().any(|a| a.text == m)) {
                typed[i].pop();
            }
            typed[i].push(text);
            sim.edit(i, &doc).unwrap();
            for _ in 0..sim.rng().below(4) {
                sim.step(&NoRecompute).unwrap();
            }
        }
        sim.settle(&NoRecompute, 10_000).unwrap();
        let (_, said) = agreed(&sim);
        let mut want: Vec<&str> = typed.iter().flatten().map(String::as_str).collect();
        want.sort_unstable();
        assert_eq!(texts(&said), want, "seed {seed}");
        let ids: std::collections::BTreeSet<&str> = said.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids.len(), said.len(), "seed {seed}: {said:?}");
    }
}

#[test]
fn undo_takes_out_your_entry_and_leaves_what_the_other_wrote_since() {
    let mut sim = Sim::new(base(), 2, 5, 3).unwrap();
    let mine = edited(&sim, 0, |ctx| {
        ctx.assumptions.push(assumption("A1", "Mine"));
        ctx.brief.audience = "Nurses".into();
    });
    sim.edit(0, &mine).unwrap();
    sim.settle(&NoRecompute, 1000).unwrap();
    let theirs = edited(&sim, 1, |ctx| {
        ctx.assumptions.push(assumption("A2", "Theirs"));
        ctx.brief.audience = "Night nurses".into();
    });
    sim.edit(1, &theirs).unwrap();
    sim.settle(&NoRecompute, 1000).unwrap();
    assert!(sim.undo(0, &NoRecompute).unwrap());
    sim.settle(&NoRecompute, 1000).unwrap();
    let (ctx, said) = agreed(&sim);
    assert_eq!(texts(&said), ["Theirs"]);
    assert_eq!(ctx.brief.audience, "Night nurses", "they changed it since: it stays theirs");
    assert!(sim.redo(0, &NoRecompute).unwrap());
    sim.settle(&NoRecompute, 1000).unwrap();
    let (ctx, said) = agreed(&sim);
    assert_eq!((texts(&said), ctx.brief.audience.as_str()), (vec!["Mine", "Theirs"], "Night nurses"));
}

/// Edits made while away go on top of what happened meanwhile, whether the server still has every
/// batch since or only the state.
#[test]
fn edits_made_offline_are_merged_when_the_connection_comes_back() {
    for keep in [usize::MAX, 1] {
        let limits = Limits { max_log_batches: keep, ..Limits::default() };
        let mut sim = Sim::with_limits(base(), 2, 9, 3, limits).unwrap();
        let start = edited(&sim, 0, |ctx| ctx.assumptions.extend([assumption("A1", "First"), assumption("A2", "Second")]));
        sim.edit(0, &start).unwrap();
        sim.settle(&NoRecompute, 1000).unwrap();
        sim.disconnect(0).unwrap();
        for text in ["Away one", "Away two"] {
            let doc = edited(&sim, 0, |ctx| {
                let id = ctx.next_id("A", 1);
                ctx.assumptions.push(assumption(&id, text));
            });
            sim.edit(0, &doc).unwrap();
        }
        for n in 0..3 {
            let doc = edited(&sim, 1, |ctx| {
                let id = ctx.next_id("A", 2);
                ctx.assumptions.push(assumption(&id, &format!("Here {n}")));
                ctx.assumptions[1].text = format!("Second, {n}");
            });
            sim.edit(1, &doc).unwrap();
        }
        sim.settle(&NoRecompute, 1000).unwrap();
        sim.reconnect(0).unwrap();
        sim.settle(&NoRecompute, 1000).unwrap();
        let (_, said) = agreed(&sim);
        let mut got = texts(&said);
        let second = got.iter().position(|t| t.starts_with("Second")).map(|i| got.remove(i)).unwrap();
        assert_eq!(got, ["Away one", "Away two", "First", "Here 0", "Here 1", "Here 2"], "log of {keep}");
        if keep > 1 {
            assert_eq!(second, "Second, 2");
        }
        // Past the server's memory nobody can say who changed `A2`: the one who comes back wins it.
    }
}

/// The server's saved state and its journal give the merged context, not what somebody sent.
#[test]
fn a_restarted_server_goes_on_from_the_merged_context() {
    let mut sim = Sim::new(base(), 2, 3, 3).unwrap();
    sim.server.journaling(true);
    let saved = sim.server.state().unwrap();
    for i in 0..2 {
        let doc = edited(&sim, i, |ctx| ctx.assumptions.push(assumption("A1", &format!("From {i}"))));
        sim.edit(i, &doc).unwrap();
    }
    sim.settle(&NoRecompute, 1000).unwrap();
    let (ctx, said) = agreed(&sim);
    assert_eq!(texts(&said), ["From 0", "From 1"]);
    let mut again = crate::Server::restore(saved, "secret", Limits::default()).unwrap();
    for j in sim.server.take_journal() {
        again.replay(j).unwrap();
    }
    assert_eq!(*again.document().design, ctx);
    let reopened = crate::Server::restore(sim.server.state().unwrap(), "secret", Limits::default()).unwrap();
    assert_eq!(*reopened.document().design, ctx);
}

#[test]
fn a_peers_design_context_past_the_limits_is_refused() {
    let host = Replica::new(base());
    let apply = |ctx: &DesignContext| {
        let mut r = host.clone();
        let change = Change::SetDoc { prop: DocProp::Design, value: Json::of(ctx).unwrap() };
        r.apply(&[change], Mode::Strict).map(|_| r.document().design.clone())
    };
    // At the limits: taken.
    let ctx = DesignContext {
        assumptions: (0..MAX_ENTRIES).map(|k| assumption(&format!("A{k}"), &"é".repeat(MAX_TEXT))).collect(),
        ..DesignContext::default()
    };
    assert_eq!(apply(&ctx).unwrap().assumptions.len(), MAX_ENTRIES);
    // One entry more, or one character more: refused whole, the document unchanged.
    let mut many = ctx.clone();
    many.assumptions.push(assumption("A-more", "x"));
    let mut long = DesignContext::default();
    long.brief.job = "é".repeat(MAX_TEXT + 1);
    for (over, names) in [(many, "`assumptions` from 501 to 500 entries"), (long, "1 text(s) to 4000 characters")] {
        match apply(&over) {
            Err(Error::Invalid(why)) => assert!(why.starts_with("design: larger than a file may hold") && why.contains(names), "{why}"),
            other => panic!("should be refused as invalid: {other:?}"),
        }
    }
    // A value that isn't a context is invalid too (and never reaches the document).
    let mut r = host.clone();
    let junk = Change::SetDoc { prop: DocProp::Design, value: Json::of(&serde_json::json!({"stage": "shipping"})).unwrap() };
    assert!(matches!(r.apply(&[junk], Mode::Strict), Err(Error::Invalid(_))));
}
