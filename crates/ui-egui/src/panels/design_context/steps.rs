//! Writing a scenario by hand: its steps (what the person does, on which layer, and what should
//! be true after it), picked on the canvas, and the repair of a scenario whose layer was deleted.
//! Every edit is one of the engine's `proto.scenario.*` commands, checked by the engine.

use egui::Ui;
use figcraft_doc::design::{Expect, Gesture, Scenario, Step, StepAction, TextExpect, VariantExpect};
use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::proto_verify::{missing_layers, step_target, value_from_text, variable_names};
use serde_json::{Value, json};

use super::flow::{layer, step_text};
use super::{Cx, Form, FormEnd, FormKind, act, body, choice, draft, flow_row, form_end, go_to, link, quiet, strong, text_button};
use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::widgets;

/// Where in a scenario the open form writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// A step of its own after the last.
    New,
    Step(usize),
    /// What must hold after the last step.
    End,
}

/// What a step does, as the form offers it: a gesture on a layer, or one of the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    On(Gesture),
    Key,
    Wait,
    Outside,
    Set,
}

const DOES: [(Does, &str); 12] = [
    (Does::On(Gesture::Click), tr_noop("Click")),
    (Does::On(Gesture::Hover), tr_noop("Hover")),
    (Does::On(Gesture::Press), tr_noop("Press and hold")),
    (Does::On(Gesture::Drag), tr_noop("Drag")),
    (Does::Key, tr_noop("Press a key")),
    (Does::Wait, tr_noop("Wait")),
    (Does::Outside, tr_noop("Click outside")),
    (Does::Set, tr_noop("Fill in a value")),
    // Rarely needed: offered when asked for, or when the step is one.
    (Does::On(Gesture::MouseEnter), tr_noop("Pointer onto")),
    (Does::On(Gesture::MouseLeave), tr_noop("Pointer off")),
    (Does::On(Gesture::MouseDown), tr_noop("Button down")),
    (Does::On(Gesture::MouseUp), tr_noop("Button up")),
];
const COMMON: usize = 8;

/// One thing that must be true, as the form lists it.
#[derive(Clone, Debug, PartialEq)]
enum Check {
    Screen(NodeId),
    /// The overlays open, bottom first (none: no overlay is open).
    Overlays(Vec<NodeId>),
    Shows(NodeId),
    Hidden(NodeId),
    Text(TextExpect),
    Variable(String, Value),
    Variant(VariantExpect),
    End(bool),
}

/// The kinds of check the form can add.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CheckKind {
    Screen,
    Overlay,
    NoOverlay,
    Shows,
    Hidden,
    Text,
    Variable,
    Variant,
}

const KINDS: [(CheckKind, &str); 8] = [
    (CheckKind::Screen, tr_noop("The screen")),
    (CheckKind::Overlay, tr_noop("An open overlay")),
    (CheckKind::NoOverlay, tr_noop("No overlay is open")),
    (CheckKind::Shows, tr_noop("A layer shows")),
    (CheckKind::Hidden, tr_noop("A layer doesn't show")),
    (CheckKind::Text, tr_noop("What a text says")),
    (CheckKind::Variable, tr_noop("A value")),
    (CheckKind::Variant, tr_noop("A variant")),
];

fn checks(e: &Expect) -> Vec<Check> {
    let mut out: Vec<Check> = e.screen.map(Check::Screen).into_iter().collect();
    out.extend(e.overlays.clone().map(Check::Overlays));
    out.extend(e.visible.iter().copied().map(Check::Shows));
    out.extend(e.hidden.iter().copied().map(Check::Hidden));
    out.extend(e.text.iter().cloned().map(Check::Text));
    out.extend(e.variables.iter().map(|(k, v)| Check::Variable(k.clone(), v.clone())));
    out.extend(e.variants.iter().cloned().map(Check::Variant));
    out.extend(e.end_state.map(Check::End));
    out
}

/// [`checks`] put together again. A second check of a kind an expectation holds once (the screen,
/// the overlays, one variable) replaces the first.
fn expect_of(list: &[Check]) -> Expect {
    let mut e = Expect::default();
    for c in list.iter().cloned() {
        match c {
            Check::Screen(id) => e.screen = Some(id),
            Check::Overlays(ids) => e.overlays = Some(ids),
            Check::Shows(id) => e.visible.push(id),
            Check::Hidden(id) => e.hidden.push(id),
            Check::Text(t) => e.text.push(t),
            Check::Variable(name, v) => {
                e.variables.insert(name, v);
            }
            Check::Variant(v) => e.variants.push(v),
            Check::End(on) => e.end_state = Some(on),
        }
    }
    e
}

fn check_text(cx: &Cx, c: &Check) -> String {
    let on = |key: &str, id: NodeId| trf(key, &[("layer", &layer(cx, id))]);
    match c {
        Check::Screen(id) => on(tr_noop("The screen is {layer}"), *id),
        Check::Overlays(ids) if ids.is_empty() => tr("No overlay is open").to_string(),
        Check::Overlays(ids) => {
            let names: Vec<String> = ids.iter().map(|id| layer(cx, *id)).collect();
            trf("Open over the screen: {layers}", &[("layers", &names.join(", "))])
        }
        Check::Shows(id) => on(tr_noop("{layer} shows"), *id),
        Check::Hidden(id) => on(tr_noop("{layer} doesn't show"), *id),
        Check::Text(t) => match (&t.equals, &t.contains) {
            (Some(text), _) => trf("{layer} says “{text}”", &[("layer", &layer(cx, t.node)), ("text", text)]),
            (None, text) => trf("{layer} has “{text}” in it", &[("layer", &layer(cx, t.node)), ("text", &text.as_deref().unwrap_or_default())]),
        },
        Check::Variable(name, v) => {
            let v = v.as_str().map_or_else(|| v.to_string(), str::to_string);
            trf("{variable} is {value}", &[("variable", name), ("value", &v)])
        }
        Check::Variant(v) => trf("{layer} is in its variant {variant}", &[("layer", &layer(cx, v.instance)), ("variant", &v.variant)]),
        Check::End(true) => tr("The flow may end here").to_string(),
        Check::End(false) => tr("The flow doesn't end here").to_string(),
    }
}

/// What an expectation asks for, a line each.
pub(super) fn expect_lines(cx: &Cx, e: &Expect) -> Vec<String> {
    checks(e).iter().map(|c| check_text(cx, c)).collect()
}

/// A step being written.
pub(crate) struct StepDraft {
    does: Does,
    node: Option<NodeId>,
    key: String,
    variable: String,
    value: String,
    checks: Vec<Check>,
    /// The check being added, its layer, and the text it needs (what is said, a value, a variant).
    adding: Option<(CheckKind, Option<NodeId>, String)>,
    more: bool,
    /// The keyboard goes back to the button a pick on the canvas began with.
    refocus: bool,
    /// The step as it was when the form opened: saving over another one is refused.
    was: Option<Step>,
}

impl StepDraft {
    fn new(action: Option<&StepAction>, expect: &Expect) -> StepDraft {
        let mut d = StepDraft {
            does: Does::On(Gesture::Click),
            node: None,
            key: String::new(),
            variable: String::new(),
            value: String::new(),
            checks: checks(expect),
            adding: None,
            more: false,
            refocus: false,
            was: None,
        };
        match action {
            Some(StepAction::Gesture { node, gesture }) => (d.does, d.node) = (Does::On(*gesture), Some(*node)),
            Some(StepAction::Key { key }) => (d.does, d.key) = (Does::Key, key.clone()),
            Some(StepAction::Wait) => d.does = Does::Wait,
            Some(StepAction::ClickOutside) => d.does = Does::Outside,
            Some(StepAction::SetVariable { variable, value }) => {
                d.does = Does::Set;
                d.variable = variable.clone();
                d.value = value.as_str().map_or_else(|| value.to_string(), str::to_string);
            }
            None => {}
        }
        d
    }

    /// What the step does, as commands take it; the engine says what is missing.
    fn action(&self, cx: &Cx) -> Value {
        match self.does {
            Does::On(gesture) => json!({"type": "gesture", "gesture": gesture, "node": self.node}),
            Does::Key => json!({"type": "key", "key": self.key.trim()}),
            Does::Wait => json!({"type": "wait"}),
            Does::Outside => json!({"type": "clickOutside"}),
            Does::Set => json!({"type": "setVariable", "variable": self.variable, "value": value_from_text(&cx.doc, &self.variable, &self.value)}),
        }
    }

    fn gesture(&self) -> Gesture {
        match self.does {
            Does::On(g) => g,
            _ => Gesture::Click,
        }
    }
}

/// What a click on the canvas chooses a layer for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickFor {
    Target,
    Check,
    /// The screen a scenario starts on.
    Start,
    /// The layer that took the place of one that is gone.
    Repair(NodeId),
}

/// A layer being chosen on the canvas.
pub(crate) struct Picking {
    uid: u64,
    what: PickFor,
    /// The layer under the pointer, and what a click there would choose.
    hover: Option<(NodeId, NodeId)>,
}

/// The pick going on, while what it is for is still there.
fn picking(app: &FigApp) -> Option<&Picking> {
    let c = &app.ui.context;
    let p = c.picking.as_ref().filter(|p| c.open && super::front(app) == Some(p.uid))?;
    (matches!(p.what, PickFor::Repair(_)) || c.form.as_ref().is_some_and(|f| matches!(f.kind, FormKind::Step(..) | FormKind::Scenario(_))))
        .then_some(p)
}

/// What the canvas outlines while a layer is being chosen.
pub(crate) fn picked_over(app: &FigApp) -> Option<NodeId> {
    picking(app)?.hover.map(|(_, id)| id)
}

/// Whether the next click on the canvas chooses a layer.
pub(crate) fn is_picking(app: &FigApp) -> bool {
    picking(app).is_some()
}

/// Stop choosing on the canvas; whether that was going on.
pub(crate) fn cancel(app: &mut FigApp) -> bool {
    let on = is_picking(app);
    if app.ui.context.picking.take().is_some()
        && let Some(d) = app.ui.context.form.as_mut().and_then(|f| f.step.as_mut())
    {
        d.refocus = true;
    }
    on
}

/// The layer chosen by pointing at `leaf`: the one that reacts for a step, the screen for the
/// screen or an overlay, the instance for a variant, else `leaf` itself.
fn chosen(app: &FigApp, what: PickFor, leaf: NodeId) -> Option<NodeId> {
    let doc = app.session.doc().ok()?;
    let step = app.ui.context.form.as_ref().and_then(|f| f.step.as_ref());
    match what {
        PickFor::Target => Some(step_target(doc, leaf, step.map_or(Gesture::Click, |d| d.gesture()))),
        PickFor::Repair(gone) => Some(repaired(doc, gone, leaf)),
        PickFor::Start => doc.top_level_frame(leaf),
        PickFor::Check => match step.and_then(|d| d.adding.as_ref()).map(|(k, ..)| *k)? {
            CheckKind::Screen | CheckKind::Overlay => doc.top_level_frame(leaf),
            CheckKind::Variant => {
                std::iter::once(leaf).chain(doc.ancestors(leaf)).find(|id| doc.node(*id).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. })))
            }
            _ => Some(leaf),
        },
    }
}

/// The canvas while a layer is being chosen: what is under the pointer is outlined, and a click
/// chooses it.
pub(crate) fn canvas(app: &mut FigApp, ctx: &egui::Context, over: bool, at: figcraft_geom::Point) {
    let Some(what) = picking(app).map(|p| p.what).filter(|_| over) else { return };
    let leaf = app.session.ds().ok().and_then(|ds| {
        let tol = 4.0 / ds.view.zoom.max(1e-6);
        ds.doc.hit_test(ds.page, at, tol, Some(&figcraft_engine::booleans::result_outline(&ds.doc, &[])))
    });
    let known = app.ui.context.picking.as_ref().and_then(|p| p.hover).filter(|(l, _)| Some(*l) == leaf);
    let hover = known.or_else(|| leaf.and_then(|l| Some((l, chosen(app, what, l)?))));
    if let Some(p) = app.ui.context.picking.as_mut() {
        p.hover = hover;
    }
    ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
    if ctx.input(|i| i.pointer.primary_clicked())
        && let Some((_, id)) = hover
    {
        take(app, what, id);
    }
}

/// Layer `id` was chosen for `what`.
fn take(app: &mut FigApp, what: PickFor, id: NodeId) {
    app.ui.context.picking = None;
    if let PickFor::Repair(gone) = what {
        act(app, "scenarios", "proto.scenario.retarget", json!({"from": gone, "to": id}));
        return;
    }
    if what == PickFor::Start {
        if let Some(f) = app.ui.context.form.as_mut() {
            f.node = Some(id);
        }
        return;
    }
    let text = match app.session.doc().ok().and_then(|d| d.node(id)).map(|n| &n.kind) {
        Some(NodeKind::Text(t)) => t.characters.clone(),
        _ => String::new(),
    };
    let Some(d) = app.ui.context.form.as_mut().and_then(|f| f.step.as_mut()) else { return };
    d.refocus = true;
    match (what, d.adding.as_mut()) {
        (PickFor::Check, Some((kind, node, said))) => {
            *node = Some(id);
            if *kind == CheckKind::Text {
                *said = text;
            }
        }
        _ => d.node = Some(id),
    }
}

/// The bar over the canvas while a layer is being chosen: what to do, and the way out.
pub(crate) fn banner(app: &mut FigApp, ctx: &egui::Context, canvas: egui::Rect) {
    if !is_picking(app) {
        return;
    }
    let stop = widgets::canvas_banner(ctx, egui::Id::unique("scenario_pick_banner"), canvas, |ui| {
        let t = crate::theme::Tokens::get(ui.ctx());
        ui.label(egui::RichText::new(tr("Click the layer on the canvas. Esc cancels.")).font(crate::theme::regular(11.0)).color(t.text));
        widgets::button(ui, tr("Cancel"), false, true).clicked()
    });
    if stop {
        cancel(app);
    }
}

/// The row that chooses a layer: on the canvas, or the one that is selected (which the keyboard
/// reaches too, through the Layers list). The layer chosen by the selection.
fn choose_layer(app: &mut FigApp, ui: &mut Ui, cx: &Cx, what: PickFor, refocus: bool) -> Option<NodeId> {
    let on = picking(app).is_some_and(|p| p.what == what);
    let mut out = None;
    flow_row(ui, |ui| {
        let pick = text_button(ui, if on { tr("Stop picking") } else { tr("Pick on the canvas") }, false);
        if refocus {
            pick.request_focus();
        }
        if pick.clicked() {
            if on {
                cancel(app);
            } else {
                app.ui.context.picking = Some(Picking { uid: cx.uid, what, hover: None });
            }
        }
        if let [one] = cx.selection.as_slice()
            && text_button(ui, tr("Use the selected layer"), false).on_hover_text(cx.name(*one).unwrap_or_default()).clicked()
        {
            app.ui.context.picking = None;
            out = Some(*one);
        }
    });
    out
}

/// The layers scenarios name that are gone, and the way to say what took their place. Nothing is
/// guessed: a layer of the same name may be another one.
pub(super) fn repairs(app: &mut FigApp, ui: &mut Ui, cx: &Cx, s: &Scenario) {
    let gone = missing_layers(&cx.doc, s);
    let mut ids: Vec<NodeId> = gone.iter().map(|(_, id)| *id).collect();
    ids.dedup();
    let mut seen = Vec::new();
    for id in ids {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let places = gone.iter().filter(|(_, g)| *g == id).count();
        ui.add_space(4.0);
        strong(ui, &trf("A layer this scenario uses is gone ({id}).", &[("id", &id)]));
        quiet(ui, &trn("It is named in {n} places. Choose the layer that took its place; every scenario that named it follows.", places, &[]));
        ui.add_space(2.0);
        if let Some(to) = choose_layer(app, ui, cx, PickFor::Repair(id), false) {
            take(app, PickFor::Repair(id), to);
        }
    }
}

/// The layer a click on `leaf` puts in the place of `gone`: a screen where a scenario starts
/// with it, or names it as a screen or an overlay, else the layer that reacts to a click there.
fn repaired(doc: &figcraft_doc::Document, gone: NodeId, leaf: NodeId) -> NodeId {
    let screen = |e: &Expect| e.screen == Some(gone) || e.overlays.iter().flatten().any(|id| *id == gone);
    let as_screen = doc.design.scenarios.iter().any(|s| s.start == gone || screen(&s.expect) || s.steps.iter().any(|x| screen(&x.expect)));
    if as_screen { doc.top_level_frame(leaf).unwrap_or(leaf) } else { step_target(doc, leaf, Gesture::Click) }
}

/// The small buttons at a step: edit, earlier, later, duplicate, remove.
pub(super) fn step_buttons(app: &mut FigApp, ui: &mut Ui, s: &Scenario, i: usize) {
    let n = i + 1;
    let named = |key: &str| trf(key, &[("step", &n)]);
    let run = |app: &mut FigApp, cmd: &str, mut p: Value| {
        p["id"] = json!(s.id);
        p["index"] = json!(i);
        act(app, &s.id, cmd, p);
    };
    flow_row(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if text_button(ui, tr("Edit"), false).on_hover_text(named(tr_noop("Edit step {step}"))).clicked() {
            open(app, s, Place::Step(i));
        }
        if i > 0 && icons::button(ui, Icon::ChevronUp, 24.0, false, &named(tr_noop("Move step {step} earlier"))).clicked() {
            run(app, "proto.scenario.step.move", json!({"to": i - 1}));
        }
        if n < s.steps.len() && icons::button(ui, Icon::Chevron, 24.0, false, &named(tr_noop("Move step {step} later"))).clicked() {
            run(app, "proto.scenario.step.move", json!({"to": n}));
        }
        if icons::button(ui, Icon::Plus, 24.0, false, &named(tr_noop("Duplicate step {step}"))).clicked() {
            run(app, "proto.scenario.step.duplicate", json!({}));
        }
        if icons::button(ui, Icon::Close, 24.0, false, &named(tr_noop("Remove step {step}"))).clicked() {
            run(app, "proto.scenario.step.remove", json!({}));
        }
    });
}

/// Open the form of one step of `s`.
pub(super) fn open(app: &mut FigApp, s: &Scenario, place: Place) {
    let (action, expect, note) = match place {
        Place::New => (None, Expect::default(), String::new()),
        Place::Step(i) => match s.steps.get(i) {
            Some(st) => (Some(&st.action), st.expect.clone(), st.note.clone()),
            None => return,
        },
        Place::End => (None, s.expect.clone(), String::new()),
    };
    let mut f = Form::new(FormKind::Step(s.id.clone(), place)).with_text(0, &note);
    let mut d = StepDraft::new(action, &expect);
    if let Place::Step(i) = place {
        d.was = s.steps.get(i).cloned();
    }
    f.step = Some(Box::new(d));
    app.ui.context.picking = None;
    app.ui.context.form = Some(f);
}

/// Whether a step of scenario `id` is being written: its other steps stay where they are until
/// that is done, or the form would save over the wrong one.
pub(super) fn writing(app: &FigApp, id: &str) -> bool {
    app.ui.context.form.as_ref().is_some_and(|f| matches!(&f.kind, FormKind::Step(s, _) if s == id))
}

/// Whether the form open now writes `place` of scenario `id`.
pub(super) fn is_open(app: &FigApp, id: &str, place: Place) -> bool {
    app.ui.context.form.as_ref().is_some_and(|f| matches!(&f.kind, FormKind::Step(s, p) if s == id && *p == place))
}

/// The form of one step (or of what must hold at the end), drawn where the step is.
pub(super) fn form(app: &mut FigApp, ui: &mut Ui, cx: &Cx, s: &Scenario) {
    let Some(mut f) = app.ui.context.form.take() else { return };
    let (FormKind::Step(_, place), Some(mut d)) = (f.kind.clone(), f.step.take()) else {
        app.ui.context.form = Some(f);
        return;
    };
    // One that says what is open stays with the app while this one is drawn: a pick asks for it.
    app.ui.context.form = Some(Form::new(f.kind.clone()));
    let refocus = std::mem::take(&mut d.refocus);
    let title = match place {
        Place::New => trf("Step {step}", &[("step", &(s.steps.len() + 1))]),
        Place::Step(i) => trf("Step {step}", &[("step", &(i + 1))]),
        Place::End => tr("At the end").to_string(),
    };
    strong(ui, &title);
    let picking_target = refocus && d.adding.is_none();
    if place != Place::End {
        what(app, ui, cx, &mut d, picking_target);
    }
    expectations(app, ui, cx, s, place, &mut d, refocus && !picking_target);
    if place != Place::End {
        draft(ui, cx.id(("step", "note")), tr("Why, or what it stands in for (optional)"), &mut f.text[0], 1, false);
    }
    let end = form_end(ui, &f, tr("Save"));
    match end {
        FormEnd::Open => {}
        FormEnd::Cancel => {
            (app.ui.context.picking, app.ui.context.form) = (None, None);
            return;
        }
        FormEnd::Submit => {
            // A check whose last answer was given but not added yet counts as given.
            add_check(cx, &mut d);
            let expect = json!(expect_of(&d.checks));
            // Another person or an agent may have edited the scenario meanwhile.
            let moved = matches!(place, Place::Step(i) if s.steps.get(i) != d.was.as_ref());
            let (cmd, params) = match place {
                Place::New => {
                    let step = json!({"action": d.action(cx), "expect": expect, "note": f.text[0]});
                    ("proto.scenario.step.add", json!({"id": s.id, "step": step}))
                }
                Place::Step(i) => {
                    let params = json!({"id": s.id, "index": i, "action": d.action(cx), "expect": expect, "note": f.text[0]});
                    ("proto.scenario.step.set", params)
                }
                Place::End => ("proto.scenario.set", json!({"id": s.id, "expect": expect})),
            };
            if moved {
                f.error = Some(tr("This step was changed while you were writing. Cancel to see it as it is now.").to_string());
            } else {
                match app.try_run(cmd, params) {
                    Ok(_) => {
                        (app.ui.context.picking, app.ui.context.form) = (None, None);
                        return;
                    }
                    Err(e) => f.error = Some(e),
                }
            }
        }
    }
    f.step = Some(d);
    app.ui.context.form = Some(f);
}

/// What the person does in the step, and on which layer.
fn what(app: &mut FigApp, ui: &mut Ui, cx: &Cx, d: &mut StepDraft, refocus: bool) {
    quiet(ui, tr("What does the person do?"));
    let at = DOES.iter().position(|(does, _)| *does == d.does).unwrap_or(0);
    let shown = if d.more || at >= COMMON { DOES.len() } else { COMMON };
    let mut labels: Vec<&str> = DOES[..shown].iter().map(|(_, l)| tr(l)).collect();
    if shown == COMMON {
        labels.push(tr("More…"));
    }
    if let Some(i) = choice(ui, &labels, at) {
        match DOES.get(i).filter(|_| i < shown) {
            Some((does, _)) => d.does = *does,
            None => d.more = true,
        }
    }
    ui.add_space(4.0);
    match d.does {
        Does::On(_) => {
            quiet(ui, tr("On which layer?"));
            named_layer(app, ui, cx, d.node);
            if let Some(id) = choose_layer(app, ui, cx, PickFor::Target, refocus) {
                d.node = Some(id);
            }
        }
        Does::Key => {
            draft(ui, cx.id(("step", "key")), tr("Which key? (Enter, Shift+K, Gamepad A)"), &mut d.key, 1, false);
        }
        Does::Wait => {
            quiet(ui, tr("The delays of what is showing pass."));
        }
        Does::Outside => {
            quiet(ui, tr("A click beside the open overlay."));
        }
        Does::Set => {
            quiet(ui, tr("The prototype can't take typing: the step puts the value there instead."));
            variable(ui, cx, "set", &mut d.variable, &mut d.value);
        }
    }
    ui.add_space(4.0);
}

fn named_layer(app: &mut FigApp, ui: &mut Ui, cx: &Cx, id: Option<NodeId>) {
    match id {
        Some(id) if cx.name(id).is_some() => {
            if link(ui, cx.name(id).unwrap_or_default()).clicked() {
                go_to(app, id);
            }
        }
        Some(id) => {
            body(ui, &trf("missing layer ({id})", &[("id", &id)]));
        }
        None => {
            body(ui, tr("No layer chosen yet."));
        }
    }
    ui.add_space(2.0);
}

/// A variable of the file and a value for it.
fn variable(ui: &mut Ui, cx: &Cx, salt: &str, name: &mut String, value: &mut String) {
    let names = variable_names(&cx.doc);
    if names.is_empty() {
        quiet(ui, tr("This file has no variables."));
        return;
    }
    quiet(ui, tr("Which value?"));
    if let Some(picked) = widgets::combo_field(ui, cx.id(("step", salt, "variable")), name, ui.available_width(), &names) {
        *name = picked;
    }
    ui.add_space(4.0);
    draft(ui, cx.id(("step", salt, "value")), tr("What is it set to? (yes and no for a switch)"), value, 1, false);
}

fn expectations(app: &mut FigApp, ui: &mut Ui, cx: &Cx, s: &Scenario, place: Place, d: &mut StepDraft, refocus: bool) {
    quiet(ui, tr("What should be true after it?"));
    let mut gone = None;
    for (i, c) in d.checks.iter().enumerate() {
        let text = check_text(cx, c);
        ui.horizontal_top(|ui| {
            let w = (ui.available_width() - 28.0).max(40.0);
            ui.allocate_ui(egui::vec2(w, 0.0), |ui| body(ui, &text));
            if icons::button(ui, Icon::Close, 20.0, false, &trf("Don't check that {what}", &[("what", &text)])).clicked() {
                gone = Some(i);
            }
        });
    }
    if let Some(i) = gone {
        d.checks.remove(i);
    }
    if d.checks.is_empty() {
        quiet(ui, tr("Nothing yet: the step only has to work."));
    }
    ui.add_space(2.0);
    if text_button(ui, tr("Fill in what happens now"), false)
        .on_hover_text(tr("Plays the steps up to here and writes down the screen and the overlays. That is what the prototype does, not yet what it should do: read it."))
        .clicked()
    {
        observe(app, cx, s, place, d);
    }
    ui.add_space(4.0);
    quiet(ui, tr("Check something:"));
    let at = d.adding.as_ref().and_then(|(k, ..)| KINDS.iter().position(|(x, _)| x == k)).unwrap_or(usize::MAX);
    let labels: Vec<&str> = KINDS.iter().map(|(_, l)| tr(l)).collect();
    if let Some((kind, _)) = choice(ui, &labels, at).and_then(|i| KINDS.get(i)) {
        app.ui.context.picking = None;
        d.adding = Some((*kind, None, String::new()));
        if *kind == CheckKind::NoOverlay {
            add_check(cx, d);
        }
    }
    let Some((kind, node, said)) = d.adding.as_mut() else {
        ui.add_space(4.0);
        return;
    };
    ui.add_space(4.0);
    match kind {
        CheckKind::Variable => {
            // The name and the value travel in one text: `name=value`.
            let (mut name, mut value) = said.split_once('\u{1f}').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_default();
            variable(ui, cx, "check", &mut name, &mut value);
            *said = format!("{name}\u{1f}{value}");
        }
        _ => {
            named_layer(app, ui, cx, *node);
            if let Some(id) = choose_layer(app, ui, cx, PickFor::Check, refocus) {
                *node = Some(id);
                if let (CheckKind::Text, Some(NodeKind::Text(t))) = (*kind, cx.doc.node(id).map(|n| &n.kind)) {
                    *said = t.characters.clone();
                }
            }
            ui.add_space(4.0);
            match kind {
                CheckKind::Text => {
                    draft(ui, cx.id(("step", "says")), tr("What should it say?"), said, 1, false);
                }
                CheckKind::Variant => {
                    draft(ui, cx.id(("step", "variant")), tr("Which variant? (its name, or one value such as Error)"), said, 1, false);
                }
                _ => {}
            }
        }
    }
    if text_button(ui, tr("Add this check"), false).clicked() {
        add_check(cx, d);
    }
    ui.add_space(4.0);
}

/// Put the check being added on the list, when it is whole.
fn add_check(cx: &Cx, d: &mut StepDraft) {
    let Some((kind, node, said)) = &d.adding else { return };
    let check = match (kind, node) {
        (CheckKind::NoOverlay, _) => Some(Check::Overlays(Vec::new())),
        (CheckKind::Variable, _) => said
            .split_once('\u{1f}')
            .filter(|(name, _)| !name.is_empty())
            .map(|(name, value)| Check::Variable(name.to_string(), value_from_text(&cx.doc, name, value))),
        (_, None) => None,
        (CheckKind::Screen, Some(id)) => Some(Check::Screen(*id)),
        (CheckKind::Overlay, Some(id)) => {
            // Overlays pile up: another one goes over those listed.
            let mut open = d.checks.iter().find_map(|c| if let Check::Overlays(ids) = c { Some(ids.clone()) } else { None }).unwrap_or_default();
            if !open.contains(id) {
                open.push(*id);
            }
            Some(Check::Overlays(open))
        }
        (CheckKind::Shows, Some(id)) => Some(Check::Shows(*id)),
        (CheckKind::Hidden, Some(id)) => Some(Check::Hidden(*id)),
        (CheckKind::Text, Some(id)) => Some(Check::Text(TextExpect { node: *id, equals: Some(said.clone()), contains: None })),
        (CheckKind::Variant, Some(id)) => {
            (!said.trim().is_empty()).then(|| Check::Variant(VariantExpect { instance: *id, variant: said.trim().to_string() }))
        }
    };
    let Some(check) = check else { return };
    // Put together and taken apart again: a check of a kind held once takes the place of the old.
    d.checks.push(check);
    d.checks = checks(&expect_of(&d.checks));
    d.adding = None;
}

/// Play the steps up to this one and write down the screen and the overlays it leads to.
fn observe(app: &mut FigApp, cx: &Cx, s: &Scenario, place: Place, d: &mut StepDraft) {
    let before = match place {
        Place::Step(i) => i,
        _ => s.steps.len(),
    };
    let mut steps: Vec<Value> = s.steps.iter().take(before).map(|st| json!({"action": st.action})).collect();
    if place != Place::End {
        steps.push(json!({"action": d.action(cx)}));
    }
    let Some(r) = act(app, &s.id, "proto.simulate", json!({"start": s.start, "steps": steps})) else { return };
    let state = match r["steps"].as_array().and_then(|l| l.last()) {
        Some(last) => last["state"].clone(),
        None => r["state"].clone(),
    };
    let ids = |v: &Value| -> Vec<NodeId> {
        v.as_array().into_iter().flatten().filter_map(|x| figcraft_engine::params::id_of(if x.is_object() { &x["id"] } else { x })).collect()
    };
    if let Some(screen) = figcraft_engine::params::id_of(&state["screen"]) {
        d.checks.push(Check::Screen(screen));
        d.checks.push(Check::Overlays(ids(&state["overlays"])));
        d.checks = checks(&expect_of(&d.checks));
    }
}

/// What a step does, in words, with what should be true after it.
pub(super) fn describe(ui: &mut Ui, cx: &Cx, i: usize, action: &StepAction, expect: &Expect, note: &str) {
    body(ui, &format!("{}. {}", i + 1, step_text(cx, action)));
    if !note.is_empty() {
        quiet(ui, note);
    }
    for line in expect_lines(cx, expect) {
        quiet(ui, &trf("Then: {what}", &[("what", &line)]));
    }
}

/// Open the form of a scenario of its own, or of `s`: what it is called, what it shows, and the
/// screen it starts on.
pub(super) fn open_scenario(app: &mut FigApp, cx: &Cx, s: Option<&Scenario>) {
    let mut f = Form::new(FormKind::Scenario(s.map(|s| s.id.clone())));
    if let Some(s) = s {
        f = f.with_text(0, &s.name).with_text(1, &s.purpose);
    }
    let selected = cx.selection.first().and_then(|id| cx.doc.top_level_frame(*id));
    f.node = s.map(|s| s.start).or(selected).or_else(|| cx.design.scenarios.first().map(|s| s.start));
    app.ui.context.picking = None;
    app.ui.context.form = Some(f);
}

/// Whether the form of scenario `id` (none: a new one) is open.
pub(super) fn scenario_open(app: &FigApp, id: Option<&str>) -> bool {
    app.ui.context.form.as_ref().is_some_and(|f| matches!(&f.kind, FormKind::Scenario(s) if s.as_deref() == id))
}

/// The form of a scenario itself. A new one, once saved, goes on to its first step.
pub(super) fn scenario_form(app: &mut FigApp, ui: &mut Ui, cx: &Cx) {
    let Some(mut f) = app.ui.context.form.take() else { return };
    let FormKind::Scenario(id) = f.kind.clone() else {
        app.ui.context.form = Some(f);
        return;
    };
    strong(ui, if id.is_some() { tr("Edit the scenario") } else { tr("New scenario") });
    let focus = std::mem::take(&mut f.focus);
    let [name, purpose, ..] = &mut f.text;
    draft(ui, cx.id(("scenario", "name")), tr("What does the person set out to do?"), name, 1, focus);
    draft(ui, cx.id(("scenario", "purpose")), tr("What does passing it show? (optional)"), purpose, 1, false);
    quiet(ui, tr("On which screen does it start?"));
    named_layer(app, ui, cx, f.node);
    // As in [`form`]: a pick asks which form is open.
    app.ui.context.form = Some(Form::new(f.kind.clone()));
    let picked = choose_layer(app, ui, cx, PickFor::Start, false);
    app.ui.context.form = None;
    if let Some(id) = picked {
        f.node = cx.doc.top_level_frame(id).or(Some(id));
    }
    ui.add_space(4.0);
    match form_end(ui, &f, tr("Save")) {
        FormEnd::Open => {}
        FormEnd::Cancel => {
            app.ui.context.picking = None;
            return;
        }
        FormEnd::Submit => {
            let mut p = json!({"name": f.text(0), "purpose": f.text(1), "start": f.node});
            let cmd = match &id {
                Some(id) => {
                    p["id"] = json!(id);
                    "proto.scenario.set"
                }
                None => {
                    p["steps"] = json!([]);
                    "proto.scenario.add"
                }
            };
            if f.node.is_none() {
                f.error = Some(tr("Choose the screen it starts on.").to_string());
            } else {
                match app.try_run(cmd, p) {
                    Ok(v) => {
                        app.ui.context.picking = None;
                        let new = v["id"].as_str().filter(|_| id.is_none()).map(str::to_string);
                        let stored = new.and_then(|n| app.session.doc().ok()?.design.scenarios.iter().find(|s| s.id == n).cloned());
                        if let Some(s) = stored {
                            app.ui.context.unfolded.insert(s.id.clone());
                            open(app, &s, Place::New);
                        }
                        return;
                    }
                    Err(e) => f.error = Some(e),
                }
            }
        }
    }
    app.ui.context.form = Some(f);
}
