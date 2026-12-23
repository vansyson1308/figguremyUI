//! `proto.stress`: what other sizes and texts do to a design, on copies.

use figcraft_doc::{NodeId, NodeKind};
use serde_json::{Value, json};

use super::{err, file};
use crate::Session;
use crate::proto_sim::tests::ex;

struct Booking {
    s: Session,
    screen: NodeId,
    name: NodeId,
    price: NodeId,
    button: NodeId,
}

fn id(v: &Value) -> NodeId {
    crate::params::id_of(&v["id"]).unwrap()
}

/// A 390 px screen that is right at its own width: a service, its price, held to the right edge,
/// and a button drawn at the right that stays where it was drawn.
fn booking() -> Booking {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    let frame = |s: &mut Session, name: &str, x: f64| id(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 390, "height": 600, "name": name})));
    let (screen, done) = (frame(&mut s, "Đặt lịch", 0.0), frame(&mut s, "Đã đặt", 500.0));
    let mut text = |chars: &str, x: f64, right: bool| {
        let props = json!({"name": chars, "fontSize": 16, "constraints": {"horizontal": if right { "right" } else { "left" }, "vertical": "top"}});
        id(&ex(&mut s, "text.create", json!({"text": chars, "x": x, "y": 40, "parent": screen, "props": props})))
    };
    let (name, price) = (text("Thay lốp xe", 20.0, false), text("250.000 đ", 280.0, true));
    let button = id(&ex(
        &mut s,
        "shape.rectangle",
        json!({"x": 280, "y": 500, "width": 90, "height": 48, "parent": screen, "props": {"name": "Đặt", "fill": "#0B6E8A"}}),
    ));
    ex(&mut s, "proto.interaction.add", json!({"id": button, "dest": done}));
    ex(&mut s, "proto.scenario.add", json!({"name": "Đặt", "start": screen, "steps": [{"click": button}], "expect": {"screen": done}}));
    Booking { s, screen, name, price, button }
}

fn list(v: &Value) -> Vec<(String, Vec<NodeId>, Vec<u64>)> {
    let ids = |v: &Value| v.as_array().unwrap().iter().map(|n| crate::params::id_of(&n["id"]).unwrap()).collect();
    let cells = |v: &Value| v.as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    v.as_array().unwrap().iter().map(|p| (p["rule"].as_str().unwrap().to_string(), ids(&p["nodes"]), cells(&p["cells"]))).collect()
}

/// The button is out of sight at 280 and 240 px and nowhere else; the file stays as it was.
#[test]
fn a_button_left_off_a_narrow_screen_is_found_at_the_widths_it_is_off() {
    let Booking { mut s, screen, button, .. } = booking();
    let before = file(&s);
    let r = ex(&mut s, "proto.stress", json!({"sizes": [390, 280, 240]}));
    assert_eq!(file(&s), before, "only copies are resized");
    assert_eq!((&r["designed"]["width"], &r["designed"]["problems"]), (&json!(390.0), &json!(0)), "{r}");
    let kinds: Vec<&Value> = r["cells"].as_array().unwrap().iter().map(|c| &c["kind"]).collect();
    assert_eq!(kinds, ["designed", "adaptation", "adaptation"]);
    assert_eq!(r["cells"][0]["newProblems"], 0, "at its own width it is what it was");
    let p = list(&r["problems"]);
    assert!(p.contains(&("scenario.blocked".into(), vec![button], vec![1, 2])), "{p:?}");
    let blocked = r["problems"].as_array().unwrap().iter().find(|p| p["rule"] == "scenario.blocked").unwrap();
    assert_eq!((&blocked["where"]["scenario"], &blocked["where"]["screen"]["id"]), (&json!("S1"), &json!(screen)));
    assert_eq!(blocked["where"]["area"], json!([280.0, 500.0, 90.0, 48.0]));
    assert_eq!(r["cells"][1]["pointerSteps"], json!({"tested": 1, "contradicted": 1, "inconclusive": 0}));
}

/// A longer name runs into the price; an edit is tried on the copies before it is made.
#[test]
fn an_edit_is_tried_over_the_whole_matrix_and_what_it_breaks_is_said() {
    let Booking { mut s, name, price, button, .. } = booking();
    let long = "Thay lốp xe trước và sau kèm kiểm tra phanh, xích và đèn";
    let ask = json!({"sizes": [390, 280], "texts": ["asIs", {"name": "tên dài", "set": {name.to_string(): long}}]});
    let r = ex(&mut s, "proto.stress", ask.clone());
    let p = list(&r["problems"]);
    assert!(p.contains(&("text.overlap".into(), vec![name, price], vec![2, 3])), "{p:?}");
    assert_eq!((&r["cells"][2]["text"], &r["cells"][2]["kind"]), (&json!("tên dài"), &json!("exploratory")));

    let before = file(&s);
    let mut with = |edit: Value| {
        let mut p = ask.clone();
        p["try"] = json!([{"command": "node.set", "params": edit}]);
        ex(&mut s, "proto.stress", p)["tried"].clone()
    };
    let pin = |to: &str| json!({"id": button, "props": {"constraints": {"horizontal": to, "vertical": "top"}}});
    let good = with(pin("right"));
    assert_eq!((&good["breaksNothing"], &good["broken"]), (&json!(true), &json!(0)), "{good}");
    assert!(list(&good["mends"]).contains(&("scenario.blocked".into(), vec![button], vec![1, 3])), "{good}");
    // Further left it is on the narrow screen, and over nothing; but a sliver of a button there
    // is one no finger hits, at every width.
    let bad = with(json!({"id": button, "props": {"x": 100, "width": 12}}));
    assert_eq!(bad["breaksNothing"], false, "{bad}");
    let broken = &bad["breaks"][0];
    assert_eq!((&broken["rule"], &broken["atDesign"], &broken["cells"]), (&json!("target.small"), &json!(true), &json!([0, 1, 2, 3])), "{bad}");
    assert_eq!(file(&s), before, "trying changes nothing");
}

/// A time in a box too narrow for it is split, "08:3 / 0"; wrapping between words isn't, nor is
/// text joined on purpose to see where it goes.
#[test]
fn a_word_split_over_two_lines_is_found() {
    let Booking { mut s, screen, .. } = booking();
    let mut boxed = |chars: &str, y: f64, w: f64| {
        let props = json!({"fontSize": 16, "textAutoResize": "height", "width": w});
        id(&ex(&mut s, "text.create", json!({"text": chars, "x": 20, "y": y, "parent": screen, "props": props})))
    };
    let (time, words) = (boxed("08:30", 200.0, 30.0), boxed("Thứ Năm tới", 300.0, 60.0));
    let r = ex(&mut s, "proto.stress", json!({"sizes": [390, 380], "texts": ["asIs", "unbroken"]}));
    let own: Vec<(u64, Value)> = r["atDesign"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["rule"] == "text.brokenWord")
        .map(|p| (p["nodes"][0].as_u64().unwrap(), p["cells"].clone()))
        .collect();
    assert_eq!(own, [(time.0, json!([0, 1, 2, 3]))], "{r}");
    assert!(!list(&r["problems"]).iter().any(|(rule, nodes, _)| rule == "text.brokenWord" && nodes.contains(&words)), "{r}");
}

/// Two labels that each run out of their own chip are cut off, not over each other: the chips
/// clip them apart.
#[test]
fn texts_their_own_frames_cut_apart_dont_overlap() {
    let Booking { mut s, screen, .. } = booking();
    for (x, chars) in [(20, "Thứ Năm"), (110, "Thứ Sáu")] {
        let chip = json!({"x": x, "y": 200, "width": 80, "height": 40, "parent": screen, "name": "Ngày", "props": {"clip": true}});
        let chip = id(&ex(&mut s, "frame.create", chip));
        ex(&mut s, "text.create", json!({"text": chars, "x": 4, "y": 10, "parent": chip, "props": {"fontSize": 14}}));
    }
    let r = ex(&mut s, "proto.stress", json!({"sizes": [390], "texts": ["long"]}));
    let rules: Vec<String> = list(&r["problems"]).into_iter().map(|(rule, ..)| rule).collect();
    assert!(rules.contains(&"text.clipped".to_string()) && !rules.contains(&"text.overlap".to_string()), "{rules:?}");
}

/// Words that come from variables (a file in two languages, a name typed earlier) are changed as
/// they show; what reads the variable goes on with the prototype's own value.
#[test]
fn texts_a_variable_decides_are_changed_where_they_show_only() {
    let Booking { mut s, screen, button, .. } = booking();
    ex(&mut s, "variable.createCollection", json!({"name": "Nội dung"}));
    ex(&mut s, "variable.create", json!({"collection": "Nội dung", "name": "ngày", "type": "string", "value": "Thứ Năm"}));
    let chip = json!({"x": 20, "y": 200, "width": 80, "height": 40, "parent": screen, "name": "Ngày", "props": {"clip": true}});
    let chip = id(&ex(&mut s, "frame.create", chip));
    let label = id(&ex(&mut s, "text.create", json!({"text": "?", "x": 4, "y": 10, "parent": chip, "props": {"fontSize": 14}})));
    ex(&mut s, "variable.bind", json!({"ids": [label], "field": "characters", "variable": "ngày"}));
    let ok = json!([{"expression": "ngày == \"Thứ Năm\"", "actions": [{"type": "setVariable", "variable": "ngày", "value": "Thứ Sáu"}]}]);
    let pick = json!({"id": chip, "trigger": {"type": "onClick"}, "action": {"type": "conditional", "blocks": ok}});
    ex(&mut s, "proto.interaction.add", pick);
    let steps = json!([{"click": chip, "expect": {"text": [{"node": label, "equals": "Thứ Sáu"}]}}, {"click": button}]);
    ex(&mut s, "proto.scenario.add", json!({"name": "Chọn ngày", "start": screen, "steps": steps}));
    let before = file(&s);
    let r = ex(&mut s, "proto.stress", json!({"sizes": [390], "texts": ["asIs", "long", "empty", "unbroken"], "scenarios": ["S2"]}));
    let cut = |p: &(String, Vec<NodeId>, Vec<u64>)| p.0 == "text.clipped" && p.1 == [label];
    let found: Vec<Vec<u64>> = list(&r["problems"]).iter().filter(|p| cut(p)).map(|p| p.2.clone()).collect();
    assert_eq!(found, [[1]], "the longer day is cut off by its chip: {r}");
    let failed: Vec<&Value> = r["cells"].as_array().unwrap().iter().map(|c| &c["scenarios"]["failed"]).collect();
    assert_eq!(failed, [0, 0, 0, 0], "the condition and the scenario read the variable: {r}");
    assert_eq!(file(&s), before);
    // The picture of the cell shows the longer text too.
    let shot = |s: &mut Session, text: &str| {
        ex(s, "proto.snapshot", json!({"start": screen, "around": label, "as": {"width": 390, "text": text}}))["width"].clone()
    };
    assert!(shot(&mut s, "long").as_f64() > shot(&mut s, "asIs").as_f64());
}

/// The picture of a cell is as wide as the cell, and the file isn't.
#[test]
fn a_cell_can_be_looked_at() {
    let Booking { mut s, screen, .. } = booking();
    let shot = ex(&mut s, "proto.snapshot", json!({"start": screen, "as": {"width": 320, "text": "enlarged"}}));
    assert_eq!(shot["width"], 320);
    assert!(matches!(s.doc().unwrap().node(screen).map(|n| (&n.kind, n.width)), Some((NodeKind::Frame, w)) if w == 390.0));
}

#[test]
fn what_cant_be_tried_is_refused_by_name() {
    let Booking { mut s, screen, button, .. } = booking();
    let before = file(&s);
    let step = |cmd: &str, p: Value| json!({"sizes": [320], "try": [{"command": cmd, "params": p}]});
    for (p, names) in [
        (json!({}), "`sizes`"),
        (json!({"sizes": []}), "`sizes`"),
        (json!({"sizes": ["wide"]}), "`sizes`"),
        (json!({"sizes": [1e12]}), "`sizes`"),
        (json!({"sizes": [{"height": 400}]}), "`width`"),
        (json!({"sizes": [320], "texts": ["klingon"]}), "`texts`"),
        (json!({"sizes": [320], "texts": [{"name": "x", "set": {button.to_string(): "x"}}]}), "isn't a text layer"),
        (json!({"sizes": [320], "scenarios": ["S9"]}), "`scenarios`"),
        (json!({"sizes": [320], "screens": [button]}), "`screens`"),
        (json!({"sizes": (320..332).collect::<Vec<_>>(), "texts": ["asIs", "long", "empty", "unbroken", "enlarged"]}), "ask in parts"),
        (step("file.save", json!({"path": "/tmp/x.figcraft"})), "can't be tried"),
        (step("text.missingFonts", json!({})), "can't be tried"),
        (step("no.such", json!({})), "no command"),
        (step("node.set", json!({"id": 999_999, "props": {"x": 1}})), "`try[0]`"),
    ] {
        let e = err(&mut s, "proto.stress", p.clone());
        assert!(e.contains(names), "{p}: {e}");
    }
    for p in [json!({"start": screen, "as": 3}), json!({"start": screen, "as": {"height": 3}}), json!({"start": screen, "as": {"width": 0}})] {
        assert!(err(&mut s, "proto.snapshot", p).contains("`as`"));
    }
    assert_eq!(file(&s), before);
}
