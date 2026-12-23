//! Writing a stored scenario one step at a time, and what happens to one whose layer is deleted.

use figcraft_doc::NodeId;
use figcraft_doc::design::Gesture;
use serde_json::{Value, json};

use super::scenarios::{agent_refused, checkout, place_an_order};
use super::{err, file};
use crate::Session;
use crate::proto_sim::tests::{button, ex, idv, navigate, state_variables};
use crate::proto_verify::{step_target, value_from_text, variable_names};

/// The checkout flow with its scenario stored as S1; the frames and the buttons.
fn stored() -> (Session, [NodeId; 4], [NodeId; 2]) {
    let (mut s, frames, buttons) = checkout();
    ex(&mut s, "proto.scenario.add", place_an_order(frames[0], frames[1], frames[2], buttons[0], buttons[1]));
    (s, frames, buttons)
}

fn scenario(s: &mut Session) -> Value {
    ex(s, "proto.scenario.list", json!({}))["scenarios"][0].clone()
}

/// What each step does, in order: the layer a gesture is on, else its type.
fn walk(s: &mut Session) -> Vec<Value> {
    let steps = scenario(s)["steps"].as_array().unwrap().clone();
    steps.iter().map(|x| x["action"].get("node").unwrap_or(&x["action"]["type"]).clone()).collect()
}

#[test]
fn a_step_is_added_edited_moved_duplicated_and_removed_each_as_one_undo_step() {
    let (mut s, [_, b, done, _], [next, finish]) = stored();
    let depth = s.undo_depth().0;
    let (next, finish) = (json!(next), json!(finish));
    let (wait, outside) = (json!("wait"), json!("clickOutside"));

    let r = ex(&mut s, "proto.scenario.step.add", json!({"id": "S1", "step": {"type": "wait"}}));
    assert_eq!(r, json!({"id": "S1", "index": 2, "steps": 3}), "without an index it goes after the last");
    let r = ex(&mut s, "proto.scenario.step.add", json!({"id": "S1", "index": 1, "step": {"type": "clickOutside", "expect": {"screen": b}}}));
    assert_eq!(r["index"], 1);
    assert_eq!(walk(&mut s), [next.clone(), outside.clone(), finish.clone(), wait.clone()]);
    ex(&mut s, "proto.scenario.step.move", json!({"id": "S1", "index": 1, "to": 3}));
    assert_eq!(walk(&mut s), [next.clone(), finish.clone(), wait.clone(), outside.clone()]);
    ex(&mut s, "proto.scenario.step.move", json!({"id": "S1", "index": 3, "to": 0}));
    assert_eq!(walk(&mut s), [outside.clone(), next.clone(), finish.clone(), wait.clone()]);
    let r = ex(&mut s, "proto.scenario.step.duplicate", json!({"id": "S1", "index": 1}));
    assert_eq!(r, json!({"id": "S1", "index": 2, "steps": 5}));
    assert_eq!(scenario(&mut s)["steps"][1], scenario(&mut s)["steps"][2], "with what it expects");
    ex(&mut s, "proto.scenario.step.remove", json!({"id": "S1", "index": 2}));
    ex(&mut s, "proto.scenario.step.remove", json!({"id": "S1", "index": 0}));
    ex(&mut s, "proto.scenario.step.remove", json!({"id": "S1", "index": 2}));
    assert_eq!(walk(&mut s), [next.clone(), finish.clone()], "as it was written");
    assert_eq!(s.undo_depth().0, depth + 8);
    assert_eq!(ex(&mut s, "proto.scenario.run", json!({}))["passed"], true);

    // Only the keys given change; an empty one clears.
    let r = ex(&mut s, "proto.scenario.step.set", json!({"id": "S1", "index": 1, "expect": {"screen": done}}));
    assert_eq!((&r["step"]["note"], &r["step"]["action"]["node"]), (&json!("the only button"), &finish));
    let r = ex(&mut s, "proto.scenario.step.set", json!({"id": "S1", "index": 1, "action": {"type": "key", "key": "Enter"}, "note": ""}));
    assert_eq!(r["step"], json!({"action": {"type": "key", "key": "Enter"}, "expect": {"screen": done}}));
    // Nothing changed is no undo step.
    let depth = s.undo_depth().0;
    ex(&mut s, "proto.scenario.step.set", json!({"id": "S1", "index": 1, "note": ""}));
    ex(&mut s, "proto.scenario.step.move", json!({"id": "S1", "index": 1, "to": 1}));
    assert_eq!(s.undo_depth().0, depth);
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(walk(&mut s), [next, finish]);
}

#[test]
fn a_step_that_cannot_be_is_refused_and_changes_nothing() {
    let (mut s, _, [next, _]) = stored();
    let before = (file(&s), s.undo_depth().0);
    for (cmd, p, says) in [
        ("proto.scenario.step.add", json!({"id": "S9", "step": {"type": "wait"}}), "no scenario `S9`"),
        ("proto.scenario.step.add", json!({"id": "S1"}), "`step` is required"),
        ("proto.scenario.step.add", json!({"id": "S1", "step": {"click": 9999}}), "`steps[2].node`: no layer 9999"),
        ("proto.scenario.step.add", json!({"id": "S1", "index": 3, "step": {"type": "wait"}}), "no step 3"),
        ("proto.scenario.step.set", json!({"id": "S1", "index": 2, "note": "x"}), "no step 2 (the scenario has 2"),
        ("proto.scenario.step.set", json!({"id": "S1", "index": 0, "action": {"click": next, "note": "x"}}), "only what is done"),
        ("proto.scenario.step.set", json!({"id": "S1", "index": 0, "expect": {"visible": [9999]}}), "`steps[0].expect.visible[0]`: no layer 9999"),
        ("proto.scenario.step.move", json!({"id": "S1", "index": 0, "to": 2}), "`to`: no step 2"),
        ("proto.scenario.step.duplicate", json!({"id": "S1", "index": 1e8}), "no step 100000000"),
        ("proto.scenario.step.remove", json!({"id": "S1", "index": -1}), "out of range"),
        ("proto.scenario.retarget", json!({"from": next, "to": 9999}), "`to`: no layer 9999"),
        ("proto.scenario.retarget", json!({"from": 9999, "to": next}), "no scenario names layer 9999"),
    ] {
        let e = err(&mut s, cmd, p.clone());
        assert!(e.contains(says), "{cmd} {p}: {e}");
    }
    // An AI agent edits only what it wrote itself.
    for (cmd, p) in [
        ("proto.scenario.step.add", json!({"id": "S1", "step": {"type": "wait"}})),
        ("proto.scenario.step.remove", json!({"id": "S1", "index": 0})),
        ("proto.scenario.retarget", json!({"from": next, "to": 2})),
    ] {
        let e = agent_refused(&mut s, cmd, p);
        assert!(e.contains("only its own scenarios"), "{cmd}: {e}");
    }
    assert_eq!((file(&s), s.undo_depth().0), before);
}

/// A deleted button that comes back under the same name is another layer: the scenario goes on
/// naming the one that is gone, says so, and fails, until somebody says which layer it is now.
#[test]
fn a_deleted_layer_is_reported_and_never_replaced_by_its_name() {
    let (mut s, [a, b, _, _], [next, finish]) = stored();
    assert!(scenario(&mut s).get("missing").is_none());
    ex(&mut s, "edit.delete", json!({"ids": [next]}));
    let again = button(&mut s, "Next", a, 20.0, navigate(b));
    assert_ne!(again, next);
    let gone = json!([{"at": "steps[0].node", "id": next}]);
    assert_eq!(scenario(&mut s)["missing"], gone, "the new “Next” isn't taken for the old one");
    assert_eq!(ex(&mut s, "proto.scenario.run", json!({}))["passed"], false);

    // The rest of the scenario can still be edited; what is gone stays where it was named and
    // can't be named anywhere else.
    ex(&mut s, "proto.scenario.step.set", json!({"id": "S1", "index": 1, "note": "still the only one"}));
    ex(&mut s, "proto.scenario.set", json!({"id": "S1", "name": "Order"}));
    assert_eq!(scenario(&mut s)["missing"], gone);
    assert!(err(&mut s, "proto.scenario.step.add", json!({"id": "S1", "step": {"click": 9999}})).contains("no layer 9999"));

    // Another scenario names it too, in what it expects: one choice mends both, in one undo step.
    ex(&mut s, "edit.undo", json!({}));
    ex(&mut s, "proto.scenario.add", json!({"name": "Look", "start": a, "steps": [], "expect": {"visible": [finish, again]}}));
    let depth = s.undo_depth().0;
    let r = ex(&mut s, "proto.scenario.retarget", json!({"from": next, "to": again}));
    assert_eq!(r, json!({"changed": [{"id": "S1", "places": ["steps[0].node"]}]}));
    assert_eq!(s.undo_depth().0, depth + 1);
    assert!(scenario(&mut s).get("missing").is_none());
    assert_eq!(ex(&mut s, "proto.scenario.run", json!({"id": "S1"}))["passed"], true);
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(scenario(&mut s)["missing"], gone);
}

#[test]
fn every_place_that_names_the_layer_follows_or_none_does() {
    let (mut s, [a, b, _, help], [next, _]) = stored();
    let everywhere = json!({"screen": b, "overlays": [b], "visible": [b, a], "hidden": [b], "text": [{"node": b, "equals": "x"}]});
    let steps = json!([{"click": b, "expect": everywhere}, {"type": "wait"}]);
    ex(&mut s, "proto.scenario.set", json!({"id": "S1", "start": b, "steps": steps, "expect": everywhere}));
    ex(&mut s, "edit.delete", json!({"ids": [b]}));
    assert_eq!(scenario(&mut s)["missing"].as_array().unwrap().len(), 12);
    // The start must be a screen: a button isn't, so nothing at all changes.
    let before = file(&s);
    let e = err(&mut s, "proto.scenario.retarget", json!({"from": b, "to": next}));
    assert!(e.contains("isn't a top-level frame"), "{e}");
    assert_eq!(file(&s), before);
    let r = ex(&mut s, "proto.scenario.retarget", json!({"from": b, "to": help, "id": "S1"}));
    assert_eq!(r["changed"][0]["places"].as_array().unwrap().len(), 12, "{r}");
    let now = scenario(&mut s);
    assert_eq!(
        (&now["start"], &now["steps"][0]["expect"]["visible"], &now["expect"]["text"][0]["node"]),
        (&json!(help), &json!([help, a]), &json!(help))
    );
    assert!(now.get("missing").is_none());
}

/// Pointing at a button's label means the button: the layer that reacts, as in the player.
#[test]
fn a_step_is_about_the_layer_that_reacts_where_somebody_points() {
    let (mut s, [a, ..], [next, _]) = stored();
    let card = idv(&ex(&mut s, "frame.create", json!({"parent": a, "x": 20, "y": 600, "width": 100, "height": 40, "name": "Card"})));
    ex(&mut s, "proto.interaction.add", json!({"id": card, "trigger": {"type": "onClick"}, "action": {"type": "back"}}));
    let label = idv(&ex(&mut s, "text.create", json!({"parent": card, "x": 4, "y": 4, "characters": "Back"})));
    let doc = s.doc().unwrap();
    assert_eq!(step_target(doc, label, Gesture::Click), card);
    assert_eq!(step_target(doc, next, Gesture::Click), next);
    assert_eq!(step_target(doc, label, Gesture::Drag), label, "nothing around it answers a drag");
    assert_eq!(step_target(doc, a, Gesture::Click), a);
}

#[test]
fn a_typed_value_is_read_as_its_variable_is() {
    let mut s = Session::new();
    state_variables(&mut s);
    let doc = s.doc().unwrap();
    let names = variable_names(doc);
    assert_eq!(names, ["State/count", "State/open", "State/label"]);
    for (variable, text, value) in [
        ("State/count", " 12 ", json!(12.0)),
        ("State/count", "1,5", json!(1.5)),
        ("State/count", "a lot", json!("a lot")),
        ("State/open", "Yes", json!(true)),
        ("State/open", "không", json!(false)),
        ("State/open", "maybe", json!("maybe")),
        ("State/label", " 12 ", json!(" 12 ")),
        ("nobody", "12", json!("12")),
    ] {
        assert_eq!(value_from_text(doc, variable, text), value, "{variable} {text:?}");
    }
}
