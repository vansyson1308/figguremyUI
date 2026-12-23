//! The short answers an agent (or a person) works from: what is here to reuse, what waits for a
//! person, how to see a finding again with as little as it takes, whether an action can be
//! reached. On a small sign-up made here; nothing in the commands knows its names.

use super::*;

struct Signup {
    home: NodeId,
    form: NodeId,
    consent: NodeId,
    open: NodeId,
    agree: NodeId,
    send: NodeId,
    done: NodeId,
}

/// Home → form; the form's "Terms" opens the consent dialog, whose "Agree" closes it; "Send" goes
/// to the last screen.
fn signup(s: &mut Session) -> Signup {
    let home = frame(s, "Home", 0.0, 320.0, 480.0);
    let form = frame(s, "Form", 400.0, 320.0, 480.0);
    let consent = frame(s, "Consent", 800.0, 280.0, 160.0);
    let done = frame(s, "Done", 1200.0, 320.0, 480.0);
    let grey = json!({"fill": "#444444"});
    let open_form = rect(s, home, [20.0, 400.0, 280.0, 48.0], grey.clone());
    let open = rect(s, form, [20.0, 300.0, 280.0, 48.0], grey.clone());
    let send = rect(s, form, [20.0, 400.0, 280.0, 48.0], grey.clone());
    let agree = rect(s, consent, [20.0, 90.0, 240.0, 48.0], grey);
    let on = |s: &mut Session, id: NodeId, action: Value| {
        ex(s, "proto.interaction.add", json!({"id": id, "trigger": {"type": "onClick"}, "action": action}));
    };
    on(s, open_form, json!({"type": "navigate", "dest": form}));
    on(s, open, json!({"type": "openOverlay", "dest": consent}));
    on(s, agree, json!({"type": "closeOverlay"}));
    on(s, send, json!({"type": "navigate", "dest": done}));
    ex(s, "proto.flow.add", json!({"start": home}));
    Signup { home, form, consent, open, agree, send, done }
}

/// Run a `{command, params}` an answer gave, as it is.
fn follow(s: &mut Session, call: &Value) -> Value {
    ex(s, call["command"].as_str().unwrap_or_else(|| panic!("no call: {call}")), call["params"].clone())
}

#[test]
fn reach_finds_the_shortest_walk_and_the_walk_works() {
    let mut s = Session::new();
    let d = signup(&mut s);
    let before = s.doc().unwrap().clone();
    let r = ex(&mut s, "proto.reach", json!({"target": d.agree}));
    assert_eq!((r["reached"].clone(), r["stepsTaken"].clone(), r["start"].clone()), (json!(true), json!(2), json!(d.home)), "{r}");
    assert_eq!(r["hit"]["verdict"], "verified");
    let played = ex(&mut s, "proto.simulate", json!({"start": r["start"], "steps": r["steps"]}));
    assert_eq!((played["passed"].clone(), played["state"]["overlays"][0]["id"].clone()), (json!(true), json!(d.consent)), "{played}");
    assert_eq!(*s.doc().unwrap(), before, "asking changes nothing");
    // Where a person is already: no steps. A start is the caller's to choose.
    let here = ex(&mut s, "proto.reach", json!({"target": d.send, "start": d.form}));
    assert_eq!((here["reached"].clone(), here["stepsTaken"].clone()), (json!(true), json!(0)));
}

#[test]
fn a_covered_or_unwired_action_is_not_reached_and_it_says_why() {
    let mut s = Session::new();
    let d = signup(&mut s);
    // A banner that takes clicks lies over the button: the interaction is there, no pointer is.
    let banner = rect(&mut s, d.form, [0.0, 380.0, 320.0, 100.0], json!({"name": "Banner"}));
    ex(&mut s, "proto.interaction.add", json!({"id": banner, "trigger": {"type": "onClick"}, "action": {"type": "openOverlay", "dest": d.consent}}));
    let r = ex(&mut s, "proto.reach", json!({"target": d.send}));
    assert_eq!(
        (r["reached"].clone(), r["hit"]["verdict"].clone(), r["looked"]["everything"].clone()),
        (json!(false), json!("contradicted"), json!(true)),
        "{r}"
    );
    assert_eq!(r["hit"]["blockers"][0]["id"], json!(banner), "{r}");
    assert_eq!(r["stepsTaken"], 1, "the nearest state is the form: {r}");
    assert!(r["why"].as_str().unwrap().contains("in the way"));
    // A walk doesn't go through what a pointer can't press either.
    let last = rect(&mut s, d.done, [20.0, 400.0, 280.0, 48.0], json!({}));
    ex(&mut s, "proto.interaction.add", json!({"id": last, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": d.home}}));
    let r = ex(&mut s, "proto.reach", json!({"target": last}));
    assert_eq!(r["reached"], json!(false), "{r}");
    assert!(r["looked"]["movesOutOfReach"].as_u64().unwrap() > 0, "{r}");
    // Out of the way again, the same question gets the walk.
    ex(&mut s, "node.set", json!({"ids": [banner], "props": {"y": 0, "height": 40}}));
    assert_eq!(ex(&mut s, "proto.reach", json!({"target": last}))["stepsTaken"], 2);
    // Cut short is said, and isn't "everything".
    let r = ex(&mut s, "proto.reach", json!({"target": last, "maxSteps": 1}));
    assert_eq!((r["reached"].clone(), r["looked"]["everything"].clone()), (json!(false), json!(false)), "{r}");
    // Nothing reacts to it at all.
    let bare = rect(&mut s, d.home, [0.0, 0.0, 10.0, 10.0], json!({}));
    let r = ex(&mut s, "proto.reach", json!({"target": bare}));
    assert_eq!((r["reached"].clone(), r["hit"]["reason"].clone()), (json!(false), json!("noReaction")), "{r}");
}

/// A button pinned to the right edge of a wide screen is off a narrow one: the same question at
/// another width, on a copy.
#[test]
fn reach_is_asked_at_a_width_and_with_texts_on_a_copy() {
    let mut s = Session::new();
    let f = frame(&mut s, "Wide", 0.0, 900.0, 600.0);
    let right = rect(&mut s, f, [780.0, 20.0, 100.0, 44.0], json!({}));
    let next = frame(&mut s, "Next", 1000.0, 900.0, 600.0);
    ex(&mut s, "proto.interaction.add", json!({"id": right, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": next}}));
    let before = s.doc().unwrap().clone();
    assert_eq!(ex(&mut s, "proto.reach", json!({"target": right}))["reached"], json!(true));
    let narrow = ex(&mut s, "proto.reach", json!({"target": right, "as": {"width": 360}}));
    assert_eq!((narrow["reached"].clone(), narrow["hit"]["reason"].clone()), (json!(false), json!("offScreen")), "{narrow}");
    ex(&mut s, "node.set", json!({"ids": [right], "props": {"constraints": {"horizontal": "right", "vertical": "top"}}}));
    let r = ex(&mut s, "proto.reach", json!({"target": right, "as": {"width": 360, "text": "long"}}));
    assert_eq!(r["reached"], json!(true), "pinned to the edge it comes along: {r}");
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(*s.doc().unwrap(), before);
    for junk in [
        json!({}),
        json!({"target": 999}),
        json!({"target": right, "maxSteps": 99}),
        json!({"target": right, "as": 3}),
        json!({"target": right, "gesture": "stare"}),
    ] {
        assert!(s.execute("proto.reach", &junk).is_err(), "{junk}");
    }
}

#[test]
fn a_failing_scenario_is_reproduced_in_the_fewest_steps() {
    let mut s = Session::new();
    let d = signup(&mut s);
    let first = s.doc().unwrap().node(d.home).unwrap().children[0];
    // Opens the terms, agrees, opens them again, agrees, sends, and expects to be on Home.
    let steps = json!([
        {"click": first}, {"click": d.open}, {"click": d.agree}, {"click": d.open}, {"click": d.agree},
        {"click": d.send, "expect": {"screen": d.home}},
    ]);
    ex(&mut s, "proto.scenario.add", json!({"name": "Send", "start": d.home, "steps": steps}));
    ex(&mut s, "design.stage.set", json!({"stage": "ready"}));
    ex(&mut s, "design.check.record", json!({"rules": ["scenario.fails"]}));
    let f = ex(&mut s, "design.finding.list", json!({}))["findings"][0].clone();
    let before = s.doc().unwrap().clone();
    let r = ex(&mut s, "design.finding.reproduce", json!({"id": f["id"]}));
    assert_eq!(*s.doc().unwrap(), before);
    assert_eq!((r["stillThere"].clone(), r["finding"]["subject"].clone()), (json!(true), f["subject"].clone()), "{r}");
    // One click is enough, from the form.
    assert_eq!(
        (r["walk"]["start"].clone(), r["walk"]["steps"].as_array().unwrap().len(), r["walk"]["stepsLeftOut"].clone()),
        (json!(d.form), 1, json!(5)),
        "{r}"
    );
    let played = follow(&mut s, &r["run"]);
    assert_eq!((played["passed"].clone(), played["failedStep"].clone()), (json!(false), json!(0)), "{played}");
    assert_eq!(played["steps"][0]["failures"], r["walk"]["says"], "the same thing goes wrong");
    let picture = follow(&mut s, &r["picture"]);
    assert_eq!(picture["state"]["screen"], json!(d.form));
    // Mended: the finding is gone, and the answer says so instead of making up a walk.
    let scenario = json!({"id": "S1", "steps": [{"click": first}, {"click": d.send, "expect": {"screen": d.done}}]});
    ex(&mut s, "proto.scenario.set", scenario);
    let r = ex(&mut s, "design.finding.reproduce", json!({"id": f["id"]}));
    assert_eq!((r["stillThere"].clone(), r.get("walk")), (json!(false), None), "{r}");
}

#[test]
fn a_covered_step_and_a_measured_layer_are_reproduced_alone() {
    let mut s = Session::new();
    let d = signup(&mut s);
    let first = s.doc().unwrap().node(d.home).unwrap().children[0];
    let banner = rect(&mut s, d.form, [0.0, 380.0, 320.0, 100.0], json!({}));
    ex(&mut s, "proto.interaction.add", json!({"id": banner, "trigger": {"type": "onClick"}, "action": {"type": "openOverlay", "dest": d.consent}}));
    ex(
        &mut s,
        "proto.scenario.add",
        json!({"name": "Send", "start": d.home, "steps": [{"click": first}, {"click": d.open}, {"click": d.agree}, {"click": d.send}]}),
    );
    let found = ex(&mut s, "design.check", json!({"rules": ["scenario.blocked"]}))["findings"][0].clone();
    let r = ex(&mut s, "design.finding.reproduce", json!({"rule": found["rule"], "nodes": found["nodes"]}));
    assert_eq!((r["stillThere"].clone(), r["walk"]["stepsLeftOut"].clone()), (json!(true), json!(3)), "{r}");
    let hit = follow(&mut s, &r["run"]);
    assert_eq!((hit["verdict"].clone(), hit["blockers"][0]["id"].clone()), (json!("contradicted"), json!(banner)), "{hit}");
    follow(&mut s, &r["picture"]);
    // A rule about a layer: the rule on that layer, and a picture cut round it.
    let small = rect(&mut s, d.home, [10.0, 10.0, 12.0, 12.0], json!({}));
    ex(&mut s, "proto.interaction.add", json!({"id": small, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": d.form}}));
    ex(&mut s, "design.stage.set", json!({"stage": "converging"}));
    let found = ex(&mut s, "design.check", json!({"scope": [d.home]}));
    let target = found["findings"].as_array().unwrap().iter().find(|f| f["nodes"] == json!([small])).unwrap_or_else(|| panic!("{found}")).clone();
    let r = ex(&mut s, "design.finding.reproduce", json!({"rule": target["rule"], "nodes": target["nodes"]}));
    let again = follow(&mut s, &r["measure"]);
    assert_eq!((again["findings"].as_array().unwrap().len(), again["findings"][0]["evidence"].clone()), (1, target["evidence"].clone()), "{again}");
    let picture = follow(&mut s, &r["picture"]);
    assert!(picture["width"].as_f64().unwrap() < 200.0, "cut round the layer: {}", picture["width"]);
    for junk in [json!({}), json!({"id": "F9"}), json!({"rule": "x"}), json!({"rule": "x", "nodes": "1"}), json!({"rule": "x", "nodes": [777]})] {
        assert!(s.execute("design.finding.reproduce", &junk).is_err(), "{junk}");
    }
    let r = ex(&mut s, "design.finding.reproduce", json!({"rule": "my own view", "nodes": [small]}));
    assert_eq!(r["stillThere"], Value::Null, "no rule, no verdict: {r}");
}

#[test]
fn what_is_here_to_reuse_is_listed_most_used_first_in_pages() {
    let mut s = Session::new();
    let home = frame(&mut s, "Home", 0.0, 320.0, 480.0);
    let mut variants = Vec::new();
    for (i, name) in ["State=Default", "State=Pressed"].iter().enumerate() {
        let f = frame(&mut s, name, 500.0 + 200.0 * i as f64, 100.0, 40.0);
        variants.push(nid(&ex(&mut s, "component.create", json!({"ids": [f]}))));
    }
    let set = nid(&ex(&mut s, "component.combineVariants", json!({"ids": variants})));
    let lone = frame(&mut s, "Card", 1200.0, 100.0, 40.0);
    let lone = nid(&ex(&mut s, "component.create", json!({"ids": [lone]})));
    for main in [variants[0], variants[1]] {
        ex(&mut s, "instance.create", json!({"component": main, "parent": home}));
    }
    ex(&mut s, "variable.createCollection", json!({"name": "Colour", "modes": ["Light", "Dark"]}));
    ex(&mut s, "variable.create", json!({"collection": "Colour", "name": "ink", "type": "color", "value": "#111111"}));
    let all = ex(&mut s, "design.reusable", json!({}));
    assert_eq!(all["counts"], json!({"component": 2, "style": 0, "variable": 1}), "{all}");
    let first = &all["items"][0];
    assert_eq!((first["id"].clone(), first["uses"].clone()), (json!(set), json!(2)), "the set, with both its variants' instances: {all}");
    assert_eq!(first["variants"], json!({"State": ["Default", "Pressed"]}));
    assert_eq!(all["items"][1]["id"], json!(lone));
    assert_eq!((all["items"][2]["name"].clone(), all["items"][2]["modes"].clone()), (json!("Colour/ink"), json!(2)), "{all}");
    let page = ex(&mut s, "design.reusable", json!({"limit": 2}));
    assert_eq!((page["items"].as_array().unwrap().len(), page["nextOffset"].clone()), (2, json!(2)));
    let last = ex(&mut s, "design.reusable", json!({"limit": 2, "offset": 2}));
    assert_eq!((last["items"].as_array().unwrap().len(), last.get("nextOffset")), (1, None));
    let some = ex(&mut s, "design.reusable", json!({"kind": "component", "query": "CARD"}));
    assert_eq!((some["total"].clone(), some["items"][0]["id"].clone()), (json!(1), json!(lone)));
    for junk in [json!({"kind": "font"}), json!({"limit": "x"}), json!({"query": 3})] {
        assert!(s.execute("design.reusable", &junk).is_err(), "{junk}");
    }
}

#[test]
fn what_waits_for_a_person_is_one_list_and_each_entry_is_settled_as_it_says() {
    let mut s = Session::new();
    let d = signup(&mut s);
    as_agent(&mut s, "design.assumption.add", json!({"text": "People know the class they want", "links": [d.form]}));
    as_agent(&mut s, "design.decision.add", json!({"title": "One screen", "rationale": "Few fields", "links": [d.form]}));
    as_agent(&mut s, "design.required.add", json!({"text": "Consent", "nodes": [d.consent]}));
    as_agent(&mut s, "proto.state.set", json!({"frame": d.form, "kind": "error"}));
    as_agent(&mut s, "proto.endState.set", json!({"id": d.done, "reason": "Signed up"}));
    as_agent(&mut s, "design.finding.add", json!({"kind": "judgement", "rule": "tone", "message": "Cold wording", "nodes": [d.form]}));
    ex(&mut s, "design.decision.add", json!({"title": "Mine", "rationale": "Because"}));
    let seen = as_agent(&mut s, "design.waiting", json!({}));
    assert_eq!((seen["total"].clone(), seen["youMaySettle"].clone()), (json!(6), json!(false)), "{seen}");
    let kinds: Vec<&str> = seen["waiting"].as_array().unwrap().iter().map(|w| w["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["decision", "required", "state", "endState", "assumption", "review"]);
    assert!(!seen.to_string().contains("Mine"), "what a person decided doesn't wait: {seen}");
    let page = ex(&mut s, "design.waiting", json!({"limit": 4}));
    assert_eq!((page["waiting"].as_array().unwrap().len(), page["nextOffset"].clone(), page["youMaySettle"].clone()), (4, json!(4), json!(true)));
    // The call each entry names settles it for the person, and is refused to the agent.
    for w in seen["waiting"].as_array().unwrap() {
        let (cmd, params) = (w["settle"]["command"].as_str().unwrap(), w["settle"]["params"].clone());
        agent_err(&mut s, cmd, params.clone());
        ex(&mut s, cmd, params);
    }
    assert_eq!(ex(&mut s, "design.waiting", json!({}))["total"], json!(0));
    for junk in [json!({"kind": "x"}), json!({"limit": -1}), json!({"offset": "a"})] {
        assert!(s.execute("design.waiting", &junk).is_err(), "{junk}");
    }
}
