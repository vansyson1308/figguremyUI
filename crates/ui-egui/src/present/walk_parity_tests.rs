//! The player and the simulator walked side by side through prototypes nobody wrote by hand.
//!
//! [`sim_parity_tests`](super::sim_parity_tests) pins the cases someone thought of. Here a file
//! is put together from a seed (three screens, three overlays, a component with interactions of
//! its own, every trigger and the actions that change state, with and without animation), a
//! viewer who does whatever the screen offers walks through it, and after every step both sides
//! must agree on everything [`Pair::agree`] compares. Steps come a few frames apart, so most land
//! while the animation of the step before still plays.
//!
//! What the simulator documents it can't know is kept out of the files, not out of the
//! comparison: a layer that reacts to the pointer being there never sits where another screen
//! has something to click ([`difference_a_layer_that_comes_up_under_a_resting_pointer_reacts`]
//! is that case on its own), a layer has one trigger of that kind, the mouse-up of a layer that is
//! clicked too stays on the screen (one release is both in the player and two steps in the
//! simulator, whose second would find the layer gone), a delay is never due while
//! something is hovered, and nothing scrolls by an action.

use egui::Key;
use figcraft_doc::NodeId;
use figcraft_doc::proto::{Direction, Trigger};
use figcraft_engine::Session;
use serde_json::{Value, json};

use super::sim_parity_tests::{Do, Pair, add_one, button, ex, frame, navigate, on, open, rect, sheet, state_variables, t, variants};
use crate::present_tests::id;

/// The seeds walked, and the steps of each walk.
const WALKS: u64 = 24;
const STEPS: usize = 30;

/// A small generator (SplitMix64): the same seed is the same file and the same walk everywhere.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.roll() % n.max(1) as u64) as usize
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())].clone()
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

/// An interaction with an animation from the dice.
fn animated(s: &mut Session, d: &mut Dice, layer: NodeId, trigger: Value, actions: Value) {
    let actions = if actions.is_array() { actions } else { json!([actions]) };
    let transition = d.pick(&[
        json!({"type": "instant"}),
        json!({"type": "dissolve"}),
        json!({"type": "smartAnimate"}),
        json!({"type": "push", "direction": "left"}),
        json!({"type": "moveIn", "direction": "bottom"}),
    ]);
    let ms = d.pick(&[80, 300, 1200]);
    ex(s, "proto.interaction.add", json!({"id": layer, "trigger": trigger, "actions": actions, "transition": transition, "durationMs": ms}));
}

/// The parts of a file the actions name.
struct Parts {
    screens: Vec<NodeId>,
    sheets: Vec<NodeId>,
}

fn one_action(d: &mut Dice, parts: &Parts) -> Value {
    let label = json!({"type": "setVariable", "variable": "label", "value": d.pick(&["one", "two", "three"])});
    match d.below(12) {
        0..=3 => navigate(d.pick(&parts.screens)),
        4 | 5 => {
            let close = !d.one_in(3);
            open(d.pick(&parts.sheets), close)
        }
        6 => json!({"type": "swapOverlay", "dest": d.pick(&parts.sheets)}),
        7 => json!({"type": "closeOverlay"}),
        8 => json!({"type": "back"}),
        9 => json!({"type": "conditional", "blocks": [
            {"expression": "count >= 3", "actions": [navigate(d.pick(&parts.screens))]},
            {"actions": [label]},
        ]}),
        10 => label,
        _ => add_one(),
    }
}

fn some_actions(d: &mut Dice, parts: &Parts) -> Value {
    let n = d.pick(&[1, 1, 1, 2, 3]);
    Value::Array((0..n).map(|_| one_action(d, parts)).collect())
}

/// A file from the dice, and the screen it starts on.
fn file(d: &mut Dice) -> (Session, NodeId) {
    let mut s = Session::new();
    state_variables(&mut s);
    let screens: Vec<NodeId> = ["A", "B", "C"].iter().zip([0.0, 400.0, 800.0]).map(|(n, x)| frame(&mut s, n, x)).collect();
    let sheets: Vec<NodeId> = ["M1", "M2", "M3"].iter().zip([0.0, 200.0, 400.0]).map(|(n, x)| sheet(&mut s, n, x)).collect();
    let parts = Parts { screens, sheets };

    // A component whose variants change into each other, by clicks and, from the first, by one way
    // of touching: a click never leads to the variant that reacts to the pointer on it.
    let (set, v) = variants(&mut s, &["Idle", "Lit", "Chosen"]);
    let touch = d.pick(&["onHover", "onPress"]);
    for (k, from) in v.iter().enumerate() {
        if !d.one_in(3) {
            let to = d.pick(&v[1..]);
            animated(&mut s, d, *from, t("onClick"), json!([{"type": "changeTo", "dest": to}, add_one()]));
        }
        if k == 0 {
            animated(&mut s, d, *from, t(touch), json!({"type": "changeTo", "dest": v[1]}));
        }
    }

    for (k, screen) in parts.screens.iter().copied().enumerate() {
        let k = k as f64;
        // Places every screen may use: a layer there reacts to a button or a drag only.
        for (n, [x, y]) in [[20.0, 20.0], [100.0, 20.0], [180.0, 20.0], [20.0, 60.0], [100.0, 60.0], [180.0, 60.0]].into_iter().enumerate() {
            if d.one_in(4) {
                continue;
            }
            let layer = rect(&mut s, &format!("Tap {n}"), screen, x, y);
            let triggers = d.pick(&[&["onClick"][..], &["onClick"], &["onClick", "mouseUp"], &["mouseUp"], &["onDrag"]]);
            for trigger in triggers {
                let actions = if *trigger == "mouseUp" && triggers.len() > 1 { json!([add_one()]) } else { some_actions(d, &parts) };
                animated(&mut s, d, layer, t(trigger), actions);
            }
        }
        // A place of this screen's own for a layer that reacts to the pointer being there.
        let touched = rect(&mut s, "Touch", screen, 20.0 + 80.0 * k, 100.0);
        for trigger in d.pick(&[
            &["onHover"][..],
            &["onHover", "onClick"],
            &["onPress"],
            &["onPress", "onClick"],
            &["mouseEnter", "onClick"],
            &["mouseLeave"],
            &["mouseDown"],
        ]) {
            let actions = some_actions(d, &parts);
            animated(&mut s, d, touched, t(trigger), actions);
        }
        id(&ex(&mut s, "instance.create", json!({"component": set, "x": 400.0 * k + 20.0, "y": 270.0 + 45.0 * k, "parent": screen})));
        // A key and a delay: neither needs a place.
        if d.one_in(2) {
            let keyed = rect(&mut s, "Keyed", screen, 230.0, 360.0);
            let actions = some_actions(d, &parts);
            animated(&mut s, d, keyed, json!({"type": "keyPress", "key": "K"}), actions);
        }
        // Delays only lead on (to a later screen), so waiting always ends.
        if d.one_in(2) {
            let later: Vec<Value> = parts.screens.iter().skip(k as usize + 1).map(|s| navigate(*s)).chain([add_one()]).collect();
            let action = d.pick(&later);
            animated(&mut s, d, screen, json!({"type": "afterDelay", "ms": 50_000}), action);
        }
    }
    for (k, sheet) in parts.sheets.iter().copied().enumerate() {
        for (n, [x, y]) in [[10.0, 10.0], [80.0, 10.0], [10.0, 55.0], [80.0, 55.0]].into_iter().enumerate() {
            if !d.one_in(3) {
                let layer = rect(&mut s, &format!("Row {n}"), sheet, x, y);
                let actions = some_actions(d, &parts);
                animated(&mut s, d, layer, t("onClick"), actions);
            }
        }
        if k == 0 {
            let action = d.pick(&[add_one(), json!({"type": "closeOverlay"})]);
            animated(&mut s, d, sheet, json!({"type": "afterDelay", "ms": 60_000}), action);
        }
    }
    let start = parts.screens[0];
    (s, start)
}

/// What the viewer does next: something the screen offers, now and then something it doesn't.
/// `away`: the step before left the pointer on no layer. Only then is the window resized: that is
/// no step to the simulator, which ends a hover when the next step begins.
fn next(p: &mut Pair, d: &mut Dice, away: bool) -> Do {
    // The pointer is on a layer: as often as not it clicks there, if touching it didn't bring
    // something else up over it.
    if let Some((n, _)) = p.held.or(p.over)
        && p.player().hot.iter().any(|(id, _)| *id == n)
        && !d.one_in(3)
    {
        let doc = p.player().doc.as_ref().expect("the player has a document");
        let has: Vec<Trigger> = doc.node(n).map(|n| n.interactions.iter().map(|i| i.trigger.clone()).collect()).unwrap_or_default();
        if has.contains(&Trigger::OnClick) && (p.held.is_some() || !has.contains(&Trigger::OnPress)) {
            return Do::Click(n);
        }
    }
    // Else it goes elsewhere. Leaving the layer it is on (one it clicked on in place too) may take
    // back what hovering or pressing showed: choose from what is there then.
    p.rest();
    let player = p.player();
    let doc = player.doc.as_ref().expect("the player has a document");
    // A delay of the screen or an overlay that another overlay covers: a long wait would end it in
    // the player, for whom it then fires as the overlay closes (`proto_sim`'s "time isn't measured").
    let covered = p
        .shown()
        .iter()
        .rev()
        .skip(1)
        .any(|root| doc.node(*root).is_some_and(|n| n.interactions.iter().any(|i| matches!(i.trigger, Trigger::AfterDelay { .. }))));
    match d.below(12) {
        0 if !covered => return Do::Later,
        1 => return Do::Outside,
        2 => return Do::Key(Key::K, false),
        3 if away => return d.pick(&[Do::Resize(900.0, 700.0), Do::Resize(1440.0, 900.0), Do::Resize(700.0, 1000.0)]),
        _ => {}
    }
    let hot: Vec<NodeId> = player.hot.iter().map(|(id, _)| *id).collect();
    if hot.is_empty() {
        return if covered { Do::Outside } else { Do::Later };
    }
    let n = d.pick(&hot);
    let its = doc.node(n).map(|n| n.interactions.clone()).unwrap_or_default();
    let has = |t: Trigger| its.iter().any(|i| i.trigger == t);
    if has(Trigger::OnHover) {
        Do::Hover(n)
    } else if has(Trigger::OnPress) {
        Do::Press(n)
    } else if has(Trigger::MouseEnter) {
        Do::Enter(n)
    } else if has(Trigger::MouseLeave) {
        Do::Leave(n)
    } else if has(Trigger::MouseDown) {
        Do::Down(n)
    } else if let Some(drag) = its.iter().find(|i| i.trigger == Trigger::OnDrag) {
        // The way the animation goes, short enough to end on the layer.
        let (dx, dy) = match drag.transition.direction() {
            Some(Direction::Left) => (-14.0, 0.0),
            Some(Direction::Right) | None => (14.0, 0.0),
            Some(Direction::Top) => (0.0, -14.0),
            Some(Direction::Bottom) => (0.0, 14.0),
        };
        Do::Drag(n, dx, dy)
    } else if has(Trigger::MouseUp) && has(Trigger::OnClick) {
        Do::ClickWithMouseUp(n)
    } else if has(Trigger::MouseUp) {
        Do::Up(n)
    } else {
        Do::Click(n)
    }
}

#[test]
fn the_player_and_the_simulator_agree_wherever_a_walk_goes() {
    let mut went = std::collections::BTreeSet::new();
    let mut overlays = 0;
    for seed in 0..WALKS {
        let mut d = Dice(seed);
        let (mut s, start) = file(&mut d);
        // A viewer who asked for less motion gets the same prototype.
        if seed % 4 == 3 {
            ex(&mut s, "pref.reduceMotion", json!({"on": true}));
        }
        let mut p = Pair::new(format!("walk {seed}"), s, start);
        let mut away = true;
        for _ in 0..STEPS {
            let what = next(&mut p, &mut d, away);
            away = matches!(what, Do::Later | Do::Outside | Do::Key(..) | Do::Resize(..) | Do::Leave(_));
            went.insert(format!("{what:?}").split(['(', ' ']).next().unwrap_or_default().to_string());
            p.step(what);
            overlays = overlays.max(p.sim.overlays().len());
        }
    }
    // The walks went everywhere they can: none of this passes because it never happened.
    let all = ["Click", "ClickWithMouseUp", "Down", "Drag", "Enter", "Hover", "Key", "Later", "Leave", "Outside", "Press", "Resize", "Up"];
    assert_eq!(went.iter().map(String::as_str).collect::<Vec<_>>(), all);
    assert!(overlays >= 2, "overlays opened from overlays: {overlays}");
}

/// Two taps in quick succession at one place: the second lands on what the first brought up,
/// while it is still sliding in. That is a click on the new screen's layer, not a second click on
/// the button that is gone.
#[test]
fn a_double_tap_lands_on_the_next_screen() {
    let mut s = Session::new();
    let [a, b, c] = [("A", 0.0), ("B", 400.0), ("C", 800.0)].map(|(n, x)| frame(&mut s, n, x));
    let slow = |s: &mut Session, layer, dest| {
        let push = json!({"type": "push", "direction": "left"});
        let interaction = json!({"id": layer, "trigger": t("onClick"), "actions": [navigate(dest)], "transition": push, "durationMs": 1500});
        ex(s, "proto.interaction.add", interaction);
    };
    let first = rect(&mut s, "Next", a, 20.0, 20.0);
    slow(&mut s, first, b);
    let second = rect(&mut s, "Next", b, 20.0, 20.0);
    slow(&mut s, second, c);
    let mut p = Pair::new("a double tap", s, a);
    let at = p.hotspot(first);
    p.u.frame(vec![egui::Event::PointerMoved(at)]);
    for _ in 0..2 {
        p.pointer(at, true);
        p.pointer(at, false);
    }
    p.u.frames(2, Vec::new);
    assert!(p.player().anim.is_some(), "the animation still plays");
    p.sim_does(&Do::Click(first));
    p.sim_does(&Do::Click(second));
    p.agree("after two taps at one place");
    assert_eq!((p.screen(), p.sim.history()), (c, &[a, b][..]));
}

/// Dragging against the animation does nothing in the player. The simulator's drag has no
/// direction: it stands for the drag that works (`notModelled`: "drag direction").
#[test]
fn a_drag_the_wrong_way_is_the_players_alone() {
    let mut s = Session::new();
    let (a, b) = (frame(&mut s, "A", 0.0), frame(&mut s, "B", 400.0));
    let card = rect(&mut s, "Card", a, 100.0, 100.0);
    let push = json!({"type": "push", "direction": "left"});
    ex(&mut s, "proto.interaction.add", json!({"id": card, "trigger": t("onDrag"), "action": navigate(b), "transition": push, "durationMs": 300}));
    let mut p = Pair::new("a drag and its direction", s, a);
    p.player_does(&Do::Drag(card, 14.0, 0.0));
    assert_eq!(p.player().current, a, "to the right: nothing");
    p.agree("after a drag that does nothing, which the simulator isn't told");
    p.step(Do::Drag(card, -14.0, 0.0));
    assert_eq!(p.screen(), b);
}

/// A button below the fold: the player has to be scrolled to it, the simulator takes it by name.
/// After that they agree, and going back starts at the top on both.
#[test]
fn a_button_that_has_to_be_scrolled_to_does_the_same() {
    let mut s = Session::new();
    ex(&mut s, "proto.settings", json!({"device": "iPhone 16"}));
    let tall = |s: &mut Session, name: &str, x: f64| {
        id(&ex(
            s,
            "node.create",
            json!({"type": "frame", "name": name, "x": x, "y": 0, "width": 393, "height": 2000, "props": {"overflow": "vertical"}}),
        ))
    };
    let (a, b) = (tall(&mut s, "A", 0.0), tall(&mut s, "B", 500.0));
    let go = button(&mut s, "Go", a, [20.0, 1800.0], navigate(b));
    let back = button(&mut s, "Back", b, [20.0, 100.0], json!({"type": "back"}));
    let mut p = Pair::new("a button below the fold", s, a);
    let reachable = |p: &Pair| p.player().hot.iter().any(|(id, _)| *id == go);
    assert!(!reachable(&p), "it is below the screen");
    let middle = p.on_screen(196.0, 400.0);
    for _ in 0..12 {
        p.u.frame(vec![
            egui::Event::PointerMoved(middle),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                source: egui::MouseWheelSource::Wheel,
                delta: egui::vec2(0.0, -400.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        p.u.frames(10, Vec::new);
    }
    p.agree("scrolling changes no state");
    assert!(reachable(&p), "scrolled to");
    p.step(Do::Click(go));
    assert_eq!(p.screen(), b);
    p.step(Do::Click(back));
    assert!(p.screen() == a && !reachable(&p), "back on A, at its top");
}

/// The pointer stays where it clicked. When the next screen has a layer there that reacts to
/// being hovered, the player reacts at once; the simulator knows no positions, and hovers only
/// when a step says so.
#[test]
fn difference_a_layer_that_comes_up_under_a_resting_pointer_reacts() {
    let mut s = Session::new();
    let (a, b) = (frame(&mut s, "A", 0.0), frame(&mut s, "B", 400.0));
    state_variables(&mut s);
    let go = button(&mut s, "Go", a, [20.0, 20.0], navigate(b));
    let under = rect(&mut s, "Under", b, 20.0, 20.0);
    on(&mut s, under, t("mouseEnter"), add_one());
    let mut p = Pair::new("a layer under a resting pointer", s, a);
    p.player_does(&Do::Click(go));
    p.sim_does(&Do::Click(go));
    assert_eq!((p.player().current, p.screen()), (b, b));
    assert_eq!(p.count(), None, "the simulator: nothing entered it");
    // A step that says the pointer is there brings them together again.
    p.sim_does(&Do::Enter(under));
    p.agree("once the simulator is told of the pointer");
    assert_eq!(p.count(), Some(1.0));

    // The same for the variant a click brings up while the hover of the one before shows.
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let (set, v) = variants(&mut s, &["Off", "On", "Warm", "Near"]);
    on(&mut s, v[0], t("onHover"), json!({"type": "changeTo", "dest": v[3]}));
    on(&mut s, v[3], t("onClick"), json!({"type": "changeTo", "dest": v[1]}));
    on(&mut s, v[1], t("onHover"), json!({"type": "changeTo", "dest": v[2]}));
    let switch = id(&ex(&mut s, "instance.create", json!({"component": set, "x": 20.0, "y": 20.0, "parent": a})));
    let mut p = Pair::new("a variant under a resting pointer", s, a);
    p.run([Do::Hover(switch)]);
    p.player_does(&Do::Click(switch));
    p.player_lingers();
    p.sim_does(&Do::Click(switch));
    assert_eq!((changed(&p), p.sim.state().variants[0].component), (Some(v[2]), v[1]));
}

/// The component the first instance the player changed shows now.
fn changed(p: &Pair) -> Option<NodeId> {
    super::sim_parity_tests::player_facts(p.player()).variants.first().map(|(_, component)| *component)
}

/// Reduced motion: nothing animates, not a screen, an overlay opening or closing, nor a scroll,
/// also when it is turned on in the middle of one. The prototype goes to the same places, the bar
/// says that animations are off, and the file still has them.
#[test]
fn reduced_motion_plays_the_prototype_without_its_animations() {
    let slow = |s: &mut Session, layer: NodeId, action: Value| {
        let transition = json!({"type": "push", "direction": "left"});
        ex(s, "proto.interaction.add", json!({"id": layer, "trigger": t("onClick"), "action": action, "transition": transition, "durationMs": 3000}));
    };
    for from_the_start in [true, false] {
        let mut s = Session::new();
        let (a, b, menu) = (frame(&mut s, "A", 0.0), frame(&mut s, "B", 400.0), sheet(&mut s, "Menu", 0.0));
        let [go, back, show] = [("Go", a, 20.0), ("Back", b, 20.0), ("Open", a, 100.0)].map(|(n, on, x)| rect(&mut s, n, on, x, 20.0));
        slow(&mut s, go, navigate(b));
        slow(&mut s, back, json!({"type": "back"}));
        slow(&mut s, show, open(menu, true));
        let mut p = Pair::new("reduced motion", s, a);
        let file = serde_json::to_value(p.u.app.session.doc().unwrap()).unwrap();
        if !from_the_start {
            p.step(Do::Click(go));
            assert!(p.player().anim.is_some(), "it slides in for 3 seconds");
        }
        p.u.run("pref.reduceMotion", json!({"on": true}));
        assert!(p.player().anim.is_none(), "over at once");
        if from_the_start {
            p.step(Do::Click(go));
        }
        assert!(p.screen() == b && p.player().anim.is_none());
        p.step(Do::Click(back));
        assert!(p.screen() == a && p.player().anim.is_none(), "nor does going back play the way in backwards");
        p.step(Do::Click(show));
        assert!(p.player().overlays.iter().all(|o| o.dur == 0.0));
        p.step(Do::Outside);
        assert!(p.player().closing.is_empty(), "it closes at once too");
        assert_eq!(p.u.app.inspect()["presenter"]["reducedMotion"], json!(true));
        assert_eq!(serde_json::to_value(p.u.app.session.doc().unwrap()).unwrap(), file, "the file keeps its animations");
    }
}
