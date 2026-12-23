//! An AI agent and a person on one file: what the agent is told when its picture of the file is
//! out of date, and what it can't touch. The form is the usual one: a logo, a field, a consent
//! sentence and a button in an auto layout screen.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::{EngineError, Session};

const AGENT: Option<&str> = Some("Claude");

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn agent(s: &mut Session, cmd: &str, p: Value) -> crate::Result<Value> {
    s.execute_as(AGENT, cmd, &p)
}

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

struct Form {
    screen: NodeId,
    logo: NodeId,
    consent: NodeId,
    button: NodeId,
}

fn form(s: &mut Session) -> Form {
    let screen = id(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 360, "height": 640, "name": "Sign up"})));
    let logo = id(&ex(s, "shape.rectangle", json!({"parent": screen, "width": 80, "height": 32, "name": "Logo"})));
    let consent = id(&ex(s, "text.create", json!({"parent": screen, "characters": "I agree.", "name": "Consent"})));
    let button = id(&ex(s, "frame.create", json!({"parent": screen, "width": 200, "height": 48, "name": "Continue"})));
    ex(s, "node.set", json!({"ids": [screen], "props": {"layout": {"mode": "vertical", "gap": 8, "padding": [16, 16, 16, 16]}}}));
    Form { screen, logo, consent, button }
}

fn rev(s: &Session) -> u64 {
    s.ds().unwrap().doc_revision()
}

fn get(s: &mut Session, id: NodeId) -> Value {
    ex(s, "node.get", json!({"id": id}))
}

fn conflict(e: &EngineError) -> Value {
    assert_eq!(e.detail()["code"], "conflict", "{e}");
    e.detail()
}

/// The layers of an answer as `(name, sorted properties, by)`.
fn layers(v: &Value) -> Vec<(String, Vec<String>, String)> {
    let name = |l: &Value| l["name"].as_str().unwrap().to_string();
    let fields = |l: &Value| match (&l["properties"], &l["fields"]) {
        (Value::Object(o), _) => o.keys().cloned().collect(),
        (_, Value::Array(f)) => f.iter().map(|k| k.as_str().unwrap().to_string()).collect(),
        _ => Vec::new(),
    };
    v["layers"].as_array().unwrap().iter().map(|l| (name(l), fields(l), l["by"][0].as_str().unwrap().to_string())).collect()
}

fn named<'a>(l: &'a [(String, Vec<String>, String)], name: &str) -> &'a (String, Vec<String>, String) {
    l.iter().find(|(n, _, _)| n == name).unwrap_or_else(|| panic!("{name} isn't in {l:?}"))
}

const SENTENCE: &str = "I agree that my details are kept for this order and deleted after a year.";

/// The race: the agent reads the form; the person rewrites the consent sentence and locks the
/// logo; the agent's change from before is refused, told what changed, and what still holds of
/// it goes in without touching either. `file` is the tab it all happens on.
fn race(s: &mut Session, f: &Form, person: impl Fn(&mut Session, &str, Value)) {
    let seen = rev(s);
    let was = get(s, f.consent)["height"].as_f64().unwrap();
    person(s, "node.set", json!({"ids": [f.consent], "props": {"characters": SENTENCE, "width": 328, "textAutoResize": "height"}}));
    person(s, "node.set", json!({"ids": [f.logo], "props": {"locked": true}}));
    // From what it saw: more room between, a longer sentence of its own, the logo to the middle.
    let plan = |at: u64, all: bool| {
        let mut steps = vec![
            json!({"command": "node.set", "params": {"ids": [f.screen], "props": {"layout": {"mode": "vertical", "gap": 24, "padding": [16, 16, 16, 16]}}}}),
        ];
        if all {
            steps.push(json!({"command": "node.set", "params": {"ids": [f.consent], "props": {"characters": "I agree to the terms."}}}));
            steps.push(json!({"command": "node.set", "params": {"ids": [f.logo], "props": {"width": 160}}}));
        }
        json!({"label": "More room", "ifRevision": at, "commands": steps})
    };
    let before = s.ds().unwrap().document_itself().clone();
    let e = agent(s, "command.batch", plan(seen, true)).unwrap_err();
    let told = conflict(&e);
    assert!(std::sync::Arc::ptr_eq(&before, s.ds().unwrap().document_itself()), "nothing was changed");
    assert_eq!((told["expected"].clone(), told["actual"].clone()), (json!(seen), json!(rev(s))));
    let l = layers(&told);
    assert!(named(&l, "Consent").1.contains(&"characters".to_string()), "{l:?}");
    assert_eq!(named(&l, "Logo").1, ["locked"]);
    assert!(l.iter().all(|(_, _, by)| by == "user"), "{l:?}");
    assert!(e.to_string().contains("Consent") && e.to_string().contains("doc.changes {since:"), "{e}");
    // It asks what the values are now: the same property it meant to write was written.
    let changes = agent(s, "doc.changes", json!({"since": seen, "others": true})).unwrap();
    let consent = changes["layers"].as_array().unwrap().iter().find(|l| l["name"] == "Consent").unwrap().clone();
    assert_eq!(consent["properties"]["characters"], json!({"before": "I agree.", "after": SENTENCE}));
    assert_eq!(consent["screen"], json!(f.screen));
    // Going ahead anyway with the new revision still can't move what the person locked, and the
    // whole batch goes back, the sentence too.
    let now = changes["revision"].as_u64().unwrap();
    let e = agent(s, "command.batch", plan(now, true)).unwrap_err();
    assert_eq!(
        (e.detail()["code"].clone(), e.detail()["node"].clone(), e.detail()["step"].clone()),
        (json!("locked"), json!(f.logo), json!(2)),
        "{e}"
    );
    assert_eq!((get(s, f.consent)["characters"].clone(), rev(s)), (json!(SENTENCE), now));
    // What is still valid: the room between. The sentence and the logo are as the person left
    // them, and what is below follows the taller sentence.
    agent(s, "command.batch", plan(now, false)).unwrap();
    assert_eq!(rev(s), now + 1);
    let (logo, consent, button) = (get(s, f.logo), get(s, f.consent), get(s, f.button));
    assert_eq!((&logo["locked"], &logo["width"], &logo["y"]), (&json!(true), &json!(80.0), &json!(16.0)));
    assert_eq!(consent["characters"], SENTENCE);
    let height = consent["height"].as_f64().unwrap();
    assert!(height > was, "the longer sentence takes more lines: {was} → {height}");
    assert_eq!(consent["y"], json!(16.0 + 32.0 + 24.0));
    assert_eq!(button["y"].as_f64().unwrap(), 16.0 + 32.0 + 24.0 + height + 24.0);
}

#[test]
fn a_stale_change_is_refused_and_what_still_holds_goes_in_around_the_persons_work() {
    let mut s = Session::new();
    let f = form(&mut s);
    race(&mut s, &f, |s, cmd, p| {
        ex(s, cmd, p);
    });
    // The person takes back their last step but one with the agent's step out of the way: undo is
    // theirs, the revision goes on and the agent is stale again.
    let seen = rev(&s);
    ex(&mut s, "edit.undo", json!({}));
    let e = agent(&mut s, "node.set", json!({"ids": [f.screen], "props": {"name": "Join"}, "ifRevision": seen})).unwrap_err();
    let told = conflict(&e);
    assert_eq!(told["since"][0]["label"], "Undo More room");
    assert_eq!(named(&layers(&told), "Sign up").1, ["layout"]);
}

/// The same with another file in front: the agent works on the tab it named.
#[test]
fn the_race_ends_the_same_on_a_tab_in_the_background() {
    let mut s = Session::new();
    let f = form(&mut s);
    let uid = s.ds().unwrap().uid;
    ex(&mut s, "file.new", json!({"name": "In front"}));
    let front = s.ds().unwrap().uid;
    assert_ne!(uid, front);
    let forward = s.bring_forward(&json!(uid)).unwrap();
    race(&mut s, &f, |s, cmd, p| {
        ex(s, cmd, p);
    });
    s.put_back(forward);
    assert_eq!(s.ds().unwrap().uid, front);
    assert_eq!(rev(&s), 1, "the file in front was left alone");
}

/// Saving gives the file a name and a place, not other contents: what the agent saw still holds.
/// The file opened again is another document, whose revisions start over.
#[test]
fn a_first_save_keeps_the_revision_and_a_reopened_file_starts_its_own() {
    let mut s = Session::new();
    let f = form(&mut s);
    let path = std::env::temp_dir().join(format!("figguremyui-race-{}.figcraft", std::process::id()));
    let path = path.to_str().unwrap().to_string();
    race(&mut s, &f, |s, cmd, p| {
        ex(s, cmd, p);
    });
    let seen = rev(&s);
    ex(&mut s, "file.saveAs", json!({"path": path}));
    let changes = agent(&mut s, "doc.changes", json!({"since": seen})).unwrap();
    assert_eq!((changes["known"].clone(), changes["layers"].clone()), (json!(true), json!([])), "{changes}");
    let old = s.ds().unwrap().uid;
    ex(&mut s, "file.close", json!({"force": true}));
    ex(&mut s, "file.open", json!({"path": path}));
    assert_ne!(s.ds().unwrap().uid, old, "another document as far as revisions go");
    assert!(rev(&s) < seen);
    // A revision from before is not one it has had: refused, not taken for a match.
    let e = agent(&mut s, "node.set", json!({"ids": [f.button], "props": {"name": "Next"}, "ifRevision": seen})).unwrap_err();
    assert!(conflict(&e)["layers"].as_array().unwrap().is_empty() && e.to_string().contains("not one this document has had"), "{e}");
    assert!(agent(&mut s, "doc.changes", json!({"since": seen})).is_err());
    // What the person did is in the file.
    assert_eq!((get(&mut s, f.consent)["characters"].clone(), get(&mut s, f.logo)["locked"].clone()), (json!(SENTENCE), json!(true)));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn an_agent_leaves_locked_layers_and_what_is_in_them_alone() {
    let mut s = Session::new();
    let f = form(&mut s);
    let inside = id(&ex(&mut s, "shape.rectangle", json!({"parent": f.button, "width": 10, "height": 10, "name": "Arrow"})));
    ex(&mut s, "node.set", json!({"ids": [f.button, f.logo], "props": {"locked": true}}));
    let before = s.doc().unwrap().clone();
    for (cmd, p, holder) in [
        ("node.set", json!({"ids": [f.logo], "props": {"opacity": 0.5}}), f.logo),
        ("edit.delete", json!({"ids": [f.logo]}), f.logo),
        ("node.set", json!({"ids": [inside], "props": {"name": "x"}}), f.button),
        ("shape.rectangle", json!({"parent": f.button, "width": 5, "height": 5}), f.button),
        ("edit.delete", json!({"ids": [f.screen]}), f.logo),
    ] {
        let e = agent(&mut s, cmd, p.clone()).unwrap_err();
        assert_eq!(e.detail()["code"], "locked", "{cmd} {p}: {e}");
        assert_eq!(e.detail()["node"], json!(holder), "{cmd} {p}: {e}");
        assert_eq!(*s.doc().unwrap(), before, "{cmd}");
    }
    // Around it is fine, also where that takes it along.
    agent(&mut s, "node.set", json!({"ids": [f.screen], "props": {"x": 40, "layout": {"mode": "vertical", "gap": 30, "padding": [20, 20, 20, 20]}}}))
        .unwrap();
    assert_eq!(get(&mut s, f.logo)["x"], json!(20.0));
    agent(&mut s, "node.set", json!({"ids": [f.consent], "props": {"characters": "OK"}})).unwrap();
    // Taken off in plain sight, a step of the history, when the person asked.
    let steps = json!([
        {"command": "node.set", "params": {"ids": [f.logo], "props": {"locked": false}}},
        {"command": "node.set", "params": {"ids": [f.logo], "props": {"width": 90}}},
        {"command": "node.set", "params": {"ids": [f.logo], "props": {"locked": true}}},
    ]);
    agent(&mut s, "command.batch", json!({"label": "Wider logo", "commands": steps})).unwrap();
    assert_eq!((get(&mut s, f.logo)["width"].clone(), get(&mut s, f.logo)["locked"].clone()), (json!(90.0), json!(true)));
    // The person isn't held to it: a lock keeps the canvas from picking a layer, no more.
    ex(&mut s, "node.set", json!({"ids": [f.logo], "props": {"opacity": 0.5}}));
}

#[test]
fn what_changed_is_said_in_pages_with_who_did_it() {
    let mut s = Session::new();
    let f = form(&mut s);
    let note = id(&ex(&mut s, "shape.rectangle", json!({"x": 900, "y": 50, "width": 9, "height": 9, "name": "Note"})));
    let seen = rev(&s);
    agent(&mut s, "node.set", json!({"ids": [f.button], "props": {"name": "Go"}})).unwrap();
    ex(&mut s, "node.set", json!({"ids": [f.consent], "props": {"opacity": 0.5}}));
    let made = id(&ex(&mut s, "shape.ellipse", json!({"x": 900, "y": 0, "width": 9, "height": 9, "name": "Dot"})));
    ex(&mut s, "edit.delete", json!({"ids": [note]}));
    ex(&mut s, "design.brief.set", json!({"job": "Join"}));
    let all = agent(&mut s, "doc.changes", json!({"since": seen})).unwrap();
    let l = layers(&all);
    assert_eq!(named(&l, "Go").1, ["name"]);
    assert_eq!((named(&l, "Go").2.as_str(), named(&l, "Dot").2.as_str()), ("Claude (agent)", "user"));
    let kind = |name: &str| all["layers"].as_array().unwrap().iter().find(|l| l["name"] == name).unwrap()["change"].clone();
    assert_eq!((kind("Dot"), kind("Note")), (json!("added"), json!("removed")));
    assert!(all["file"].as_array().unwrap().contains(&json!("design.brief")), "{all}");
    assert_eq!(all["changes"].as_array().unwrap().len(), 5);
    let total = all["total"].as_u64().unwrap();
    // One at a time, the same layers.
    let mut paged = Vec::new();
    let mut offset = json!(0);
    while !offset.is_null() {
        let page = agent(&mut s, "doc.changes", json!({"since": seen, "limit": 1, "offset": offset})).unwrap();
        assert_eq!(page["total"], json!(total));
        paged.extend(layers(&page));
        offset = page["nextOffset"].clone();
    }
    assert_eq!(paged, l);
    let theirs = layers(&agent(&mut s, "doc.changes", json!({"since": seen, "others": true})).unwrap());
    assert!(!theirs.iter().any(|(n, _, _)| n == "Go"), "{theirs:?}");
    // Changed and changed back is no difference.
    let seen = rev(&s);
    ex(&mut s, "node.set", json!({"ids": [made], "props": {"x": 5}}));
    ex(&mut s, "edit.undo", json!({}));
    let same = agent(&mut s, "doc.changes", json!({"since": seen})).unwrap();
    assert_eq!((same["total"].clone(), same["changes"].as_array().unwrap().len()), (json!(0), 2));
    // Longer ago than is remembered: said, not made up.
    for x in 0..210 {
        ex(&mut s, "node.set", json!({"ids": [made], "props": {"x": x}}));
    }
    let gone = agent(&mut s, "doc.changes", json!({"since": seen})).unwrap();
    assert_eq!((gone["known"].clone(), gone.get("layers")), (json!(false), None));
    for junk in [json!({}), json!({"since": -1}), json!({"since": 1, "limit": "a"}), json!({"since": 1, "others": 1}), json!({"since": 999_999})] {
        assert!(s.execute("doc.changes", &junk).is_err(), "{junk}");
    }
}

/// A batch that fails half-way leaves the file, its history and its revision as they were; what
/// it wrote outside the file is not taken back, and isn't claimed to be.
#[test]
fn a_batch_that_fails_half_way_leaves_the_file_as_it_was() {
    let mut s = Session::new();
    let f = form(&mut s);
    let (before, at, steps) = (s.doc().unwrap().clone(), rev(&s), s.undo_depth());
    let e = agent(
        &mut s,
        "command.batch",
        json!({"commands": [
            {"command": "node.set", "params": {"ids": [f.consent], "props": {"characters": "Half"}}},
            {"command": "design.assumption.add", "params": {"text": "Half"}},
            {"command": "node.set", "params": {"ids": [999_999], "props": {"name": "x"}}},
            {"command": "node.set", "params": {"ids": [f.button], "props": {"name": "never"}}},
        ]}),
    )
    .unwrap_err();
    assert_eq!(e.detail()["step"], json!(2), "{e}");
    assert_eq!((s.doc().unwrap() == &before, rev(&s), s.undo_depth()), (true, at, steps));
    assert_eq!(agent(&mut s, "doc.changes", json!({"since": at})).unwrap()["total"], json!(0));
}
