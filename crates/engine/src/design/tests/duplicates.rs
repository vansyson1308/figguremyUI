//! `design.duplicates` and `design.consolidate`: what is paired and what isn't, and that making
//! two components one loses nothing or doesn't happen.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use super::{doc_json, err, ex, frame, label, nid};
use crate::Session;

/// A component of a plate and a label in a frame, coloured by variable `var` when there is one.
fn button(s: &mut Session, name: &str, x: f64, text_layer: &str, var: Option<&str>) -> NodeId {
    let f = frame(s, name, x, 160.0, 48.0);
    ex(s, "node.set", json!({"id": f, "props": {"layout": "horizontal", "padding": 12, "fill": "#0B6E8A"}}));
    label(s, f, "Tiếp tục", [12.0, 12.0], json!({"name": text_layer}));
    if let Some(v) = var {
        ex(s, "variable.bind", json!({"ids": [f], "field": "fills", "variable": v}));
    }
    nid(&ex(s, "component.create", json!({"ids": [f]})))
}

fn place(s: &mut Session, main: NodeId, parent: NodeId, y: f64) -> NodeId {
    nid(&ex(s, "instance.create", json!({"component": main, "parent": parent, "x": 20, "y": y})))
}

fn inner(s: &Session, instance: NodeId) -> NodeId {
    s.doc().unwrap().node(instance).unwrap().children[0]
}

fn said(s: &Session, instance: NodeId) -> String {
    let doc = s.doc().unwrap();
    doc.node(doc.node(instance).unwrap().children[0]).unwrap().kind.text().unwrap().characters.clone()
}

struct Two {
    s: Session,
    screen: NodeId,
    a: NodeId,
    b: NodeId,
    /// An instance of `b` with a text of its own.
    own: NodeId,
}

/// "Button" and "CTA": the same tree, the same colour variable, the same layer name; and a card
/// that looks like them and is made otherwise.
fn two(text_layer_of_b: &str) -> Two {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut s, "variable.create", json!({"collection": "Theme", "name": "accent", "type": "color", "value": "#0B6E8A"}));
    let screen = frame(&mut s, "Screen", 0.0, 320.0, 480.0);
    let a = button(&mut s, "Button", 600.0, "Label", Some("Theme/accent"));
    let b = button(&mut s, "CTA", 900.0, text_layer_of_b, Some("Theme/accent"));
    ex(&mut s, "node.set", json!({"id": b, "props": {"cornerRadius": 12}}));
    place(&mut s, a, screen, 20.0);
    place(&mut s, a, screen, 80.0);
    let own = place(&mut s, b, screen, 140.0);
    let text = inner(&s, own);
    ex(&mut s, "text.set", json!({"id": text, "characters": "Đăng ký ngay"}));
    Two { s, screen, a, b, own }
}

fn pairs(r: &Value) -> Vec<(String, String, Vec<String>)> {
    let name = |v: &Value| v["name"].as_str().unwrap().to_string();
    let why = |v: &Value| v["evidence"].as_array().unwrap().iter().map(|e| e.as_str().unwrap().to_string()).collect();
    r["pairs"].as_array().unwrap().iter().map(|p| (name(&p["a"]), name(&p["b"]), why(p))).collect()
}

#[test]
fn parts_made_alike_are_paired_and_parts_that_only_look_alike_are_not() {
    let Two { mut s, a, b, .. } = two("Label");
    // The same picture made of another tree: no plate frame, a rectangle under a text.
    let look = frame(&mut s, "Lookalike", 1200.0, 160.0, 48.0);
    super::rect(&mut s, look, [0.0, 0.0, 160.0, 48.0], json!({"name": "Plate", "fill": "#0B6E8A"}));
    label(&mut s, look, "Tiếp tục", [12.0, 12.0], json!({"name": "Label"}));
    ex(&mut s, "component.create", json!({"ids": [look]}));
    // The same tree and nothing else in common: a heading in a box.
    let other = button(&mut s, "Banner", 1500.0, "Heading", None);
    let before = doc_json(&s);
    let r = ex(&mut s, "design.duplicates", json!({}));
    assert_eq!(pairs(&r), [("Button".into(), "CTA".into(), vec!["structure".into(), "bindings".into(), "layerNames".into()])], "{r}");
    let p = &r["pairs"][0];
    assert_eq!((&p["bindings"], &p["a"]["instances"], &p["b"]["instances"]), (&json!({"same": 1, "different": 0}), &json!(2), &json!(1)), "{r}");
    assert_eq!(p["differences"], json!([{"a": a, "b": b, "name": "Button", "what": ["corners"]}]), "{r}");
    assert_eq!(p["preview"], json!({"command": "design.consolidate.preview", "params": {"keep": a, "replace": b}}), "the one used most is kept");
    assert_eq!(doc_json(&s), before);
    let e = err(&mut s, "design.consolidate", json!({"keep": a, "replace": other}));
    assert!(e.contains("aren't made alike"), "{e}");
}

#[test]
fn a_frame_that_repeats_a_component_is_listed_without_a_swap() {
    let Two { mut s, screen, a, .. } = two("Label");
    let f = nid(&ex(&mut s, "frame.create", json!({"parent": screen, "x": 20, "y": 300, "width": 160, "height": 48, "name": "Button copy"})));
    label(&mut s, f, "Quay lại", [12.0, 12.0], json!({"name": "Label"}));
    let r = ex(&mut s, "design.duplicates", json!({}));
    let of = r["pairs"].as_array().unwrap().iter().find(|p| p["b"]["id"] == json!(f) && p["a"]["id"] == json!(a)).unwrap();
    assert_eq!((&of["b"]["kind"], of.get("preview")), (&json!("frame"), None), "{of}");
    assert!(of["differences"].to_string().contains("text"), "{of}");
}

/// The swap keeps what the instance says, is previewed as it then happens, and is one undo step.
#[test]
fn making_two_components_one_keeps_the_texts_and_is_undone_in_one_step() {
    let Two { mut s, screen, a, b, own } = two("Label");
    ex(&mut s, "proto.scenario.add", json!({"name": "Walk", "start": screen, "steps": [{"click": own}]}));
    let before = doc_json(&s);
    let r = ex(&mut s, "design.consolidate.preview", json!({"keep": a, "replace": b, "picture": true}));
    assert_eq!(
        (&r["safe"], &r["unused"], &r["scenarios"]),
        (&json!(true), &json!(true), &json!([{"id": "S1", "name": "Walk"}])),
        "{}",
        r["instances"]
    );
    assert_eq!((&r["instances"][0]["node"], &r["instances"][0]["textsLost"]), (&json!(own), &json!([])));
    assert_eq!(r["instances"][0]["looks"], true, "its corners change: {r}");
    assert!(r["width"].as_u64().unwrap() > 200 && r["data"].as_str().unwrap().len() > 200);
    assert_eq!(doc_json(&s), before, "a preview changes nothing");

    let undo = s.undo_depth().0;
    let r = ex(&mut s, "design.consolidate", json!({"keep": a, "replace": b}));
    assert_eq!((&r["swapped"], said(&s, own).as_str()), (&json!([own]), "Đăng ký ngay"), "{r}");
    assert!(s.doc().unwrap().contains(b), "the replaced component stays");
    assert_eq!(ex(&mut s, "proto.scenario.run", json!({}))["results"][0]["steps"][0]["index"], 0);
    assert_eq!(s.undo_depth().0, undo + 1);
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(doc_json(&s)["nodes"], before["nodes"]);
}

/// Layers called otherwise lose what was written on them: the preview says so, and the swap is
/// refused until they have the same names.
#[test]
fn a_swap_that_would_lose_a_text_is_refused() {
    let Two { mut s, a, b, own, .. } = two("Caption");
    let r = ex(&mut s, "design.consolidate.preview", json!({"keep": a, "replace": b}));
    assert_eq!((&r["safe"], &r["instances"][0]["textsLost"]), (&json!(false), &json!(["Đăng ký ngay"])), "{r}");
    let before = doc_json(&s);
    let e = err(&mut s, "design.consolidate", json!({"keep": a, "replace": b}));
    assert!(e.contains("Đăng ký ngay") && e.contains("same names"), "{e}");
    assert_eq!(doc_json(&s), before);
    let text = s.doc().unwrap().node(b).unwrap().children[0];
    ex(&mut s, "node.set", json!({"id": text, "props": {"name": "Label"}}));
    ex(&mut s, "design.consolidate", json!({"keep": a, "replace": b}));
    assert_eq!(said(&s, own), "Đăng ký ngay");
}

/// A set's instance keeps its state: a variant the kept set lacks is a loss, not a silent change
/// to its first one.
#[test]
fn a_variant_the_kept_set_lacks_stops_the_swap() {
    let mut s = Session::new();
    let screen = frame(&mut s, "Screen", 0.0, 320.0, 480.0);
    let set = |s: &mut Session, x: f64, states: [&str; 2]| {
        let v = states.map(|st| {
            let c = button(s, &format!("State={st}"), x, "Label", None);
            ex(s, "node.set", json!({"id": c, "props": {"y": if st == "Default" { 0 } else { 80 }}}));
            c
        });
        ex(s, "component.combineVariants", json!({"ids": v}));
        v
    };
    let a = set(&mut s, 600.0, ["Default", "Busy"]);
    let b = set(&mut s, 900.0, ["Default", "Error"]);
    let parent = |s: &Session, id: NodeId| s.doc().unwrap().node(id).unwrap().parent.unwrap();
    let (keep, replace) = (parent(&s, a[0]), parent(&s, b[0]));
    place(&mut s, b[0], screen, 20.0);
    let r = ex(&mut s, "design.consolidate.preview", json!({"keep": keep, "replace": replace}));
    assert_eq!(r["variantsLost"], json!([]), "a variant nobody uses is no loss: {r}");
    place(&mut s, b[1], screen, 80.0);
    let r = ex(&mut s, "design.consolidate.preview", json!({"keep": keep, "replace": replace}));
    assert_eq!((&r["variantsLost"], &r["safe"]), (&json!(["State=Error"]), &json!(false)), "{r}");
    let e = err(&mut s, "design.consolidate", json!({"keep": keep, "replace": replace}));
    assert!(e.contains("State=Error") || e.contains("aren't made alike"), "{e}");
}
