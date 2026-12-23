//! Edits made at the same time, as two peers of a live session make them.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::super::{DecisionStatus, DesignContext, FindingStatus};
use super::{Merged, agreed, merge, rename, revert, unrelated};

fn ctx(v: Value) -> DesignContext {
    serde_json::from_value(v).unwrap()
}

/// What two people start from.
fn start() -> DesignContext {
    ctx(json!({
        "brief": {"audience": "Nurses", "constraints": ["Offline"], "required": [
            {"id": "R1", "text": "Consent", "author": "Claude", "status": "proposed"}]},
        "briefRevision": 3,
        "assumptions": [{"id": "A1", "text": "One hand is free"}, {"id": "A2", "text": "Gloves are on"}],
        "decisions": [{"id": "D1", "title": "Bottom actions", "rationale": "Thumb", "author": "Claude"}],
        "findings": [{"id": "F1", "rule": "contrast.text", "message": "Too pale"}],
        "alternatives": [{"id": "V1", "source": 4, "question": "Fewer steps?", "members": [{"node": 5, "name": "One form"}]}],
        "counters": {"A": 2, "D": 1, "F": 1, "V": 1, "R": 1},
    }))
}

/// Both orders of arrival; the merges, first `a` standing and `b` arriving.
fn both(base: &DesignContext, a: &DesignContext, b: &DesignContext) -> [DesignContext; 2] {
    [merge(base, a, b).unwrap().context, merge(base, b, a).unwrap().context]
}

fn edit(f: impl FnOnce(&mut DesignContext)) -> DesignContext {
    let mut c = start();
    f(&mut c);
    c
}

fn entry(kind: Value) -> DesignContext {
    ctx(kind)
}

#[test]
fn edits_of_different_entries_and_fields_are_all_kept_whoever_arrives_first() {
    let a = edit(|c| {
        c.brief.audience = "Night nurses".into();
        c.brief.constraints.push("Dim light".into());
        c.brief_revision = 4;
        c.assumptions[0].text = "One hand is free on rounds".into();
        c.findings[0].suggestion = "Darken it".into();
        c.alternatives[0].members[0].tradeoffs = "Longer".into();
    });
    let b = edit(|c| {
        c.brief.job = "Record a dose".into();
        c.brief.constraints = vec!["No phone calls".into()];
        c.brief_revision = 4;
        c.assumptions[0].evidence = "Seen on the ward".into();
        c.decisions.extend(entry(json!({"decisions": [{"id": "D2", "title": "Large targets", "author": "user"}]})).decisions);
        c.counters.insert("D".into(), 2);
        c.alternatives[0].question = "One screen?".into();
        c.findings[0].status = FindingStatus::Addressed;
        c.findings[0].resolution = "Changed the token".into();
    });
    for m in both(&start(), &a, &b) {
        assert_eq!((m.brief.audience.as_str(), m.brief.job.as_str()), ("Night nurses", "Record a dose"));
        assert!(m.brief.constraints.iter().any(|c| c == "Dim light") && m.brief.constraints.iter().any(|c| c == "No phone calls"));
        assert!(!m.brief.constraints.iter().any(|c| c == "Offline"), "taken out on one side");
        assert_eq!(m.brief_revision, 5, "the brief changed twice");
        assert_eq!((m.assumptions[0].text.as_str(), m.assumptions[0].evidence.as_str()), ("One hand is free on rounds", "Seen on the ward"));
        assert_eq!(m.decisions.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["D1", "D2"]);
        assert_eq!(m.counters["D"], 2);
        assert_eq!((m.findings[0].status, m.findings[0].suggestion.as_str()), (FindingStatus::Addressed, "Darken it"));
        assert_eq!((m.alternatives[0].question.as_str(), m.alternatives[0].members[0].tradeoffs.as_str()), ("One screen?", "Longer"));
    }
}

#[test]
fn of_two_edits_of_one_field_the_one_that_arrives_last_stands() {
    let (a, b) = (edit(|c| c.assumptions[0].text = "A".into()), edit(|c| c.assumptions[0].text = "B".into()));
    let [ab, ba] = both(&start(), &a, &b);
    assert_eq!((ab.assumptions[0].text.as_str(), ba.assumptions[0].text.as_str()), ("B", "A"));
}

#[test]
fn a_removed_entry_goes_unless_somebody_changed_it_meanwhile() {
    let removed = edit(|c| c.assumptions.retain(|a| a.id != "A1"));
    for m in both(&start(), &removed, &edit(|c| c.assumptions[1].text = "Gloves, often".into())) {
        assert_eq!(m.assumptions.iter().map(|a| (a.id.as_str(), a.text.as_str())).collect::<Vec<_>>(), [("A2", "Gloves, often")]);
    }
    for m in both(&start(), &removed, &edit(|c| c.assumptions[0].evidence = "Seen".into())) {
        assert!(m.assumptions.iter().any(|a| a.id == "A1" && a.evidence == "Seen"), "what was just written isn't thrown away");
        assert_eq!(m.assumptions.len(), 2);
    }
}

/// A person accepts a proposal while the agent behind it rewords it: they accepted other words.
#[test]
fn an_acceptance_doesnt_cover_words_changed_at_the_same_time() {
    let accept = edit(|c| {
        c.decisions[0].status = DecisionStatus::Accepted;
        c.decisions[0].accepted_by = "user".into();
    });
    let reword = edit(|c| c.decisions[0].title = "Actions at the top".into());
    for m in both(&start(), &accept, &reword) {
        let d = &m.decisions[0];
        assert_eq!(
            (d.title.as_str(), d.status, d.accepted_by.as_str(), d.author.as_str()),
            ("Actions at the top", DecisionStatus::Proposed, "", "Claude")
        );
    }
    // With nothing else changed about it, it stands.
    for m in both(&start(), &accept, &edit(|c| c.brief.job = "Record".into())) {
        assert_eq!((m.decisions[0].status, m.decisions[0].accepted_by.as_str()), (DecisionStatus::Accepted, "user"));
    }
    // The same for what the brief requires, whose default is accepted.
    let accept = edit(|c| {
        c.brief.required =
            entry(json!({"brief": {"required": [{"id": "R1", "text": "Consent", "author": "Claude", "acceptedBy": "user"}]}})).brief.required
    });
    for m in both(&start(), &accept, &edit(|c| c.brief.required[0].text = "Consent for minors".into())) {
        assert_eq!((m.brief.required[0].status.is_accepted(), m.brief.required[0].text.as_str()), (false, "Consent for minors"));
    }
    // Declared on both sides at once: what a person says stands before a proposal.
    let end = |status: &str| {
        edit(|c| c.end_states = entry(json!({"endStates": [{"node": 9, "reason": "Sent", "author": status, "status": status}]})).end_states)
    };
    for m in both(&start(), &end("accepted"), &end("proposed")) {
        assert_eq!((m.end_states.len(), m.end_states[0].status.is_accepted()), (1, true));
    }
}

/// Two peers that number their entries alike (one from before session ids) each add one: both
/// stay, and what the renumbered side wrote about its own follows.
#[test]
fn two_new_entries_with_one_id_are_two_entries() {
    let a = edit(|c| {
        c.assumptions.extend(entry(json!({"assumptions": [{"id": "A3", "text": "Screens are shared"}]})).assumptions);
        c.counters.insert("A".into(), 3);
    });
    let b = edit(|c| {
        c.assumptions.extend(entry(json!({"assumptions": [{"id": "A3", "text": "Wards are loud"}]})).assumptions);
        c.decisions.extend(entry(json!({"decisions": [{"id": "D2", "title": "No sounds", "assumptions": ["A3", "A1"]}]})).decisions);
        c.counters.insert("A".into(), 3);
    });
    let Merged { context: m, renamed } = merge(&start(), &a, &b).unwrap();
    assert_eq!(renamed, BTreeMap::from([("A3".to_string(), "A4".to_string())]));
    let named: Vec<_> = m.assumptions.iter().map(|a| (a.id.as_str(), a.text.as_str())).collect();
    assert_eq!(named[2..], [("A3", "Screens are shared"), ("A4", "Wards are loud")]);
    assert_eq!(m.decisions[1].assumptions, ["A4", "A1"]);
    assert_eq!(m.counters["A"], 4);
    // An edit the same author sent before hearing of the new id still means their own entry; the
    // one they called A4 meanwhile, which is taken now, gets the next.
    let mut later = b.clone();
    later.assumptions[2].text = "Wards are loud at night".into();
    later.assumptions.extend(entry(json!({"assumptions": [{"id": "A4", "text": "Few chargers"}]})).assumptions);
    later.counters.insert("A".into(), 4);
    let (from, _) = rename(&b, &renamed, &m).unwrap();
    let (to, all) = rename(&later, &renamed, &m).unwrap();
    assert_eq!(all, BTreeMap::from([("A3".to_string(), "A4".to_string()), ("A4".to_string(), "A5".to_string())]));
    let again = merge(&from, &m, &to).unwrap();
    assert!(again.renamed.is_empty());
    let named: Vec<_> = again.context.assumptions.iter().map(|a| (a.id.as_str(), a.text.as_str())).collect();
    assert_eq!(named[2..], [("A3", "Screens are shared"), ("A4", "Wards are loud at night"), ("A5", "Few chargers")]);
}

/// Somebody back after longer than the session remembers: nothing the others added goes.
#[test]
fn an_edit_from_an_unknown_context_removes_nothing() {
    let now = edit(|c| c.assumptions.extend(entry(json!({"assumptions": [{"id": "A3.1", "text": "New here"}]})).assumptions));
    let back = edit(|c| {
        c.assumptions.retain(|a| a.id != "A2");
        c.assumptions[0].text = "Changed while away".into();
        c.assumptions.extend(entry(json!({"assumptions": [{"id": "A3.2", "text": "Mine"}]})).assumptions);
    });
    let m = unrelated(&now, &back).unwrap();
    assert!(m.renamed.is_empty());
    let mut named: Vec<_> = m.context.assumptions.iter().map(|a| (a.id.as_str(), a.text.as_str())).collect();
    named.sort_unstable();
    assert_eq!(named, [("A1", "Changed while away"), ("A2", "Gloves are on"), ("A3.1", "New here"), ("A3.2", "Mine")]);
}

#[test]
fn nothing_changed_on_a_side_gives_the_other_as_it_is() {
    let a = edit(|c| c.brief.job = "Record".into());
    for m in both(&start(), &a, &start()) {
        assert_eq!(m, a);
    }
    assert_eq!(merge(&start(), &a, &a).unwrap().context, a);
    // From nothing: a context one side writes whole, while the other adds one entry.
    let other = entry(json!({"assumptions": [{"id": "A9", "text": "x"}]}));
    for m in both(&DesignContext::default(), &start(), &other) {
        assert_eq!((m.assumptions.len(), m.decisions.len()), (3, 1));
    }
}

#[test]
fn a_merge_that_needs_a_choice_says_so() {
    let a = edit(|c| c.assumptions[0].text = "A".into());
    assert!(agreed(&start(), &a, &edit(|c| c.assumptions[0].text = "B".into())).unwrap().is_none());
    // Entries added on both sides stand in the order they came: no choice.
    let one = |id: &str| edit(|c| c.assumptions.extend(entry(json!({"assumptions": [{"id": id, "text": id}]})).assumptions));
    assert_eq!(agreed(&start(), &one("A3.1"), &one("A3.2")).unwrap().unwrap().assumptions.len(), 4);
    assert!(agreed(&start(), &a, &edit(|c| c.assumptions[1].text = "B".into())).unwrap().is_some());
}

#[test]
fn undo_takes_out_one_change_and_nothing_else() {
    let after = edit(|c| {
        c.assumptions[0].text = "Changed".into();
        c.assumptions.retain(|a| a.id != "A2");
        c.brief.job = "Record".into();
    });
    let mut now = after.clone();
    now.brief.job = "Record a dose".into();
    now.decisions[0].title = "Theirs".into();
    let back = revert(&after, &start(), &now).unwrap();
    let texts: Vec<_> = back.assumptions.iter().map(|a| a.text.as_str()).collect();
    assert_eq!(
        (texts, back.brief.job.as_str(), back.decisions[0].title.as_str()),
        (vec!["One hand is free", "Gloves are on"], "Record a dose", "Theirs")
    );
}
