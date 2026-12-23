//! `examples/gym-for-everyone.figcraft`: a prototype nobody had in mind when the tools were
//! written. Every word comes from a variable with a value per language, one screen is read from
//! metres away, and what the agent proposed about it waits for a person.

use crate::common::Client;
use serde_json::{Value, json};

fn open() -> Client {
    let mut c = Client::new();
    c.ok("open_file", json!({"path": concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/gym-for-everyone.figcraft")}));
    c
}

fn id(c: &mut Client, name: &str) -> Value {
    c.run("node.find", json!({"name": name}))["ids"][0].clone()
}

/// Declined camera, lost sight, pause, more rest, an early end and counting by hand all work, with
/// a pointer that reaches every step, and the flow and the design have nothing against them.
#[test]
fn every_way_through_a_session_works() {
    let mut c = open();
    let r = c.ok("run_scenarios", json!({"hitTest": true}));
    assert_eq!((&r["passed"], &r["failed"], &r["hitTest"]["contradicted"]), (&json!(true), &json!(0), &json!(0)), "{r}");
    assert_eq!(r["results"].as_array().unwrap().len(), 6);
    assert_eq!(c.ok("check_prototype", json!({}))["problems"], json!([]));
    assert_eq!(c.ok("check_design", json!({}))["findings"], json!([]));
}

/// In English as in Vietnamese: the whole session again, after choosing the other language.
#[test]
fn the_other_language_goes_the_same_way() {
    let mut c = open();
    let (learn, english) = (id(&mut c, "Learn"), id(&mut c, "English"));
    let title = c.run("node.find", json!({"root": learn, "name": "Movement", "type": "TEXT"}))["ids"].as_array().unwrap().last().unwrap().clone();
    let stored = c.run("proto.scenario.list", json!({}))["scenarios"][0].clone();
    let mut steps = vec![json!({"click": english, "expect": {"text": [{"node": title, "equals": "Squat"}]}})];
    steps.extend(stored["steps"].as_array().unwrap().iter().cloned());
    let r = c.ok("simulate_prototype", json!({"start": learn, "steps": steps, "expect": stored["expect"]}));
    assert_eq!(r["passed"], true, "{r}");
}

/// Nobody has reviewed this file: the agent that built it left its end state, states, required
/// elements and decisions as proposals, and nothing in the file says otherwise.
#[test]
fn what_the_agent_proposed_waits_for_a_person() {
    let mut c = open();
    let d = c.run("design.get", json!({}));
    let proposed = |list: &Value| list.as_array().unwrap().iter().map(|x| x["status"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    for (what, list, count) in [
        ("decisions", &d["decisions"], 3),
        ("end states", &d["endStates"], 1),
        ("states", &d["states"], 4),
        ("required elements", &d["brief"]["required"], 4),
    ] {
        assert_eq!(proposed(list), vec!["proposed"; count], "{what}: {list}");
    }
    assert!(!d.to_string().contains("acceptedBy"), "{d}");
}
