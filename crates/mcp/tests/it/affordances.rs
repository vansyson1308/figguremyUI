//! The short answers against the long way round, on a shipped example. Two scripted clients ask
//! the same questions: one reads whole trees and works the answer out itself, as an agent
//! without these answers has to; the other asks. Both must arrive at the same answer. What is
//! counted is calls and bytes of reply, the same on every run. **These are scripts, not model
//! runs**: they say what an answer costs to read, not how well any model does with it.

use std::collections::{BTreeMap, VecDeque};

use crate::common::Client;
use figcraft_mcp::PROMPTS;
use serde_json::{Value, json};

/// A client that counts what it asks and reads.
struct Script {
    c: Client,
    calls: usize,
    bytes: usize,
}

impl Script {
    fn open(file: &str) -> Self {
        let mut c = Client::new();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(format!("{file}.figcraft"));
        c.ok("open_file", json!({"path": path}));
        Self { c, calls: 0, bytes: 0 }
    }

    fn ask(&mut self, tool: &str, args: Value) -> Value {
        let r = self.c.call(tool, args.clone());
        assert_eq!(r["isError"], false, "{tool} {args}: {r}");
        self.calls += 1;
        self.bytes += r.to_string().len();
        serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    fn run(&mut self, command: &str, params: Value) -> Value {
        self.ask("run_command", json!({"command": command, "params": params}))
    }

    /// What was asked and read since the last time.
    fn cost(&mut self) -> (usize, usize) {
        (std::mem::take(&mut self.calls), std::mem::take(&mut self.bytes))
    }
}

/// Every node of a tree, itself first.
fn each<'a>(v: &'a Value, f: &mut dyn FnMut(&'a Value)) {
    f(v);
    v["children"].as_array().into_iter().flatten().for_each(|c| each(c, f));
}

fn tree(d: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for page in d["pages"].as_array().unwrap() {
        each(page, &mut |n| {
            let mut n = n.clone();
            if let Some(o) = n.as_object_mut() {
                o.remove("children");
            }
            out.push(n);
        });
    }
    out
}

/// What is most used of the file's components, with how often.
fn most_used(long: &mut Script, short: &mut Script) -> [Value; 2] {
    let d = long.ask("inspect_document", json!({"allPages": true, "fields": ["id", "type", "mainComponent", "children"], "depth": 50}));
    // An instance is of a variant; the component people choose is the set the variant is in.
    let mut set_of: BTreeMap<u64, u64> = BTreeMap::new();
    for page in d["pages"].as_array().unwrap() {
        each(page, &mut |n| {
            if n["type"] == "COMPONENT_SET" {
                set_of.extend(n["children"].as_array().unwrap().iter().filter_map(|c| Some((c["id"].as_u64()?, n["id"].as_u64()?))));
            }
        });
    }
    let mut uses: BTreeMap<u64, usize> = BTreeMap::new();
    for main in tree(&d).iter().filter_map(|n| n["mainComponent"].as_u64()) {
        *uses.entry(set_of.get(&main).copied().unwrap_or(main)).or_default() += 1;
    }
    let most = uses.values().max().copied().unwrap();
    let r = short.ask("design_context", json!({"view": "reusable", "kind": "component", "limit": 5}));
    [json!(most), r["items"][0]["uses"].clone()]
}

/// Which layer somebody changed since the last look, and in what.
fn what_changed(long: &mut Script, short: &mut Script) -> [Value; 2] {
    let edit = |s: &mut Script| {
        let id = s.c.run("node.find", json!({"type": "TEXT"}))["ids"][3].clone();
        s.c.ok("run_command", json!({"command": "node.set", "params": {"ids": [id], "props": {"characters": "Changed by hand"}}}));
    };
    let before = tree(&long.ask("inspect_document", json!({"allPages": true, "depth": 50})));
    edit(long);
    let after = tree(&long.ask("inspect_document", json!({"allPages": true, "depth": 50})));
    // Its own properties: where it ends up on the page follows from others' too.
    let own = |v: &Value| {
        let mut v = v.clone();
        v.as_object_mut().unwrap().remove("absoluteBounds");
        v
    };
    let changed: Vec<Value> = before.iter().zip(&after).filter(|(a, b)| own(a) != own(b)).map(|(a, _)| a["id"].clone()).collect();
    let since = short.c.ok("use_document", json!({"document": "front"}))["workingDocument"]["revision"].clone();
    edit(short);
    let r = short.ask("design_context", json!({"view": "changes", "since": since}));
    let ids: Vec<Value> = r["layers"].as_array().unwrap().iter().map(|l| l["id"].clone()).collect();
    [json!(changed), json!(ids)]
}

/// What only a person can settle.
fn what_waits(long: &mut Script, short: &mut Script) -> [Value; 2] {
    let c = long.ask("design_context", json!({}));
    let count = |key: &str, field: &str, is: &str| c[key].as_array().map_or(0, |a| a.iter().filter(|v| v[field] == is).count());
    let required = c["brief"]["required"].as_array().map_or(0, |a| a.iter().filter(|v| v["status"] == "proposed").count());
    let n = count("assumptions", "status", "untested")
        + count("decisions", "status", "proposed")
        + count("endStates", "status", "proposed")
        + count("states", "status", "proposed")
        + required;
    let r = short.ask("design_context", json!({"view": "waiting"}));
    let reviews = r["counts"]["review"].as_u64().unwrap();
    [json!(n), json!(r["total"].as_u64().unwrap() - reviews)]
}

/// How many steps it takes to get to `target` and press it.
fn how_far(long: &mut Script, short: &mut Script) -> [Value; 2] {
    // The long way: the graph, and a search over it that plays each walk to a new screen (a button
    // may do nothing until a form is filled in); then the last action found that a
    // press sets off.
    let g = long.ask("check_prototype", json!({}));
    let start = g["starts"][0]["frame"].clone();
    let screens = g["screens"].as_array().unwrap();
    let mut queue = VecDeque::from([(start.clone(), Vec::<Value>::new())]);
    let mut seen = vec![start.clone()];
    let mut found = Vec::new();
    while let Some((at, steps)) = queue.pop_front() {
        let Some(screen) = screens.iter().find(|s| s["id"] == at) else { continue };
        for out in screen["out"].as_array().unwrap().iter().filter(|o| o["trigger"] == "onClick") {
            let mut steps = steps.clone();
            steps.push(json!({"click": out["from"]}));
            found.push((out["from"].clone(), steps.clone()));
            if out["action"] == "navigate" && !seen.contains(&out["to"]) {
                let r = long.ask("simulate_prototype", json!({"start": start, "steps": steps}));
                if r["state"]["screen"] == out["to"] {
                    seen.push(out["to"].clone());
                    queue.push_back((out["to"].clone(), steps));
                }
            }
        }
    }
    let works = |(_, steps): &&(Value, Vec<Value>)| {
        let r = long.ask("simulate_prototype", json!({"start": start, "steps": steps, "hitTest": true}));
        r["passed"] == true && r["hitTest"]["contradicted"] == 0
    };
    let (target, steps) = found.iter().rev().find(works).unwrap();
    assert!(steps.len() > 1, "an action beyond the first screen");
    let r = short.ask("check_prototype", json!({"reach": target}));
    assert_eq!(r["reached"], json!(true), "{r}");
    [json!(steps.len() - 1), r["stepsTaken"].clone()]
}

#[test]
fn a_short_answer_says_the_same_as_the_long_way_and_costs_less_to_read() {
    type Question = fn(&mut Script, &mut Script) -> [Value; 2];
    let questions: [(&str, Question); 4] = [
        ("What is most used here?", most_used),
        ("What changed since I looked?", what_changed),
        ("What waits for a person?", what_waits),
        ("How does a person get to this action?", how_far),
    ];
    let mut total = [0, 0];
    println!("scripted clients, not model runs: question | long way: calls, bytes | asked: calls, bytes");
    for (question, ask) in questions {
        let (mut long, mut short) = (Script::open("signup-flow"), Script::open("signup-flow"));
        let [a, b] = ask(&mut long, &mut short);
        assert_eq!(a, b, "{question}: the two ways must agree");
        let (l, s) = (long.cost(), short.cost());
        println!("{question} | {}, {} | {}, {}", l.0, l.1, s.0, s.1);
        assert!(s.0 <= l.0 && s.1 < l.1, "{question}: {l:?} against {s:?}");
        total[0] += l.1;
        total[1] += s.1;
    }
    println!("all | {} | {}", total[0], total[1]);
    assert!(total[1] * 4 < total[0], "asking is a fraction of reading: {total:?}");
}

/// A covered button from finding to repair, asking only for what the repair needs.
#[test]
fn a_repair_starts_from_the_least_that_shows_the_problem() {
    let mut s = Script::open("signup-flow");
    let runs = s.c.ok("run_scenarios", json!({"hitTest": true}));
    let walk = s.c.run("proto.scenario.list", json!({}))["scenarios"][0].clone();
    assert_eq!(runs["passed"], json!(true));
    // Something that takes clicks is laid over the layer of the scenario's second step.
    let step = walk["steps"].as_array().unwrap().iter().filter_map(|s| s["action"]["node"].as_u64()).nth(1).unwrap();
    let n = s.c.ok("get_node", json!({"id": step, "depth": 0}))["absoluteBounds"].clone();
    let screen = walk["steps"][0]["expect"]["screen"].clone();
    let at = s.c.ok("get_node", json!({"id": screen, "depth": 0}))["absoluteBounds"].clone();
    let from = |k: &str| n[k].as_f64().unwrap() - at[k].as_f64().unwrap();
    let cover = s.c.ok(
        "create_node",
        json!({"type": "rectangle", "parent": screen, "x": from("x"), "y": from("y"), "width": n["width"], "height": n["height"], "name": "Cover", "props": {"absolute": true}}),
    )["id"]
        .clone();
    s.c.run("proto.interaction.add", json!({"id": cover, "trigger": {"type": "onClick"}, "action": {"type": "back"}}));
    s.c.run("design.stage.set", json!({"stage": "ready"}));
    let found = s.c.ok("check_design", json!({"rules": ["scenario.blocked"], "record": true}));
    let id = found["stored"][0]["id"].clone();
    let r = s.ask("check_design", json!({"reproduce": id}));
    assert_eq!(r["stillThere"], json!(true), "{r}");
    let hit = s.run(r["run"]["command"].as_str().unwrap(), r["run"]["params"].clone());
    assert_eq!((hit["verdict"].clone(), hit["blockers"][0]["id"].clone()), (json!("contradicted"), cover.clone()), "{hit}");
    s.c.run("node.set", json!({"ids": [cover], "props": {"visible": false}}));
    s.c.run("design.finding.address", json!({"id": id, "resolution": "Moved what covered it"}));
    let r = s.c.run("design.finding.recheck", json!({"id": id}));
    assert_eq!(r["results"][0]["status"], json!("verified"), "{r}");
    assert_eq!(s.ask("check_design", json!({"reproduce": id}))["stillThere"], json!(false));
    let e = s.c.err("check_design", json!({"reproduce": id, "record": true}));
    assert!(e.contains("`record`"), "{e}");
}

/// A client that shows no prompts gets the same texts from a tool.
#[test]
fn the_guides_are_the_prompts() {
    let mut c = Client::new();
    let list = c.ok("get_guide", json!({}));
    assert_eq!(list["guides"], c.rpc("prompts/list", json!({}))["result"]["prompts"]);
    assert_eq!(list["guides"].as_array().unwrap().len(), PROMPTS.len());
    let args = json!({"max_findings": "3"});
    let r = c.ok("get_guide", json!({"name": "critique_and_fix", "arguments": args}));
    let p = c.rpc("prompts/get", json!({"name": "critique_and_fix", "arguments": args}));
    assert_eq!(r["text"], p["result"]["messages"][0]["content"]["text"]);
    assert!(c.err("get_guide", json!({"name": "make_it_pretty"})).contains("critique_and_fix"), "the refusal names the ones there are");
    assert!(c.err("get_guide", json!({"arguments": {}})).contains("`name`"));
}

/// A view refuses what it doesn't take, by name.
#[test]
fn a_view_takes_its_own_arguments_only() {
    let mut c = Client::new();
    c.run("file.new", json!({}));
    for (args, names) in [
        (json!({"view": "everything"}), "waiting"),
        (json!({"limit": 3}), "`view`"),
        (json!({"view": "waiting", "since": 1}), "`since`"),
        (json!({"view": "states", "query": "x"}), "`query`"),
        (json!({"view": "changes"}), "since"),
    ] {
        let e = c.err("design_context", args.clone());
        assert!(e.contains(names), "{args}: {e}");
    }
    assert_eq!(c.ok("design_context", json!({"view": "states", "missing": true}))["states"], json!([]));
    assert!(c.err("check_prototype", json!({"gesture": "click"})).contains("`reach`"));
}
