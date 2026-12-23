//! Which layer a pointer reaches, on an original control sheet: each button is one situation, and
//! every one of them passes when a scenario presses it by name. The player's side of the same
//! sheet (real pointer events at the same points) is `ui-egui`'s `present/hit_parity_tests.rs`.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use crate::proto_sim::tests::{ex, frame, idv, navigate, on, rect};

/// A rectangle in `parent`.
fn block(s: &mut Session, name: &str, parent: NodeId, [x, y, w, h]: [f64; 4]) -> NodeId {
    idv(&ex(s, "shape.rectangle", json!({"x": x, "y": y, "width": w, "height": h, "parent": parent, "props": {"name": name}})))
}

fn container(s: &mut Session, name: &str, parent: NodeId, [x, y, w, h]: [f64; 4]) -> NodeId {
    idv(&ex(s, "frame.create", json!({"x": x, "y": y, "width": w, "height": h, "parent": parent, "name": name})))
}

fn press(s: &mut Session, layer: NodeId, action: Value) {
    on(s, layer, "onClick", action);
}

fn hit(s: &mut Session, p: Value) -> Value {
    ex(s, "proto.hitTest", p)
}

fn said(r: &Value) -> (&str, &str) {
    (r["verdict"].as_str().unwrap_or_default(), r["reason"].as_str().unwrap_or_default())
}

fn blocker(r: &Value) -> Option<NodeId> {
    id_of(&r["blockers"][0]["id"])
}

/// Two screens; `A` has a button "Go" at (20, 20), 100 × 40, that goes to `B`.
fn two() -> (Session, NodeId, NodeId, NodeId) {
    let mut s = Session::new();
    let (a, b) = (frame(&mut s, "A", 0.0), frame(&mut s, "B", 400.0));
    let go = rect(&mut s, "Go", a, 20.0, 20.0);
    press(&mut s, go, navigate(b));
    (s, a, b, go)
}

/// The defect: a scenario presses "Go" and passes, while a layer that takes clicks lies over all
/// of it. Without the hit test nothing says so (the result is what it was before).
#[test]
fn a_covered_button_passes_by_name_and_is_contradicted_by_the_hit_test() {
    let (mut s, a, b, go) = two();
    let notice = block(&mut s, "Notice", a, [0.0, 0.0, 300.0, 120.0]);
    ex(&mut s, "variable.createCollection", json!({"name": "State"}));
    ex(&mut s, "variable.create", json!({"collection": "State", "name": "seen", "type": "boolean", "value": false}));
    press(&mut s, notice, json!({"type": "setVariable", "variable": "seen", "value": true}));
    let steps = json!([{"click": go, "expect": {"screen": b}}]);

    let plain = ex(&mut s, "proto.simulate", json!({"start": a, "steps": steps}));
    assert_eq!(plain["passed"], true, "the logical step works: {plain}");
    assert!(plain.get("hitTest").is_none() && plain["steps"][0].get("hit").is_none(), "nobody asked: {plain}");

    let r = ex(&mut s, "proto.simulate", json!({"start": a, "steps": steps, "hitTest": true}));
    assert_eq!(r["passed"], true, "the state rules are kept apart from the pointer: {r}");
    assert_eq!((&r["hitTest"]["tested"], &r["hitTest"]["contradicted"]), (&json!(1), &json!(1)));
    let h = &r["steps"][0]["hit"];
    assert_eq!(said(h), ("contradicted", "covered"), "{h}");
    assert_eq!((id_of(&h["target"]["id"]), blocker(h)), (Some(go), Some(notice)));
    assert_eq!((&h["blockers"][0]["relation"], &h["blockers"][0]["share"]), (&json!("over"), &json!(1.0)));
    assert_eq!(h["tested"][0]["screen"], json!([70.0, 40.0]), "the middle, from the screen's top-left");
    assert_eq!((id_of(&h["expected"]["screen"]["id"]), id_of(&h["actual"]["screen"]["id"])), (Some(b), Some(a)));
    assert_eq!(h["frame"]["id"], json!(a));

    // Moved out of the way with an ordinary edit, it is reached; undone, covered again; redone.
    ex(&mut s, "node.set", json!({"id": notice, "props": {"y": 200}}));
    assert_eq!(said(&hit(&mut s, json!({"target": go}))), ("verified", "reached"));
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(said(&hit(&mut s, json!({"target": go}))), ("contradicted", "covered"));
    ex(&mut s, "edit.redo", json!({}));
    assert_eq!(said(&hit(&mut s, json!({"target": go}))), ("verified", "reached"));
}

#[test]
fn a_layer_that_only_paints_lets_the_click_through() {
    let (mut s, a, _, go) = two();
    let art = block(&mut s, "Art", a, [0.0, 0.0, 300.0, 120.0]);
    let r = hit(&mut s, json!({"target": go}));
    assert_eq!(said(&r), ("verified", "reached"), "an opaque rectangle proves nothing: {r}");
    assert_eq!(r["drawnAbove"], json!([{"id": art, "name": "Art"}]));
    assert_eq!(r["blockers"], Value::Null, "{r}");
    // One that reacts to something else (a hover) lets the click through as well.
    on(&mut s, art, "onHover", json!({"type": "scrollTo", "dest": go}));
    assert_eq!(said(&hit(&mut s, json!({"target": go}))), ("verified", "reached"));
}

#[test]
fn a_covered_middle_is_not_a_covered_button() {
    let (mut s, a, b, go) = two();
    // Over the middle 40 of its 100 units, from its top to its bottom.
    let badge = block(&mut s, "Badge", a, [50.0, 10.0, 40.0, 60.0]);
    press(&mut s, badge, json!({"type": "back"}));
    let r = hit(&mut s, json!({"target": go}));
    assert_eq!(said(&r), ("verified", "partlyCovered"), "{r}");
    assert_eq!((&r["tested"][0]["reached"], &r["tested"][1]["reached"]), (&json!(false), &json!(true)));
    assert_eq!((&r["reach"]["fraction"], &r["reach"]["free"]), (&json!(0.6), &json!([20.0, 20.0, 30.0, 40.0])));
    assert_eq!(blocker(&r), Some(badge));
    // One given point that misses is about that point, and says how much of the rest is reached.
    let r = hit(&mut s, json!({"target": go, "at": {"x": 50, "y": 20}}));
    assert_eq!(said(&r), ("contradicted", "pointMissed"), "{r}");
    assert_eq!(r["reach"]["fraction"], 0.6);
    assert_eq!(said(&hit(&mut s, json!({"target": go, "at": {"x": 5, "y": 5}}))), ("verified", "reached"));
    assert_eq!(said(&hit(&mut s, json!({"target": go, "at": {"x": 25, "y": 25, "from": "screen"}}))), ("verified", "reached"));
    let _ = b;
}

#[test]
fn a_covering_layer_that_does_the_same_is_no_obstacle() {
    let (mut s, a, b, go) = two();
    let copy = block(&mut s, "Label", a, [20.0, 20.0, 100.0, 40.0]);
    press(&mut s, copy, navigate(b));
    let r = hit(&mut s, json!({"target": go}));
    assert_eq!(said(&r), ("verified", "sameOutcome"), "{r}");
    assert_eq!(id_of(&r["tested"][0]["receiver"]["id"]), Some(copy), "who takes it is still said");
}

#[test]
fn a_label_means_the_button_around_it_and_a_card_its_own_free_part() {
    let mut s = Session::new();
    let (a, b, c) = (frame(&mut s, "A", 0.0), frame(&mut s, "B", 400.0), frame(&mut s, "C", 800.0));
    let card = container(&mut s, "Card", a, [20.0, 20.0, 200.0, 200.0]);
    press(&mut s, card, navigate(b));
    let label = block(&mut s, "Label", card, [10.0, 10.0, 50.0, 20.0]);
    let r = hit(&mut s, json!({"target": label}));
    assert_eq!((said(&r), id_of(&r["expects"]["id"])), (("verified", "reached"), Some(card)), "{r}");
    // A button in the card's middle takes the click there; the card is reached around it.
    let inner = block(&mut s, "Inner", card, [80.0, 80.0, 40.0, 40.0]);
    press(&mut s, inner, navigate(c));
    let r = hit(&mut s, json!({"target": card}));
    assert_eq!(said(&r), ("verified", "partlyCovered"), "{r}");
    assert_eq!((blocker(&r), &r["blockers"][0]["relation"]), (Some(inner), &json!("inside")));
}

#[test]
fn nested_clipping_cuts_a_button_off() {
    let (mut s, a, b, _) = two();
    let outer = container(&mut s, "Outer", a, [20.0, 100.0, 200.0, 100.0]);
    let inner = container(&mut s, "Inner", outer, [0.0, 0.0, 200.0, 200.0]);
    ex(&mut s, "node.set", json!({"ids": [outer, inner], "props": {"clip": true}}));
    let gone = block(&mut s, "Cut", inner, [10.0, 120.0, 100.0, 40.0]);
    let half = block(&mut s, "Half", inner, [10.0, 80.0, 100.0, 40.0]);
    press(&mut s, gone, navigate(b));
    press(&mut s, half, navigate(b));
    let r = hit(&mut s, json!({"target": gone}));
    assert_eq!(said(&r), ("contradicted", "offScreen"), "{r}");
    assert!(ex(&mut s, "proto.simulate", json!({"start": a, "steps": [{"click": gone}]}))["passed"] == true, "by name it works");
    let r = hit(&mut s, json!({"target": half}));
    assert_eq!(said(&r), ("verified", "reached"), "{r}");
    assert_eq!(r["area"], json!([30.0, 180.0, 100.0, 20.0]), "only its upper half shows");
}

/// A phone screen 300 × 200 over a 300 × 400 frame: the frame scrolls.
#[test]
fn a_button_below_the_screen_is_reached_by_scrolling_and_a_fixed_bar_may_hide_it() {
    let (mut s, a, b, _) = two();
    let low = block(&mut s, "Low", a, [20.0, 350.0, 100.0, 40.0]);
    press(&mut s, low, navigate(b));
    let small = json!({"width": 300, "height": 200});
    let r = hit(&mut s, json!({"target": low, "viewport": small}));
    assert_eq!(said(&r), ("verified", "afterScroll"), "{r}");
    assert_eq!((&r["scroll"], &r["viewport"]["source"]), (&json!([{"frame": a, "x": 0.0, "y": 200.0}]), &json!("given")));
    // Where the frame is scrolled can be given: at its top the button is not there to press.
    let top = hit(&mut s, json!({"target": low, "viewport": small, "scroll": [{"frame": a, "y": 0}]}));
    assert_eq!(said(&top), ("contradicted", "offScreen"), "{top}");
    // Without a device the frame shows whole.
    assert_eq!(said(&hit(&mut s, json!({"target": low}))), ("verified", "reached"));
    // The frame can't scroll further, and a bar fixed to the screen's bottom lies over the end.
    let bar = block(&mut s, "Bar", a, [0.0, 340.0, 300.0, 60.0]);
    press(&mut s, bar, json!({"type": "back"}));
    ex(&mut s, "node.set", json!({"id": bar, "props": {"scrollPosition": "fixed", "constraints": {"vertical": "bottom"}}}));
    let r = hit(&mut s, json!({"target": low, "viewport": small}));
    assert_eq!(said(&r), ("inconclusive", "coveredWhereTried"), "the bar doesn't scroll with it: {r}");
    assert_eq!(blocker(&r), Some(bar));
}

#[test]
fn a_dialog_blocks_what_is_behind_it_on_purpose() {
    let (mut s, a, _, go) = two();
    let menu = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 600, "width": 150, "height": 100, "name": "Dialog"})));
    let ok = rect(&mut s, "OK", menu, 10.0, 10.0);
    press(&mut s, ok, json!({"type": "closeOverlay"}));
    let open = rect(&mut s, "Open", a, 20.0, 100.0);
    press(&mut s, open, json!({"type": "openOverlay", "dest": menu, "position": "center", "closeOnOutside": false}));
    let behind = hit(&mut s, json!({"start": a, "steps": [{"click": open}], "target": go}));
    assert_eq!(said(&behind), ("contradicted", "underOverlay"), "{behind}");
    assert_eq!((blocker(&behind), &behind["blockers"][0]["relation"]), (Some(menu), &json!("overlay")));
    // In the dialog: 150 × 100 in the middle of 300 × 400, so its button is at (85, 160).
    let r = hit(&mut s, json!({"start": a, "steps": [{"click": open}], "target": ok}));
    assert_eq!((said(&r), &r["area"]), (("verified", "reached"), &json!([85.0, 160.0, 100.0, 40.0])), "{r}");
    // The outside of an overlay as big as the screen can't be clicked.
    ex(&mut s, "node.set", json!({"id": menu, "props": {"width": 300, "height": 400}}));
    let run = ex(&mut s, "proto.simulate", json!({"start": a, "steps": [{"click": open}, {"type": "clickOutside"}], "hitTest": true}));
    assert_eq!(said(&run["steps"][1]["hit"]), ("contradicted", "noOutside"), "{run}");
}

#[test]
fn what_a_pointer_test_cannot_answer_is_said() {
    let (mut s, a, _, go) = two();
    let plain = block(&mut s, "Plain", a, [20.0, 200.0, 50.0, 50.0]);
    for (p, reason) in [
        (json!({"target": plain}), "noReaction"),
        (json!({"target": go, "gesture": "hover"}), "noReaction"),
        (json!({"target": go, "gesture": "drag"}), "notAPointerTest"),
    ] {
        assert_eq!(said(&hit(&mut s, p.clone())), ("unsupported", reason), "{p}");
    }
    ex(&mut s, "node.set", json!({"id": go, "props": {"visible": false}}));
    assert_eq!(said(&hit(&mut s, json!({"target": go}))), ("unsupported", "notShowing"));
    for p in [
        json!({}),
        json!({"at": {"x": 1, "y": 1}}),
        json!({"target": 999_999}),
        json!({"target": go, "at": {"x": 1}}),
        json!({"target": go, "at": {"x": 1, "y": 1, "from": "page"}}),
        json!({"target": go, "viewport": {"width": 0, "height": 10}}),
        json!({"target": go, "scroll": [{"frame": 999_999}]}),
        json!({"target": go, "steps": [{"click": plain}]}),
    ] {
        assert!(s.execute("proto.hitTest", &p).is_err(), "{p}");
    }
    assert!(s.execute("proto.simulate", &json!({"steps": [], "viewport": {"width": 10, "height": 10}})).is_err());
}

/// Auto layout can stack its first child on top. What is drawn on top takes the click.
#[test]
fn the_layer_drawn_on_top_takes_the_click_when_the_first_is_on_top() {
    let mut s = Session::new();
    let (a, b, c) = (frame(&mut s, "A", 0.0), frame(&mut s, "B", 400.0), frame(&mut s, "C", 800.0));
    let row = container(&mut s, "Row", a, [20.0, 20.0, 200.0, 60.0]);
    let first = block(&mut s, "First", row, [0.0, 0.0, 100.0, 40.0]);
    let second = block(&mut s, "Second", row, [100.0, 0.0, 100.0, 40.0]);
    press(&mut s, first, navigate(b));
    press(&mut s, second, navigate(c));
    ex(&mut s, "node.set", json!({"id": row, "props": {"layoutMode": "HORIZONTAL", "gap": -40, "padding": 0}}));
    let overlap = |s: &mut Session, on_top: &str| {
        let r = s.doc().unwrap().world_bounds(first).unwrap();
        ex(s, "node.set", json!({"id": row, "props": {"reverseZ": on_top == "first"}}));
        let p = json!({"start": a, "at": {"x": r.x1 - 10.0, "y": r.y0 + 10.0, "from": "screen"}});
        id_of(&hit(s, p)["receiver"]["id"])
    };
    assert_eq!(overlap(&mut s, "last"), Some(second));
    assert_eq!(overlap(&mut s, "first"), Some(first));
}

/// A layer that stays put while the rest scrolls is drawn over it, whichever child is on top.
#[test]
fn a_fixed_layer_is_on_top_whichever_way_the_children_are_stacked() {
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let row = container(&mut s, "Row", a, [20.0, 20.0, 200.0, 60.0]);
    let (one, two) = (block(&mut s, "One", row, [0.0, 0.0, 100.0, 40.0]), block(&mut s, "Two", row, [100.0, 0.0, 100.0, 40.0]));
    for (fixed, first_on_top) in [(one, false), (two, false), (one, true), (two, true)] {
        ex(&mut s, "node.set", json!({"id": row, "props": {"layoutMode": "HORIZONTAL", "reverseZ": first_on_top}}));
        let mut doc = s.doc().unwrap().clone();
        doc.node_mut(fixed).unwrap().scroll_position = figcraft_doc::proto::ScrollPosition::Fixed;
        crate::proto_view::raise_fixed(&mut doc);
        assert_eq!(doc.node(row).unwrap().paint_order().last(), Some(fixed), "fixed {fixed}, first on top: {first_on_top}");
    }
}

/// The finding: once per covered layer, however many scenarios press it, gone once it is free.
#[test]
fn a_scenario_that_presses_a_covered_button_is_reported_once() {
    let (mut s, a, b, go) = two();
    let notice = block(&mut s, "Notice", a, [0.0, 0.0, 300.0, 120.0]);
    press(&mut s, notice, json!({"type": "scrollTo", "dest": go}));
    for name in ["One", "Two"] {
        ex(&mut s, "proto.scenario.add", json!({"name": name, "start": a, "steps": [{"click": go}], "expect": {"screen": b}}));
    }
    let blocked = |s: &mut Session| -> Vec<Value> {
        let r = ex(s, "design.check", json!({"rules": ["scenario.blocked"]}));
        r["findings"].as_array().unwrap().clone()
    };
    let found = blocked(&mut s);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((&found[0]["nodes"], &found[0]["severity"]), (&json!([go, notice]), &json!("major")));
    assert!(found[0]["evidence"].as_str().unwrap().contains("S1 steps[0]") && found[0]["evidence"].as_str().unwrap().contains("2 scenario steps"));
    assert_eq!(ex(&mut s, "proto.scenario.run", json!({}))["passed"], true, "both still pass by name");
    assert_eq!(ex(&mut s, "proto.scenario.run", json!({"hitTest": true}))["hitTest"]["contradicted"], 2);
    ex(&mut s, "edit.delete", json!({"ids": [notice]}));
    assert_eq!(blocked(&mut s), Vec::<Value>::new());
}
