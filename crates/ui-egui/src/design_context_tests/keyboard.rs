//! The panel worked with the keyboard alone: every stop of Tab has a name and comes in the order
//! the panel reads, and a form that closes gives the keyboard back to where it was opened.

use super::*;
use crate::panels::design_context::TARGET;

/// One stop of Tab: the control, its name and where it is in the panel's whole length.
#[derive(Debug, Clone, PartialEq)]
struct Stop {
    id: egui::Id,
    name: String,
    at: Rect,
}

fn stop(w: &Win) -> Option<Stop> {
    let id = w.ctx.memory(|m| m.focused())?;
    let r = w.ctx.read_response(id)?.rect;
    Some(Stop { id, name: crate::a11y::focused_name(&w.ctx), at: r })
}

/// The panel tall enough that nothing scrolls: a stop's place is its place in reading order.
fn tall(file: &str) -> Win {
    let mut s = Session::new();
    ex(&mut s, "file.open", json!({"path": concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/").to_string() + file}));
    Win::sized(s, vec2(1440.0, 6000.0))
}

/// Tab from the panel's header until it comes round.
fn stops(w: &mut Win) -> Vec<Stop> {
    w.app.ui.nav.keyboard = true;
    w.app.ui.nav.region = crate::a11y::Region::Layers;
    w.ctx.memory_mut(|m| m.stop_text_input());
    let mut all: Vec<Stop> = Vec::new();
    for _ in 0..400 {
        w.key(Key::Tab);
        let Some(s) = stop(w) else { continue };
        if !w.panel().contains(s.at.center()) {
            continue;
        }
        if all.first().is_some_and(|f| f.id == s.id) {
            return all;
        }
        all.push(s);
    }
    panic!("Tab never came round: {:?}", all.iter().map(|s| &s.name).collect::<Vec<_>>());
}

#[test]
fn every_stop_of_tab_has_a_name_and_comes_in_reading_order() {
    let mut wrong = Vec::new();
    // One file with a brief, scenarios and states; one with alternatives.
    for (file, longest) in [("signup-flow.figcraft", Section::Flow), ("swim-signup-directions.figcraft", Section::Alternatives)] {
        let mut w = tall(file);
        // What the checks find gives the findings their buttons.
        let text = w.run("node.find", json!({"type": "TEXT"}))["ids"][0].clone();
        w.run("node.set", json!({"ids": [text], "props": {"opacity": 0.2}}));
        w.run("design.stage.set", json!({"stage": "ready"}));
        w.run("design.check.record", json!({}));
        assert!(!w.design().findings.is_empty());
        for section in Section::ALL {
            w.open(section);
            w.frames(4);
            let all = stops(&mut w);
            for s in all.iter().filter(|s| s.name.trim().is_empty()) {
                wrong.push(format!("{}: no name at {:?}", section.id(), s.at));
            }
            // WCAG 2.2, 2.5.8: 24 by 24 px, the panel's own controls at least.
            for s in all.iter().filter(|s| s.at.width() < TARGET || s.at.height() < TARGET) {
                wrong.push(format!("{}: {:?} is {} by {}", section.id(), s.name, s.at.width(), s.at.height()));
            }
            // From the first stop, each next one is further right in the row or in a row below.
            let first = (0..all.len()).min_by(|a, b| {
                let (a, b) = (all[*a].at.min, all[*b].at.min);
                a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
            });
            let order: Vec<&Stop> = all[first.unwrap()..].iter().chain(&all[..first.unwrap()]).collect();
            for pair in order.windows(2) {
                let (a, b) = (pair[0].at, pair[1].at);
                let same_row = a.y_range().contains(b.center().y) || b.y_range().contains(a.center().y);
                if !(if same_row { b.min.x >= a.min.x - 1.0 } else { b.min.y > a.min.y }) {
                    wrong.push(format!("{}: {:?} {a:?} before {:?} {b:?}", section.id(), pair[0].name, pair[1].name));
                }
            }
            // The header has eight.
            assert!(all.len() >= if section == longest || section == Section::Findings { 12 } else { 8 }, "{file} {}: {all:?}", section.id());
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Put the keyboard on the control `name` and press Enter on it.
fn enter(w: &mut Win, name: &str) -> egui::Id {
    let all = stops(w);
    let at = all
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no stop {name:?} among {:?}", all.iter().map(|s| &s.name).collect::<Vec<_>>()))
        .id;
    w.ctx.memory_mut(|m| m.request_focus(at));
    w.frames(2);
    w.key(Key::Enter);
    w.frames(3);
    at
}

/// The form's fields come next, and closing it either way puts the keyboard back on the button
/// that opened it, not at the window's start.
#[test]
fn a_form_opened_with_the_keyboard_gives_it_back() {
    let mut w = tall("signup-flow.figcraft");
    for (section, opener) in [
        (Section::Brief, "Add something it must show"),
        (Section::Assumptions, "Add an assumption"),
        (Section::Decisions, "Add a decision"),
        (Section::Flow, "New scenario"),
        (Section::Handover, "Write down what you saw"),
        (Section::Handover, "Keep this version"),
    ] {
        w.open(section);
        w.frames(4);
        let from = enter(&mut w, opener);
        let field = stop(&w).expect("the form's first field has the keyboard");
        assert_ne!(field.id, from, "{opener}: the keyboard went into the form");
        enter(&mut w, "Cancel");
        assert!(w.app.ui.context.form.is_none(), "{opener}: closed");
        assert_eq!(stop(&w).map(|s| s.name), Some(opener.to_string()), "{opener}: the keyboard is back where the form was opened");
    }
}

/// A link too short to press on its own takes more room beside it, and still stands on the line
/// of the links it is among: "Rest" once hung half a line below "Train".
#[test]
fn short_links_stand_on_the_line_of_the_others() {
    let mut w = tall("gym-for-everyone.figcraft");
    w.run("design.evidence.simulate", json!({}));
    w.open(Section::Handover);
    w.frames(4);
    let panel = w.panel();
    let texts = painted(&mut w);
    let top = |name: &str| texts.iter().find(|(t, r, ..)| t == name && panel.contains(r.min)).map(|(_, r, ..)| *r).unwrap();
    let (short, long) = (top("Rest"), top("Train"));
    assert!(short.width() < TARGET && long.width() > TARGET, "{short:?} {long:?}");
    assert!((short.min.y - long.min.y).abs() <= 1.0, "{short:?} beside {long:?}");
}
