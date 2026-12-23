//! Choosing between designs and between parts, as an AI agent does it on the shipped examples:
//! alternatives that say what they change, and two parts made twice that become one after a look.

use crate::common::Client;
use serde_json::{Value, json};

fn open(file: &str) -> Client {
    let mut c = Client::new();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(format!("{file}.figcraft"));
    c.ok("open_file", json!({"path": path}));
    c
}

/// The examples' own components aren't taken for each other, and a copy of one is found, shown
/// before and after as a picture, and made one with it without losing a word.
#[test]
fn a_part_made_twice_is_found_looked_at_and_made_one() {
    for file in ["signup-flow", "pantry-dashboard", "bike-repair-booking"] {
        let r = open(file).run("design.duplicates", json!({}));
        assert!(r["looked"].as_u64().unwrap() > 2, "{file}: {r}");
        assert_eq!(r["pairs"], json!([]), "{file}");
    }
    let mut c = open("signup-flow");
    let set = c.run("component.list", json!({}));
    let list = set.as_array().or(set["components"].as_array()).unwrap_or_else(|| panic!("{set}"));
    let main = list.iter().find(|m| m["name"] == "Button").unwrap_or_else(|| panic!("{set}"))["id"].clone();
    let copy = c.run("edit.duplicate", json!({"ids": [main]}))["ids"][0].clone();
    c.run("node.set", json!({"id": copy, "props": {"name": "CTA"}}));
    let r = c.run("design.duplicates", json!({}));
    assert_eq!(r["pairs"].as_array().unwrap().len(), 1, "{r}");
    let preview = r["pairs"][0]["preview"].clone();
    assert_eq!(preview["params"], json!({"keep": main, "replace": copy}), "the one in use is kept");
    // The other way round, to have instances to look at.
    let swap = json!({"keep": copy, "replace": main, "picture": true});
    let shown = c.call("run_command", json!({"command": "design.consolidate.preview", "params": swap}));
    let content = shown["content"].as_array().unwrap();
    // The numbers, the picture once, then the line naming the document.
    let kinds: Vec<&str> = content.iter().filter_map(|c| c["type"].as_str()).collect();
    assert_eq!(kinds, ["text", "image", "text"]);
    let r: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!((&r["safe"], r.get("data")), (&json!(true), None), "{r}");
    let used = r["instances"].as_array().unwrap().len();
    assert!(used > 3, "{r}");
    c.run("design.consolidate", json!({"keep": copy, "replace": main}));
    let r = c.run("proto.scenario.run", json!({}));
    assert_eq!(r["passed"], true, "{r}");
}

/// Three directions for the same sign-up: the same classes, fields and button, each walked to the
/// same end; what differs is said by the record and by the measured comparison, and which one to
/// take is a proposal until a person decides.
#[test]
fn three_directions_answer_one_question_and_leave_the_choice_open() {
    let mut c = open("swim-signup-directions");
    let runs = c.run("proto.scenario.run", json!({}));
    assert_eq!((&runs["passed"], runs["results"].as_array().unwrap().len()), (&json!(true), 7), "{runs}");
    let flow = c.ok("check_prototype", json!({}));
    assert_eq!((&flow["ok"], &flow["problems"]), (&json!(true), &json!([])));
    assert_eq!(c.ok("check_design", json!({}))["findings"], json!([]));
    let r = c.run("design.alternative.compare", json!({"set": "V1"}));
    assert!(r["question"].as_str().unwrap().ends_with('?') && r["constraints"].as_array().unwrap().len() == 4, "{r}");
    assert_eq!(r["warnings"], json!([]), "each serves the whole task");
    let members = r["members"].as_array().unwrap();
    assert_eq!(members.len(), 3);
    for m in &members[1..] {
        for said in ["changes", "constraint", "intent", "tradeoffs"] {
            assert!(!m[said].as_str().unwrap().is_empty(), "{said}: {m}");
        }
        let against = &m["againstSource"];
        assert!(against["changed"].as_array().unwrap().contains(&json!("structure")), "{m}");
        assert_eq!(against["same"], json!(["size"]), "{m}");
        // The fields wait for their step: they are in the frame, not left out of it.
        assert!(against["textsInOtherStates"].as_array().unwrap().contains(&json!("Số điện thoại")), "{m}");
    }
    let taps: Vec<u64> = members.iter().map(|m| m["stepsToGoal"]["scenarios"][0]["stepsTaken"].as_u64().unwrap()).collect();
    assert_eq!(taps, [4, 6, 4]);
    // The builder recommends; nobody has chosen.
    assert_eq!((&r["chosen"], &r["proposal"]["node"]), (&Value::Null, &members[2]["node"]));
    let decisions = c.ok("design_context", json!({}))["decisions"].clone();
    assert_eq!((decisions.as_array().unwrap().len(), &decisions[0]["status"]), (1, &json!("proposed")), "{decisions}");
}
