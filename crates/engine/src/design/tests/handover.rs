//! `design.evidence.*` and `design.handover.*`: a claim lives as long as what it is about stays
//! as it was, each kind of evidence is told apart, and the hand-off says what the prototype
//! stands in for.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use super::{agent_err, as_agent, err, ex, frame, label, nid, rect, reopened, strings};
use crate::Session;

/// Two screens, a shared button on the first that leads to the second, a colour variable the
/// button's plate takes, and a scenario over the button; a third screen has nothing to do with it.
struct Small {
    s: Session,
    first: NodeId,
    second: NodeId,
    third: NodeId,
    main: NodeId,
    plate: NodeId,
    button: NodeId,
    colour: String,
}

fn small() -> Small {
    let mut s = Session::new();
    let first = frame(&mut s, "Đăng nhập", 0.0, 320.0, 480.0);
    let second = frame(&mut s, "Trang chủ", 400.0, 320.0, 480.0);
    let third = frame(&mut s, "Trợ giúp", 800.0, 320.0, 480.0);
    let master = frame(&mut s, "Button", 1300.0, 200.0, 48.0);
    let plate = rect(&mut s, master, [0.0, 0.0, 200.0, 48.0], json!({"name": "Plate", "fill": "#0B6E8A"}));
    label(&mut s, master, "Tiếp tục", [20.0, 12.0], json!({"name": "Label"}));
    let main = nid(&ex(&mut s, "component.create", json!({"ids": [master]})));
    ex(&mut s, "variable.createCollection", json!({"name": "Tokens"}));
    let v = ex(&mut s, "variable.create", json!({"collection": "Tokens", "name": "brand/action", "type": "color", "value": "#0B6E8A"}));
    let colour = v["id"].as_str().unwrap().to_string();
    ex(&mut s, "variable.bind", json!({"ids": [plate], "field": "fills/0/color", "variable": colour}));
    let button = nid(&ex(&mut s, "instance.create", json!({"component": main, "parent": first, "x": 20, "y": 400})));
    ex(&mut s, "proto.interaction.add", json!({"id": button, "dest": second}));
    ex(
        &mut s,
        "proto.scenario.add",
        json!({"name": "Vào được", "purpose": "Người dùng cũ vào thẳng trang chủ", "start": first, "steps": [{"click": button, "expect": {"screen": second}}]}),
    );
    Small { s, first, second, third, main, plate, button, colour }
}

fn stale(s: &mut Session, id: &str) -> bool {
    let r = ex(s, "design.evidence.list", json!({}));
    let list = r["evidence"].as_array().unwrap();
    list.iter().find(|e| e["id"] == id).unwrap_or_else(|| panic!("no {id}: {r}"))["stale"].as_bool().unwrap()
}

fn set(s: &mut Session, id: NodeId, props: Value) {
    ex(s, "node.set", json!({"id": id, "props": props}));
}

/// What was recorded holds until something it depends on changes, however far away that is, and
/// not because of something it doesn't depend on.
#[test]
fn a_result_is_out_of_date_when_what_it_depends_on_changes_and_only_then() {
    let Small { mut s, first, second, third, main: _, plate, button, colour } = small();
    let r = ex(&mut s, "design.evidence.simulate", json!({}));
    let e = &r["evidence"][0];
    assert_eq!(
        (&e["id"], &e["kind"], &e["passed"], &e["stale"], &e["source"]),
        (&json!("E1"), &json!("simulated"), &json!(true), &json!(false), &json!("simulator")),
        "{r}"
    );
    assert_eq!(e["nodes"], json!([first, second]), "the screens it showed: {r}");
    assert!(e.get("basis").is_none(), "a digest says nothing to a reader: {r}");

    // Nothing it rests on.
    set(&mut s, third, json!({"fill": "#FFEEDD"}));
    set(&mut s, first, json!({"x": 40, "y": -120}));
    set(&mut s, first, json!({"name": "Đăng nhập lại"}));
    ex(&mut s, "design.brief.set", json!({"job": "Vào nhanh"}));
    assert!(!stale(&mut s, "E1"), "another screen, where it stands, a label and the brief are no reason");

    // Each of these is, and undoing it takes the reason away again.
    let changes: [(&str, &str, Value); 5] = [
        ("a layer on a screen", "node.set", json!({"id": second, "props": {"fill": "#101820"}})),
        ("the shared component", "node.set", json!({"id": plate, "props": {"cornerRadius": 9}})),
        ("a variable it takes its colour from", "variable.set", json!({"variable": colour, "value": "#B3261E"})),
        ("what a tap does", "proto.interaction.add", json!({"id": button, "trigger": {"type": "mouseEnter"}, "dest": second})),
        ("the scenario's own steps", "proto.scenario.step.add", json!({"id": "S1", "step": {"type": "wait"}})),
    ];
    for (what, cmd, p) in changes {
        ex(&mut s, cmd, p);
        assert!(stale(&mut s, "E1"), "{what}");
        ex(&mut s, "edit.undo", json!({}));
        assert!(!stale(&mut s, "E1"), "{what}, undone");
    }

    set(&mut s, plate, json!({"cornerRadius": 9}));
    let r = ex(&mut s, "design.evidence.list", json!({"stale": true}));
    assert_eq!((r["evidence"].as_array().unwrap().len(), &r["counts"]["stale"]), (1, &json!(1)), "{r}");
    let r = ex(&mut s, "design.evidence.simulate", json!({"scenarios": ["S1"]}));
    assert_eq!((&r["evidence"][0]["id"], &r["evidence"][0]["stale"]), (&json!("E1"), &json!(false)), "run again, in place of the old one: {r}");
    ex(&mut s, "proto.scenario.remove", json!({"id": "S1"}));
    let r = ex(&mut s, "design.evidence.list", json!({}));
    assert_eq!((&r["evidence"][0]["stale"], &r["evidence"][0]["why"]), (&json!(true), &json!("scenario S1 is gone")), "{r}");
}

/// A failure is kept as one, and is not a reason for the record to be left out.
#[test]
fn a_scenario_that_fails_is_recorded_as_failing() {
    let Small { mut s, first, third, .. } = small();
    ex(&mut s, "proto.scenario.add", json!({"name": "Tới trợ giúp", "start": first, "steps": [{"type": "wait"}], "expect": {"screen": third}}));
    let r = ex(&mut s, "design.evidence.simulate", json!({}));
    assert_eq!((&r["passed"], &r["failed"]), (&json!(1), &json!(1)), "{r}");
    let failed = &r["evidence"][1];
    assert!(failed["passed"] == json!(false) && !failed["result"].as_str().unwrap().is_empty(), "and why: {r}");
}

/// An agent can say what it looked at, and pass on what a person saw in that person's name; it
/// can't have played the prototype or watched anyone, nor write down what the simulator says.
#[test]
fn an_agent_does_not_vouch_for_what_only_a_person_can_have_seen() {
    let Small { mut s, first, .. } = small();
    for kind in ["player", "human"] {
        let e = agent_err(&mut s, "design.evidence.add", json!({"kind": kind, "claim": "Dễ bấm", "passed": true, "nodes": [first]}));
        assert!(e.contains("`source` is needed") && e.contains("AI agent"), "{kind}: {e}");
    }
    assert!(
        agent_err(&mut s, "design.evidence.add", json!({"kind": "simulated", "claim": "x", "passed": true, "nodes": [first]}))
            .contains("design.evidence.simulate")
    );
    assert!(err(&mut s, "design.evidence.add", json!({"kind": "rendered", "claim": "x", "passed": true})).contains("what was looked at"));
    assert!(err(&mut s, "design.evidence.add", json!({"kind": "rendered", "claim": "x", "nodes": [first]})).contains("`passed` is needed"));

    let looked =
        as_agent(&mut s, "design.evidence.add", json!({"kind": "rendered", "claim": "Nút nằm trong màn hình", "passed": true, "nodes": [first]}));
    assert!(looked["evidence"].get("recordedBy").is_none() && looked["evidence"]["source"] != json!("user"), "{looked}");
    let told = as_agent(
        &mut s,
        "design.evidence.add",
        json!({"kind": "human", "claim": "Tìm được nút", "passed": false, "result": "Tìm mất 20 giây", "source": "Người thử số 1", "nodes": [first]}),
    );
    assert_eq!((&told["evidence"]["source"], &told["evidence"]["recordedBy"]), (&json!("Người thử số 1"), &looked["evidence"]["source"]), "{told}");

    let mine = ex(&mut s, "design.evidence.add", json!({"kind": "player", "claim": "Bấm thử trên máy", "passed": true, "scenario": "S1"}));
    assert_eq!(
        (&mine["evidence"]["source"], mine["evidence"]["nodes"].as_array().unwrap().len()),
        (&json!("user"), 2),
        "a scenario brings its screens: {mine}"
    );
    let e = agent_err(&mut s, "design.evidence.remove", json!({"id": mine["evidence"]["id"]}));
    assert!(e.contains("removes only what it recorded"), "{e}");
    as_agent(&mut s, "design.evidence.remove", json!({"id": told["evidence"]["id"]}));
    let c = ex(&mut s, "design.evidence.list", json!({}));
    assert_eq!(c["counts"], json!({"simulated": 0, "rendered": 1, "player": 1, "human": 0, "stale": 0, "failed": 0}));
}

/// Saved and opened again nothing has become out of date, and the hand-off reads the same.
#[test]
fn the_hand_off_survives_a_save_and_a_reopen() {
    let Small { mut s, first, second, .. } = small();
    ex(&mut s, "design.evidence.simulate", json!({}));
    ex(&mut s, "design.evidence.add", json!({"kind": "rendered", "claim": "Đọc được", "passed": true, "nodes": [first, second]}));
    let kept = ex(&mut s, "design.handover.keep", json!({"note": "Bản đầu"}));
    assert_eq!((&kept["version"]["id"], &kept["version"]["screens"], &kept["changed"]), (&json!("H1"), &json!(3), &json!([])), "{kept}");
    let before = ex(&mut s, "design.handover.get", json!({}));
    assert_eq!(before["latest"]["unchanged"], json!(true), "{before}");

    let doc = reopened(&s);
    let mut again = Session::with_document(doc);
    let mut after = ex(&mut again, "design.handover.get", json!({}));
    after["file"] = before["file"].clone();
    assert_eq!(after, before);

    set(&mut s, second, json!({"fill": "#101820"}));
    let r = ex(&mut s, "design.handover.get", json!({"sections": ["screens", "evidence", "history"]}));
    let changed: Vec<&Value> = r["screens"].as_array().unwrap().iter().filter(|x| x.get("changed").is_some()).collect();
    assert_eq!((changed.len(), &changed[0]["id"], &r["latest"]["unchanged"]), (1, &json!(second), &json!(false)), "{r}");
    assert_eq!(r["evidence"]["counts"]["stale"], json!(2), "both looked at that screen: {r}");
    assert!(r.get("task").is_none() && r.get("scenarios").is_none(), "only what was asked: {r}");
    let kept = ex(&mut s, "design.handover.keep", json!({"note": "Trang chủ nền tối"}));
    assert_eq!(kept["changed"], json!([{"id": second, "name": "Trang chủ", "change": "changed"}]));
}

/// The parts of the file a hand-off points to are the same after a save and a reopen: what an
/// instance is of and what it says of its own, the variable a colour comes from, a link out of
/// the prototype, the scenarios' ids and the decisions with who made them and what they replaced.
#[test]
fn what_the_hand_off_points_to_survives_a_save_and_a_reopen() {
    let Small { mut s, first, second, main, plate, button, colour, .. } = small();
    let own = s.doc().unwrap().subtree(button).into_iter().find(|id| s.doc().unwrap().node(*id).is_some_and(|n| n.name == "Label")).unwrap();
    set(&mut s, own, json!({"characters": "Vào nhà"}));
    let help = label(&mut s, second, "Điều khoản", [20.0, 440.0], json!({"name": "Terms"}));
    ex(&mut s, "proto.interaction.add", json!({"id": help, "action": {"type": "openUrl", "url": "https://example.org/terms"}}));
    as_agent(&mut s, "design.decision.add", json!({"title": "Một nút", "rationale": "Một việc trên mỗi màn hình", "links": [first]}));
    ex(&mut s, "design.decision.accept", json!({"id": "D1"}));
    ex(
        &mut s,
        "design.decision.add",
        json!({"title": "Hai nút", "rationale": "Thêm lối cho người mới", "rejected": "D1: người mới bị kẹt", "links": [first]}),
    );
    ex(&mut s, "design.evidence.simulate", json!({}));
    ex(&mut s, "design.handover.keep", json!({"note": "Bản đầu"}));

    let mut again = Session::with_document(reopened(&s));
    let (was, is) = (s.doc().unwrap(), again.doc().unwrap());
    assert_eq!(is.design, was.design, "scenarios, decisions, evidence and versions, ids and authors");
    let of = |d: &figcraft_doc::Document| serde_json::to_value(d.node(button).unwrap()).unwrap();
    assert_eq!(of(is), of(was), "the instance and its own words");
    assert_eq!(is.node(plate).unwrap().bound, was.node(plate).unwrap().bound);
    assert!(is.node(plate).unwrap().bound.values().any(|v| *v == colour));
    assert_eq!((is.design.decisions.len(), is.design.scenarios[0].id.as_str()), (2, "S1"));

    let r = ex(&mut again, "design.handover.get", json!({}));
    let login = &r["screens"][0];
    assert_eq!((&login["copy"][0]["text"], &login["components"][0]["id"]), (&json!("Vào nhà"), &json!(main)), "{login}");
    assert_eq!(r["screens"][1]["actions"][0]["url"], json!("https://example.org/terms"), "{r}");
    let decisions = r["history"]["decisions"].as_array().unwrap();
    assert_eq!((decisions.len(), &decisions[1]["title"], &decisions[1]["status"]), (2, &json!("Một nút"), &json!("accepted")), "{}", r["history"]);
    // It still behaves: the shared component changes the instance and not what it says itself.
    let words = ex(&mut again, "proto.scenario.run", json!({}));
    assert_eq!(words["passed"], json!(true), "{words}");
    ex(&mut again, "node.set", json!({"id": plate, "props": {"cornerRadius": 9}}));
    assert_eq!(again.doc().unwrap().node(own).and_then(|n| n.kind.text()).map(|t| t.characters.as_str()), Some("Vào nhà"));
    assert!(stale(&mut again, "E1"), "and what was seen before the change is out of date");
}

/// What stands in for typing, waiting and remembering is named as such; each screen says how it
/// is laid out, what it says, does and rests on.
#[test]
fn the_hand_off_tells_the_prototype_from_the_product() {
    let Small { mut s, first, second, third, main, button, .. } = small();
    ex(&mut s, "variable.create", json!({"collection": "Tokens", "name": "form/email", "type": "string", "value": ""}));
    ex(&mut s, "proto.interaction.add", json!({"id": third, "trigger": {"type": "afterDelay", "ms": 1200}, "dest": second}));
    ex(
        &mut s,
        "proto.scenario.add",
        json!({"name": "Gõ email", "start": first, "steps": [{"type": "setVariable", "variable": "Tokens/form/email", "value": "a@b.c"}]}),
    );
    ex(&mut s, "design.evidence.simulate", json!({"scenarios": ["S1"]}));
    let r = ex(&mut s, "design.handover.get", json!({}));
    let kinds: Vec<&str> = r["prototypeOnly"].as_array().unwrap().iter().map(|x| x["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["input", "timer", "server"], "{r}");
    assert_eq!((&r["prototypeOnly"][0]["variables"], &r["prototypeOnly"][0]["scenarios"]), (&json!(["Tokens/form/email"]), &json!(["S2"])), "{r}");
    assert_eq!((&r["prototypeOnly"][1]["nodes"][0]["node"], &r["prototypeOnly"][1]["nodes"][0]["ms"]), (&json!(third), &json!(1200)), "{r}");
    let login = &r["screens"][0];
    assert_eq!(
        (&login["id"], &login["components"][0]["id"], &login["actions"][0]["from"], &login["actions"][0]["to"]),
        (&json!(first), &json!(main), &json!(button), &json!(second)),
        "{login}"
    );
    assert_eq!((&login["copy"][0]["text"], strings(&login["evidence"])), (&json!("Tiếp tục"), vec!["E1".to_string()]), "{login}");
    assert_eq!(r["scenarios"][0]["simulated"], json!(true));
    let brand = &r["tokens"]["collections"][0]["variables"][0];
    assert_eq!((&brand["name"], brand["uses"].as_u64().unwrap() > 0), (&json!("brand/action"), true), "{}", r["tokens"]);

    let page = ex(&mut s, "design.handover.get", json!({"sections": ["screens"], "limit": 2}));
    assert_eq!((page["screens"].as_array().unwrap().len(), &page["nextOffset"], &page["totalScreens"]), (2, &json!(2), &json!(3)), "{page}");
    let rest = ex(&mut s, "design.handover.get", json!({"sections": ["screens"], "limit": 2, "offset": 2}));
    assert_eq!((rest["screens"].as_array().unwrap().len(), rest.get("nextOffset")), (1, None), "{rest}");
    assert!(err(&mut s, "design.handover.get", json!({"sections": ["screnes"]})).contains("no section `screnes`"));
}

/// The document to read says what isn't known, and a layer's words stay words.
#[test]
fn the_document_says_what_nobody_has_seen_and_reads_no_markup_from_the_file() {
    let Small { mut s, first, second, .. } = small();
    label(&mut s, first, "# Heading\n[x](http://e.example) <b>", [10.0, 10.0], json!({"name": "`Odd` *name*"}));
    ex(&mut s, "design.evidence.simulate", json!({}));
    let read = |s: &mut Session| ex(s, "design.handover.get", json!({"format": "markdown"}))["markdown"].as_str().unwrap().to_string();
    let md = read(&mut s);
    assert!(md.contains("Not known: no person was watched using it.") && md.contains("Not known: nobody recorded playing it."), "{md}");
    assert!(md.contains("simulated (state rules, nobody looked), by simulator") && md.contains(". held."), "{md}");
    assert!(md.contains("\\# Heading \\[x\\](http://e.example) \\<b\\>") && !md.contains("[x](http"), "{md}");
    assert!(md.contains("## Only in the prototype") && md.contains("## Limits"), "{md}");
    set(&mut s, second, json!({"fill": "#101820"}));
    assert!(read(&mut s).contains("out of date: what it is about has changed since"), "{md}");
}
