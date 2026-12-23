//! `design.impact`: what an edit to something shared reaches, against what the edit then does.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use super::{doc_json, err, ex, frame, label, nid, rect};
use crate::Session;

/// Two screens with a button component on each; the one on "Second" has a colour of its own and
/// text of its own.
struct Shared {
    s: Session,
    main: NodeId,
    plate: NodeId,
    first: NodeId,
    second: NodeId,
    plain: NodeId,
    changed: NodeId,
}

fn copy_of(s: &Session, instance: NodeId, main: NodeId) -> NodeId {
    let doc = s.doc().unwrap();
    doc.subtree(instance).into_iter().find(|id| doc.node(*id).unwrap().source == Some(main)).unwrap()
}

fn shared() -> Shared {
    let mut s = Session::new();
    let (first, second) = (frame(&mut s, "First", 0.0, 320.0, 480.0), frame(&mut s, "Second", 400.0, 320.0, 480.0));
    let master = frame(&mut s, "Button", 900.0, 200.0, 48.0);
    let plate = rect(&mut s, master, [0.0, 0.0, 200.0, 48.0], json!({"name": "Plate", "fill": "#0B6E8A"}));
    label(&mut s, master, "Tiếp tục", [20.0, 12.0], json!({"name": "Label"}));
    let main = nid(&ex(&mut s, "component.create", json!({"ids": [master]})));
    let place = |s: &mut Session, parent: NodeId| nid(&ex(s, "instance.create", json!({"component": main, "parent": parent, "x": 20, "y": 400})));
    let (plain, changed) = (place(&mut s, first), place(&mut s, second));
    let own = copy_of(&s, changed, plate);
    ex(&mut s, "node.set", json!({"id": own, "props": {"fill": "#B3261E"}}));
    Shared { s, main, plate, first, second, plain, changed }
}

fn ids(v: &Value, key: &str) -> Vec<NodeId> {
    v.as_array().unwrap().iter().map(|u| crate::params::id_of(&u[key]).unwrap()).collect()
}

/// What is listed as reached changes, what is listed as kept doesn't, and asking changed nothing.
#[test]
fn a_shared_buttons_colour_reaches_the_copies_listed_and_spares_those_that_keep_their_own() {
    let Shared { mut s, main, plate, first, second, plain, changed } = shared();
    ex(&mut s, "proto.scenario.add", json!({"name": "On first", "start": first, "steps": [{"type": "wait"}]}));
    let before = doc_json(&s);
    let r = ex(&mut s, "design.impact", json!({"node": main}));
    assert_eq!((&r["subject"]["kind"], &r["total"], &r["more"]), (&json!("component"), &json!(2), &json!(0)), "{r}");
    assert_eq!((ids(&r["uses"], "node"), ids(&r["screens"], "id")), (vec![plain, changed], vec![first, second]), "{r}");
    assert_eq!((&r["uses"][0]["overrides"], &r["uses"][1]["overrides"]), (&Value::Null, &json!(["fills"])), "{r}");
    assert_eq!(r["scenarios"], json!([{"id": "S1", "name": "On first"}]), "what to run again");

    let r = ex(&mut s, "design.impact", json!({"node": plate, "fields": ["fills"]}));
    let (reached, own) = (copy_of(&s, plain, plate), copy_of(&s, changed, plate));
    assert_eq!((&r["subject"]["kind"], &r["kept"]), (&json!("layer"), &json!(1)), "{r}");
    let kept = |id: NodeId| r["uses"].as_array().unwrap().iter().find(|u| u["node"] == json!(id)).map(|u| (u["kept"].clone(), u["instance"].clone()));
    assert_eq!((kept(reached), kept(own)), (Some((json!(false), json!(plain))), Some((json!(true), json!(changed)))), "{r}");
    assert_eq!(doc_json(&s), before, "asking changes nothing");

    let fill = |s: &Session, id: NodeId| format!("{:?}", s.doc().unwrap().node(id).unwrap().fills);
    let was = (fill(&s, reached), fill(&s, own));
    ex(&mut s, "node.set", json!({"id": plate, "props": {"fill": "#1B5E20"}}));
    assert_ne!(fill(&s, reached), was.0, "listed as reached, and it was");
    assert_eq!(fill(&s, own), was.1, "listed as kept, and it was");
}

/// A colour variable read by a layer, through another variable, by a style and by a click.
#[test]
fn a_variable_is_traced_through_what_reads_it() {
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0, 320.0, 480.0);
    let bound = rect(&mut s, a, [0.0, 0.0, 40.0, 40.0], json!({"name": "Bound"}));
    let alias = rect(&mut s, a, [50.0, 0.0, 40.0, 40.0], json!({"name": "Alias"}));
    let free = rect(&mut s, a, [100.0, 0.0, 40.0, 40.0], json!({"name": "Free"}));
    ex(&mut s, "variable.createCollection", json!({"name": "Theme"}));
    let var = |s: &mut Session, name: &str, value: Value| {
        ex(s, "variable.create", json!({"collection": "Theme", "name": name, "type": "number", "value": value}))["id"].clone()
    };
    let radius = var(&mut s, "radius", json!(12));
    let card = var(&mut s, "card radius", json!({"alias": radius}));
    ex(&mut s, "variable.bind", json!({"ids": [bound], "field": "cornerRadius", "variable": radius}));
    ex(&mut s, "variable.bind", json!({"ids": [alias], "field": "cornerRadius", "variable": card}));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": free, "trigger": {"type": "onClick"}, "actions": [{"type": "setVariable", "variable": "radius", "value": 0}]}),
    );
    let r = ex(&mut s, "design.impact", json!({"variable": "Theme/radius"}));
    let via: Vec<(Value, Value)> = r["uses"].as_array().unwrap().iter().map(|u| (u["node"].clone(), u["via"].clone())).collect();
    assert_eq!(via, [(json!(bound), json!("binding")), (json!(alias), json!("binding")), (json!(free), json!("interaction"))], "{r}");
    assert_eq!(r["through"]["variables"], json!([{"id": card, "name": "card radius"}]), "{r}");
    let r = ex(&mut s, "design.impact", json!({"variable": card}));
    assert_eq!((ids(&r["uses"], "node"), &r["through"]["variables"]), (vec![alias], &json!([])), "the other way round it reaches less");
}

#[test]
fn a_styles_wearers_come_in_pages_and_bad_questions_are_refused_by_name() {
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0, 320.0, 480.0);
    let boxes: Vec<NodeId> = (0..5).map(|i| rect(&mut s, a, [f64::from(i) * 50.0, 0.0, 40.0, 40.0], json!({"fill": "#336699"}))).collect();
    let style = ex(&mut s, "style.create", json!({"type": "paint", "name": "Brand", "from": boxes[0]}))["id"].clone();
    ex(&mut s, "style.apply", json!({"ids": boxes, "style": style}));
    let r = ex(&mut s, "design.impact", json!({"style": "Brand", "limit": 2, "offset": 1}));
    assert_eq!((&r["total"], ids(&r["uses"], "node"), &r["more"]), (&json!(5), boxes[1..3].to_vec(), &json!(2)), "{r}");
    for (p, names) in [
        (json!({}), "exactly one"),
        (json!({"style": "Brand", "variable": "x"}), "exactly one"),
        (json!({"style": "Nope"}), "`style`"),
        (json!({"variable": "Nope"}), "`variable`"),
        (json!({"node": boxes[0]}), "`node`"),
        (json!({"node": 999_999}), "`node`"),
        (json!({"style": "Brand", "limit": 0}), "`limit`"),
        (json!({"style": "Brand", "fields": ["colour"]}), "`fields`"),
    ] {
        let e = err(&mut s, "design.impact", p.clone());
        assert!(e.contains(names), "{p}: {e}");
    }
}
