//! The control sheet `examples/build/covered-button.jsonl`, end to end as an AI agent works: each
//! scenario but the one behind a dialog passes when its step is sent to its button by name, the hit
//! test says which of them a pointer can't make, the covered button is repaired with an ordinary
//! edit, the scenario behind the dialog is corrected instead of the dialog, and that survives undo,
//! redo, a save and a reopen.

use crate::common::Client;
use serde_json::{Value, json};

const SHEET: &str = include_str!("../../../../examples/build/covered-button.jsonl");

/// What the hit test says of each scenario's last step.
const WANTED: [(&str, &str, &str); 7] = [
    ("Tiếp tục", "contradicted", "covered"),
    ("Không bị che", "verified", "reached"),
    ("Che một phần", "verified", "partlyCovered"),
    ("Lớp trang trí", "verified", "reached"),
    ("Bị cắt", "contradicted", "offScreen"),
    ("Phải cuộn", "verified", "afterScroll"),
    ("Sau hộp thoại", "contradicted", "underOverlay"),
];

fn sheet() -> Client {
    let commands: Vec<Value> = SHEET.lines().filter(|l| !l.starts_with("//")).map(|l| serde_json::from_str(l).unwrap()).collect();
    let mut c = Client::new();
    let r = c.ok("batch", json!({"label": "Control sheet", "commands": commands}));
    assert_eq!(r["failed"].as_u64().unwrap_or(0), 0, "{r}");
    c
}

fn verdicts(run: &Value) -> Vec<(String, String, String)> {
    let results = run["results"].as_array().unwrap();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    results
        .iter()
        .map(|r| {
            let hit = &r["steps"].as_array().unwrap().last().unwrap()["hit"];
            (text(&r["name"]), text(&hit["verdict"]), text(&hit["reason"]))
        })
        .collect()
}

fn wanted(changed: Option<(&str, &str, &str)>) -> Vec<(String, String, String)> {
    let put = |w: (&str, &str, &str)| (w.0.to_string(), w.1.to_string(), w.2.to_string());
    WANTED.iter().map(|w| put(changed.filter(|c| c.0 == w.0).unwrap_or(*w))).collect()
}

fn blocked(c: &mut Client) -> Vec<Value> {
    c.ok("check_design", json!({"rules": ["scenario.blocked"]}))["findings"].as_array().unwrap().clone()
}

#[test]
fn a_covered_button_is_found_repaired_and_stays_repaired() {
    let mut c = sheet();
    let by_name = c.ok("run_scenarios", json!({}));
    let failing: Vec<&Value> = by_name["results"].as_array().unwrap().iter().filter(|r| r["passed"] == false).map(|r| &r["name"]).collect();
    assert_eq!((&by_name["total"], failing), (&json!(7), vec![&json!("Sau hộp thoại")]), "only a layer behind an open dialog is refused by name");
    assert!(by_name.get("hitTest").is_none() && by_name["results"][0]["steps"][0].get("hit").is_none(), "nobody asked");

    let run = c.ok("run_scenarios", json!({"hitTest": true}));
    assert_eq!((&run["passed"], &run["failed"]), (&by_name["passed"], &by_name["failed"]), "the state rules are a different question");
    assert_eq!(verdicts(&run), wanted(None));
    assert_eq!((&run["hitTest"]["tested"], &run["hitTest"]["contradicted"]), (&json!(8), &json!(3)));
    let hit = &run["results"][0]["steps"][0]["hit"];
    assert_eq!((&hit["target"]["name"], &hit["blockers"][0]["name"]), (&json!("Tiếp tục"), &json!("Bảng thông báo")), "{hit}");
    assert_eq!(
        (&hit["viewport"], &hit["tested"][0]["screen"]),
        (&json!({"width": 390.0, "height": 844.0, "source": "device"}), &json!([195.0, 778.0]))
    );
    // Seen by the checks too, once per button; the dialog blocks on purpose and isn't reported.
    let found = blocked(&mut c);
    let covered = json!([hit["target"]["id"], hit["blockers"][0]["id"]]);
    assert_eq!((found.len(), found.iter().filter(|f| f["nodes"] == covered && f["severity"] == "major").count()), (2, 1), "{found:?}");

    // Repaired with an ordinary edit: the notice moves up, above the fold and off every control.
    let (go, notice) = (hit["target"]["id"].clone(), hit["blockers"][0]["id"].clone());
    c.ok("set_properties", json!({"ids": [notice], "props": {"y": 556}}));
    let repaired = wanted(Some(("Tiếp tục", "verified", "reached")));
    let again = |c: &mut Client| c.ok("run_scenarios", json!({"hitTest": true}));
    assert_eq!(verdicts(&again(&mut c)), repaired, "only that one changed");
    let point = c.run("proto.hitTest", json!({"target": go, "at": {"x": 195, "y": 778, "from": "screen"}}));
    assert_eq!((&point["verdict"], &point["reason"]), (&json!("verified"), &json!("reached")), "the very point that failed: {point}");
    c.run("edit.undo", json!({}));
    assert_eq!(verdicts(&again(&mut c)), wanted(None));
    c.run("edit.redo", json!({}));
    assert_eq!(verdicts(&again(&mut c)), repaired);
    let dir = std::env::temp_dir().join(format!("figguremyui-covered-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("covered-button.figcraft").to_string_lossy().into_owned();
    c.ok("save_file", json!({"path": path}));
    let mut reopened = Client::new();
    reopened.ok("open_file", json!({"path": path}));
    assert_eq!(verdicts(&again(&mut reopened)), repaired, "after a save and a reopen");
    std::fs::remove_dir_all(&dir).unwrap();

    // The dialog is right to block: the scenario answers it first, and the design stays.
    let dialog = &again(&mut c)["results"][6];
    let steps = json!([{"click": dialog["steps"][0]["hit"]["target"]["id"]}, {"click": named(&mut c, "Giữ")}, {"click": named(&mut c, "Quay lại")}]);
    c.run("proto.scenario.set", json!({"id": dialog["id"], "steps": steps}));
    let run = again(&mut c);
    assert_eq!(run["passed"], true, "{run}");
    assert_eq!(verdicts(&run)[6], ("Sau hộp thoại".into(), "verified".into(), "reached".into()));
}

fn named(c: &mut Client, name: &str) -> Value {
    c.run("node.find", json!({"name": name, "type": "FRAME"}))["ids"][0].clone()
}

/// A smaller phone: what was at the foot of a tall screen has to be scrolled to.
#[test]
fn the_same_button_is_asked_about_on_a_smaller_phone() {
    let mut c = sheet();
    let run = c.ok("run_scenarios", json!({"id": "S2", "hitTest": true, "viewport": {"width": 390, "height": 100}}));
    assert_eq!(verdicts(&run), [("Không bị che".to_string(), "verified".to_string(), "afterScroll".to_string())]);
    let start = run["results"][0]["steps"][0]["state"]["screen"].clone();
    assert!(!start.is_null());
    let go = run["results"][0]["steps"][0]["hit"]["target"]["id"].clone();
    let one = c.ok("simulate_prototype", json!({"steps": [{"click": go}], "hitTest": true, "viewport": {"width": 390, "height": 100}}));
    assert_eq!(one["steps"][0]["hit"], run["results"][0]["steps"][0]["hit"], "the same answer for the same question");
}

/// No example that ships asks a person to click something they can't reach.
#[test]
fn every_example_step_can_be_made_with_a_pointer() {
    for file in ["signup-flow", "pantry-dashboard", "bike-repair-booking"] {
        let mut c = Client::new();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(format!("{file}.figcraft"));
        c.ok("open_file", json!({"path": path.to_string_lossy()}));
        let run = c.ok("run_scenarios", json!({"hitTest": true}));
        let missed: Vec<String> = run["results"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|r| r["steps"].as_array().unwrap().iter().map(move |s| (r["id"].clone(), s.clone())))
            .filter(|(_, s)| s["hit"].is_object() && s["hit"]["verdict"] != "verified")
            .map(|(id, s)| format!("{id} step {}: {} {}", s["index"], s["hit"]["reason"], s["hit"]["message"]))
            .collect();
        assert_eq!(missed, Vec::<String>::new(), "{file}");
        assert!(run["hitTest"]["verified"].as_u64().unwrap() > 5, "{file}: {}", run["hitTest"]);
        assert_eq!(blocked(&mut c), Vec::<Value>::new(), "{file}");
    }
}
