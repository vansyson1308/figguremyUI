//! `stress_prototype` and `change_impact` as an AI agent uses them on the shipped examples: the
//! screens at the widths and with the texts they will meet, a repair tested over the whole matrix
//! before it is made, and what an edit to a shared component reaches.

use crate::common::Client;
use serde_json::{Value, json};

fn open(file: &str) -> Client {
    let mut c = Client::new();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(format!("{file}.figcraft"));
    c.ok("open_file", json!({"path": path}));
    c
}

fn named(c: &mut Client, name: &str) -> Vec<Value> {
    c.run("node.find", json!({"name": name}))["ids"].as_array().unwrap().clone()
}

/// The problems a run lists: (rule, cells).
fn found(list: &Value) -> Vec<(String, Vec<u64>)> {
    let cells = |p: &Value| p["cells"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    list.as_array().unwrap().iter().map(|p| (p["rule"].as_str().unwrap().to_string(), cells(p))).collect()
}

/// The examples hold at the widths and with the texts their readers bring: every scenario passes,
/// a pointer makes every step, and nothing is cut, split or drawn over something else.
#[test]
fn the_examples_hold_at_other_sizes_and_with_other_texts() {
    let phones = json!([320, 360, 390, 430, {"width": 320, "height": 568}]);
    let all = json!(["asIs", "long", "bigNumbers", "unbroken", "enlarged"]);
    // A count read from across the room is 176 px tall: "0888", three digits more than any set of
    // repetitions, can't stay on one line of a phone. Seen and left as it is.
    let far_count = ("text.brokenWord".to_string(), vec![10, 11, 12, 13, 14]);
    for (file, sizes, texts, cells) in [
        ("signup-flow", phones.clone(), all.clone(), 25),
        ("bike-repair-booking", phones.clone(), all.clone(), 25),
        ("swim-signup-directions", phones.clone(), all.clone(), 25),
        ("gym-for-everyone", phones, all, 25),
        ("pantry-dashboard", json!([360, 768, 1024, 1440]), json!(["asIs", "long", "bigNumbers", "unbroken", "empty", "enlarged"]), 24),
    ] {
        let mut c = open(file);
        let r = c.ok("stress_prototype", json!({"sizes": sizes, "texts": texts, "images": true}));
        let known = if file == "gym-for-everyone" { std::slice::from_ref(&far_count) } else { &[] };
        assert_eq!(found(&r["problems"]), known, "{file}: {}", r["problems"]);
        assert_eq!((&r["atDesign"], &r["missingFonts"]), (&json!([]), &json!([])), "{file}");
        assert_eq!(r["images"].as_array().unwrap().len(), known.len(), "a picture of each problem: {file}");
        let list = r["cells"].as_array().unwrap();
        assert_eq!(list.len(), cells, "{file}");
        for cell in list {
            assert!(cell["scenarios"]["run"].as_u64().unwrap() >= 5 && cell["scenarios"]["failed"] == 0, "{file}: {cell}");
            assert_eq!(cell["pointerSteps"]["contradicted"], 0, "{file}: {cell}");
        }
    }
}

/// The sign-up as it was first drawn: screens that don't scroll and age choices that share one
/// row. Its fault shows only with enlarged text; a repair that suits 430 px and breaks 320 is
/// refused by the same run that finds the right one, and the file keeps its revision throughout.
#[test]
fn a_repair_is_tested_over_the_whole_matrix_before_it_is_made() {
    let mut c = open("signup-flow");
    let screens: Vec<Value> = ["Welcome", "Sign-up form"].iter().map(|n| named(&mut c, n).remove(0)).collect();
    let row = named(&mut c, "Segments").remove(0);
    let chips = c.ok("get_node", json!({"id": row, "depth": 1, "fields": ["name"]}))["children"].as_array().unwrap().clone();
    let chips: Vec<Value> = chips.iter().map(|n| n["id"].clone()).collect();
    assert_eq!(chips.len(), 3);
    let set = |ids: &Value, props: Value| json!({"command": "node.set", "params": {"ids": ids, "props": props}});
    let as_drawn = [
        set(&json!(screens), json!({"overflow": "none"})),
        set(&json!([row]), json!({"wrap": false})),
        set(&json!(chips), json!({"sizingH": "fill"})),
    ];
    c.ok("batch", json!({"label": "As first drawn", "commands": as_drawn}));
    let revision = c.ok("get_capabilities", json!({}))["workingDocument"]["revision"].clone();

    // At the width and with the texts it was drawn for, nothing is wrong.
    let own = c.ok("stress_prototype", json!({"sizes": [320, 390, 430]}));
    assert_eq!(found(&own["problems"]), []);
    assert_eq!(
        own["cells"].as_array().unwrap().iter().map(|c| c["kind"].as_str().unwrap()).collect::<Vec<_>>(),
        ["adaptation", "designed", "adaptation"]
    );

    let matrix = json!({"sizes": [320, 390, 430], "texts": ["asIs", "long", "enlarged"], "images": true});
    let r = c.call("stress_prototype", matrix.clone());
    let pictures = r["content"].as_array().unwrap().iter().filter(|x| x["type"] == "image").count();
    let r: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
    let rules = found(&r["problems"]);
    assert!(rules.iter().any(|(rule, cells)| rule == "scenario.blocked" && cells.contains(&6)), "the start button is off a 320 px screen: {rules:?}");
    assert!(rules.iter().any(|(rule, _)| rule == "text.clipped"), "{rules:?}");
    assert!(rules.iter().all(|(_, cells)| cells.iter().all(|c| *c >= 3)), "only with other texts: {rules:?}");
    // Each listed picture is cut round its layer, or whole when the layer isn't on the screen.
    let listed = r["images"].as_array().unwrap();
    assert_eq!((listed.len(), pictures), (3, 3), "{}", r["images"]);
    for (i, image) in listed.iter().enumerate() {
        assert_eq!((&image["problem"], image.get("error")), (&json!(i), None), "{image}");
        assert!(image["height"].as_u64().unwrap() <= 844, "{image}");
    }

    let try_on = |c: &mut Client, edit: Value| {
        let mut p = matrix.clone();
        p["try"] = edit;
        p["images"] = json!(false);
        c.ok("stress_prototype", p)["tried"].clone()
    };
    let scrolls = set(&json!(screens), json!({"overflow": "vertical"}));
    // Wide enough for the longer labels at 430 px: three of them don't fit a 320 px screen.
    let wide = try_on(&mut c, json!([scrolls, set(&json!(chips), json!({"sizingH": "fixed", "width": 150}))]));
    assert_eq!(wide["breaksNothing"], false, "{wide}");
    assert!(found(&wide["breaks"]).iter().any(|(_, cells)| cells.contains(&0)), "it breaks the design's own texts at 320 px: {}", wide["breaks"]);
    // The constraint behind it: choices as wide as their labels, on a second row when they need one.
    let wraps = json!([scrolls, set(&json!([row]), json!({"wrap": true, "crossGap": 8})), set(&json!(chips), json!({"sizingH": "hug"}))]);
    let good = try_on(&mut c, wraps.clone());
    assert_eq!((&good["breaksNothing"], &good["stays"], &good["breaks"]), (&json!(true), &json!(0), &json!([])), "{good}");
    assert_eq!(c.ok("get_capabilities", json!({}))["workingDocument"]["revision"], revision, "nothing was changed by looking");

    c.ok("batch", json!({"label": "Choices wrap, screens scroll", "commands": wraps}));
    assert_eq!(found(&c.ok("stress_prototype", matrix)["problems"]), []);
}

/// The texts a product will hold, given by layer: a long Vietnamese name keeps its marks and wraps.
#[test]
fn a_long_vietnamese_name_is_tried_by_layer() {
    let mut c = open("signup-flow");
    let field = named(&mut c, "Name field").remove(0);
    let value = c.run("node.find", json!({"root": field, "name": "value"}))["ids"][0].clone();
    let name = "Tôn Nữ Hoàng Phương Quỳnh Nghiễm Thuỵ Khánh Đoan";
    let texts = json!([{"name": "tên dài", "set": {value.to_string(): name}}]);
    let r = c.ok("stress_prototype", json!({"sizes": [320, 390], "texts": texts}));
    assert_eq!((found(&r["problems"]), &r["cells"][0]["text"]), (vec![], &json!("tên dài")), "{r}");
    let bad = c.call("stress_prototype", json!({"sizes": [320], "texts": ["gigantic"]}));
    assert!(bad["isError"] == true && bad.to_string().contains("bigNumbers"), "a wrong kind is named with the right ones: {bad}");
}

/// Before an edit to a shared component: the copies, the screens and the scenarios it reaches, and
/// the copies that keep a text of their own.
#[test]
fn an_edit_to_a_main_component_says_what_it_reaches() {
    let mut c = open("signup-flow");
    let button = named(&mut c, "Button").remove(0);
    let label = c.run("node.find", json!({"root": button, "name": "label"}))["ids"][0].clone();
    let r = c.ok("change_impact", json!({"node": label, "fields": ["characters"]}));
    assert_eq!(r["subject"]["kind"], "layer", "{r}");
    let total = r["total"].as_u64().unwrap();
    assert!(total >= 3 && r["kept"] == r["total"], "every button has its own label: {r}");
    assert!(r["screens"].as_array().unwrap().len() >= 2 && !r["scenarios"].as_array().unwrap().is_empty(), "{r}");
    let r = c.ok("change_impact", json!({"node": label, "fields": ["fills"]}));
    assert_eq!((&r["kept"], r["total"].as_u64()), (&json!(0), Some(total)), "a colour would show on all of them: {r}");
}
