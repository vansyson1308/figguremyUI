//! The hit test and the finger: `figcraft_engine::proto_hit` says which layer takes a click at a
//! point, and here the player gets a real pointer (move, button down, button up, through egui,
//! headless) at that same point. They must name the same layer over whole screens, point by point,
//! whatever covers, clips, scrolls, turns or fixes the layers there.

use std::collections::HashMap;

use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use figcraft_doc::design::{Gesture, StepAction};
use figcraft_doc::{NodeId, VariableValue};
use figcraft_engine::Session;
use figcraft_engine::proto_hit::{self, Detail, Look, Reason, Verdict};
use figcraft_engine::proto_sim::Sim;
use serde_json::{Value, json};

use super::Presenter;
use crate::present_tests::{Ui as Harness, id};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn screen(s: &mut Session, name: &str, x: f64, [w, h]: [f64; 2]) -> NodeId {
    id(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": w, "height": h, "name": name})))
}

fn container(s: &mut Session, name: &str, parent: NodeId, [x, y, w, h]: [f64; 4], props: Value) -> NodeId {
    let f = id(&ex(s, "frame.create", json!({"x": x, "y": y, "width": w, "height": h, "parent": parent, "name": name})));
    if props != json!({}) {
        ex(s, "node.set", json!({"id": f, "props": props}));
    }
    f
}

fn block(s: &mut Session, name: &str, parent: NodeId, [x, y, w, h]: [f64; 4]) -> NodeId {
    id(&ex(s, "shape.rectangle", json!({"x": x, "y": y, "width": w, "height": h, "parent": parent, "props": {"name": name}})))
}

fn click(s: &mut Session, layer: NodeId, actions: Value) {
    ex(s, "proto.interaction.add", json!({"id": layer, "trigger": {"type": "onClick"}, "actions": actions, "transition": {"type": "instant"}}));
}

/// A click on `layer` writes the layer's id down and changes nothing else, so one run can press
/// a whole screen.
fn reports(s: &mut Session, layer: NodeId) {
    if s.doc().unwrap().variables.variables.is_empty() {
        ex(s, "variable.createCollection", json!({"name": "State"}));
        for (name, kind, value) in [("taken", "string", json!("")), ("count", "number", json!(0))] {
            ex(s, "variable.create", json!({"collection": "State", "name": name, "type": kind, "value": value}));
        }
    }
    let actions = json!([
        {"type": "setVariable", "variable": "taken", "value": layer.to_string()},
        {"type": "setVariable", "variable": "count", "expression": "count + 1"},
    ]);
    click(s, layer, actions);
}

fn button(s: &mut Session, name: &str, parent: NodeId, at: [f64; 4]) -> NodeId {
    let b = block(s, name, parent, at);
    reports(s, b);
    b
}

/// The player open on a file, and the simulator in the same state.
struct Finger {
    u: Harness,
    sim: Sim,
}

impl Finger {
    fn new(s: Session, start: NodeId) -> Finger {
        let mut u = Harness::new(s);
        u.run("proto.present", json!({"start": start}));
        u.frames(2, Vec::new);
        let sim = Sim::new(u.app.session.doc().unwrap(), start).unwrap();
        Finger { u, sim }
    }

    fn player(&self) -> &Presenter {
        self.u.app.ui.present.as_ref().expect("the presenter is open")
    }

    /// Where the point `(x, y)` of the screen that shows the prototype is in the window: the
    /// device's screen when there is one, else the frame.
    fn at(&self, x: f64, y: f64) -> Pos2 {
        let p = self.player();
        let (_, place, clip) = p.shown.expect("the player drew a frame");
        let doc = p.doc.as_ref().expect("the player has a document");
        let from = if super::scroll::page_settings(doc, p.current).device().is_some() {
            clip.min
        } else {
            let b = doc.world_bounds(p.current).expect("the screen has bounds");
            place.pt(b.x0, b.y0)
        };
        from + vec2((x * place.scale) as f32, (y * place.scale) as f32)
    }

    fn scroll(&mut self, to: HashMap<NodeId, (f64, f64)>) {
        let p = self.u.app.ui.present.as_mut().expect("the presenter is open");
        p.scroll = to;
        p.rev += 1;
        self.u.frames(2, Vec::new);
    }

    fn press(&mut self, x: f64, y: f64) {
        let at = self.at(x, y);
        self.u.frame(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            self.u.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }
    }

    /// `count` and `taken` as the player has them.
    fn written(&self) -> (f64, String) {
        let p = self.player();
        let doc = p.design.as_ref().expect("the player has a document");
        let read = |name: &str| {
            let v = doc.variables.variables.iter().find(|v| v.name == name).expect("the variable exists");
            doc.variables.resolve(&v.id, &doc.modes_for(p.current)).expect("it has a value")
        };
        match (read("count"), read("taken")) {
            (VariableValue::Number(n), VariableValue::String(s)) => (n, s),
            other => panic!("{other:?}"),
        }
    }

    /// The layer whose click ran when the pointer pressed `(x, y)`.
    fn taker(&mut self, x: f64, y: f64) -> Option<String> {
        let before = self.written().0;
        self.press(x, y);
        let (count, taken) = self.written();
        (count > before).then_some(taken)
    }

    /// Presses every point of a `cols` × `rows` grid over the `w` × `h` screen and holds the hit
    /// test to what the pointer did. Returns how many points each layer took.
    fn sweep(&mut self, what: &str, [w, h]: [f64; 2], look: &Look, [cols, rows]: [usize; 2]) -> std::collections::BTreeMap<String, usize> {
        let mut took = std::collections::BTreeMap::new();
        for (i, j) in (0..rows).flat_map(|j| (0..cols).map(move |i| (i, j))) {
            // Off the whole units, so no point is on an edge.
            let (x, y) = ((i as f64 + 0.43) * w / cols as f64, (j as f64 + 0.57) * h / rows as f64);
            let finger = self.taker(x, y);
            let r = proto_hit::receiver_at(&self.sim, (x, y), Gesture::Click, look).expect("the screen has a size");
            let probe = (r["does"] == "reacts").then(|| id_text(&r["receiver"]["id"]));
            assert_eq!(finger, probe, "{what}: at ({x:.1}, {y:.1}) the pointer (left) and the hit test (right) disagree: {r}");
            *took.entry(finger.unwrap_or_default()).or_insert(0) += 1;
        }
        took
    }
}

fn id_text(v: &Value) -> String {
    figcraft_engine::params::id_of(v).expect("a layer id").to_string()
}

/// The defect this exists for, with a pointer: the scenario step "click Continue" reaches the
/// next screen, a finger on the middle of Continue doesn't; after the notice is moved with an
/// ordinary edit, it does.
#[test]
fn a_covered_button_works_by_name_and_not_under_the_pointer() {
    let mut s = Session::new();
    let (a, b) = (screen(&mut s, "A", 0.0, [300.0, 400.0]), screen(&mut s, "B", 400.0, [300.0, 400.0]));
    let go = block(&mut s, "Continue", a, [50.0, 320.0, 200.0, 48.0]);
    click(&mut s, go, json!([{"type": "navigate", "dest": b}]));
    let notice = button(&mut s, "Notice", a, [20.0, 280.0, 260.0, 110.0]);
    let step = StepAction::Gesture { node: go, gesture: Gesture::Click };
    let try_it = |s: Session| {
        let mut f = Finger::new(s, a);
        let hit = proto_hit::probe(&f.sim, go, Gesture::Click, None, &Look::default(), Detail::Full);
        f.sim.step(&step);
        let [x, y] = hit.tested[0].screen;
        f.press(x, y);
        (f.sim.screen(), f.player().current, hit, f)
    };
    let (by_name, by_pointer, hit, f) = try_it(s);
    assert_eq!((by_name, by_pointer), (b, a), "the step passes, the pointer stays");
    assert_eq!((hit.verdict, hit.reason), (Verdict::Contradicted, Reason::Covered));
    assert_eq!((hit.blockers[0].layer.id, f.written().1), (notice, notice.to_string()), "the layer named is the one that took the press");
    // The repair is an ordinary edit.
    let mut s = f.u.app.session;
    ex(&mut s, "node.set", json!({"id": notice, "props": {"y": 40}}));
    let (by_name, by_pointer, hit, _) = try_it(s);
    assert_eq!((by_name, by_pointer, hit.verdict, hit.reason), (b, b, Verdict::Verified, Reason::Reached));
}

/// Cover, partial cover, pass-through, a turned layer, nested clipping, a card with a button,
/// overlapping children stacked first-on-top: every point of the screen, without a device.
#[test]
fn every_point_of_a_crowded_screen_goes_to_the_layer_the_hit_test_names() {
    let mut s = Session::new();
    let size = [300.0, 400.0];
    let a = screen(&mut s, "A", 0.0, size);
    button(&mut s, "Covered", a, [20.0, 20.0, 100.0, 40.0]);
    button(&mut s, "Cover", a, [10.0, 10.0, 120.0, 60.0]);
    button(&mut s, "Partly", a, [150.0, 20.0, 120.0, 40.0]);
    button(&mut s, "Badge", a, [190.0, 10.0, 40.0, 60.0]);
    let under = button(&mut s, "Under art", a, [20.0, 90.0, 100.0, 40.0]);
    block(&mut s, "Art", a, [10.0, 80.0, 120.0, 60.0]);
    let turned = button(&mut s, "Turned", a, [180.0, 90.0, 80.0, 20.0]);
    ex(&mut s, "node.set", json!({"id": turned, "props": {"rotation": 30}}));
    let outer = container(&mut s, "Outer", a, [20.0, 160.0, 120.0, 60.0], json!({"clip": true}));
    let inner = container(&mut s, "Inner", outer, [0.0, 0.0, 200.0, 200.0], json!({"clip": true}));
    button(&mut s, "Cut", inner, [10.0, 40.0, 180.0, 40.0]);
    button(&mut s, "Gone", inner, [10.0, 90.0, 100.0, 40.0]);
    let card = container(&mut s, "Card", a, [160.0, 170.0, 120.0, 90.0], json!({}));
    reports(&mut s, card);
    button(&mut s, "On card", card, [30.0, 30.0, 50.0, 30.0]);
    let row = container(&mut s, "Row", a, [20.0, 280.0, 200.0, 60.0], json!({}));
    let first = button(&mut s, "First", row, [0.0, 0.0, 100.0, 40.0]);
    let second = button(&mut s, "Second", row, [100.0, 0.0, 100.0, 40.0]);
    ex(&mut s, "node.set", json!({"id": row, "props": {"layoutMode": "HORIZONTAL", "gap": -40, "padding": 0}}));
    let took = Finger::new(s, a).sweep("crowded", size, &Look::default(), [24, 32]);
    for l in [under, first, second, card, turned] {
        assert!(took.contains_key(&l.to_string()), "{l} was pressed somewhere: {took:?}");
    }
}

/// A phone smaller than the frame, scrolled, with a bar fixed to its end and a list that scrolls
/// in it; then an overlay open over it.
#[test]
fn a_scrolled_screen_with_a_fixed_bar_and_an_open_overlay_agree_too() {
    let mut s = Session::new();
    let (size, view) = ([300.0, 700.0], [300.0, 360.0]);
    let a = screen(&mut s, "A", 0.0, size);
    ex(&mut s, "proto.settings", json!({"device": "Custom size", "width": view[0], "height": view[1]}));
    for k in 0..9 {
        button(&mut s, &format!("Row {k}"), a, [20.0, 20.0 + 75.0 * f64::from(k), 120.0, 50.0]);
    }
    let list = container(&mut s, "List", a, [160.0, 200.0, 120.0, 120.0], json!({"clip": true, "overflow": "vertical"}));
    for k in 0..5 {
        button(&mut s, &format!("Item {k}"), list, [10.0, 10.0 + 60.0 * f64::from(k), 100.0, 40.0]);
    }
    let bar = button(&mut s, "Bar", a, [0.0, 640.0, 300.0, 60.0]);
    ex(&mut s, "node.set", json!({"id": bar, "props": {"scrollPosition": "fixed", "constraints": {"vertical": "bottom"}}}));
    let sheet = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 900, "width": 160, "height": 120, "name": "Sheet"})));
    button(&mut s, "OK", sheet, [20.0, 60.0, 100.0, 40.0]);
    let open = block(&mut s, "Open", a, [160.0, 20.0, 100.0, 40.0]);
    click(&mut s, open, json!([{"type": "openOverlay", "dest": sheet, "position": "bottomRight", "closeOnOutside": false}]));

    let mut f = Finger::new(s, a);
    // `Open` would change the state, so the sweeps of the bare screen stay below it.
    for (at, inside) in [(150.0, 0.0), (340.0, 90.0)] {
        f.scroll([(a, (0.0, at)), (list, (0.0, inside))].into());
        let look = Look { viewport: None, scroll: Some(f.player().scroll.clone()) };
        let took = f.sweep(&format!("scrolled to {at}"), view, &look, [15, 24]);
        assert!(took.contains_key(&bar.to_string()), "the bar keeps to the screen: {took:?}");
    }
    f.scroll(HashMap::new());
    let hit = proto_hit::probe(&f.sim, open, Gesture::Click, None, &Look::default(), Detail::Full);
    let [x, y] = hit.tested[0].screen;
    f.press(x, y);
    f.sim.step(&StepAction::Gesture { node: open, gesture: Gesture::Click });
    assert_eq!((f.player().overlays.len(), f.sim.overlays().len()), (1, 1), "the overlay opened under the pointer: {hit:?}");
    f.u.frames(40, Vec::new);
    let took = f.sweep("with an overlay", view, &Look::default(), [15, 24]);
    assert_eq!(took.len(), 2, "only its button takes a click: {took:?}");
}
