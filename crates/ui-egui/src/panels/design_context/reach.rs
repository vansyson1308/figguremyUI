//! What the hit test says of a scenario's steps (`proto_hit`): a step that works when it is sent
//! to its layer, and that a pointer over the layer can't make. The sentence is in the UI language,
//! by the report's reason code; ids, points and the engine's own words are behind "Details". Where
//! it is on the canvas is pointed out by [`Pointed`], which the canvas draws.

use std::sync::Arc;

use egui::Ui;
use figcraft_doc::{Document, NodeId};
use figcraft_engine::params::id_of;
use serde_json::{Value, json};

use super::{Cx, body, button, chip, flow_row, quiet, strong};
use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf};

/// What the panel points out on the canvas: the layer a pointer can't reach, what lies over it,
/// and the point that was tried.
pub(crate) struct Pointed {
    pub uid: u64,
    /// The document it was measured on: it is drawn on no other.
    pub doc: Arc<Document>,
    pub target: NodeId,
    pub cover: Option<NodeId>,
    /// In the target's own coordinates.
    pub point: Option<[f64; 2]>,
}

/// The sentence for each reason; one not listed couldn't be tested ([`UNTESTED`]).
pub(crate) const SENTENCES: [(&str, &str); 10] = [
    ("reached", tr_noop("A pointer reaches {layer}.")),
    ("partlyCovered", tr_noop("{cover} covers the middle of {layer}. About {percent}% of it can still be used.")),
    ("afterScroll", tr_noop("A pointer reaches {layer} after scrolling to it.")),
    ("sameOutcome", tr_noop("{cover} lies over {layer} and does the same thing.")),
    ("covered", tr_noop("{layer} is covered by {cover} where it was tried, and no other part of it is free.")),
    ("coveredWhereTried", tr_noop("{layer} was covered by {cover} at every scroll position tried. Another position may free it.")),
    ("underOverlay", tr_noop("{layer} is behind the open overlay {cover}. If it is meant to block the screen, change this step instead.")),
    ("offScreen", tr_noop("{layer} is outside the {width} × {height} screen, and nothing scrolls to it.")),
    ("noOutside", tr_noop("{cover} covers the whole screen: there is nothing outside it to click.")),
    ("tooManyLayers", tr_noop("The middle of {layer} is covered by {cover}. Too many layers lie there to test the rest.")),
];
pub(crate) const UNTESTED: &str = tr_noop("Whether a pointer reaches {layer} couldn't be tested.");

fn quoted(v: &Value) -> String {
    match v["name"].as_str().map(str::trim) {
        Some(name) if !name.is_empty() => format!("“{name}”"),
        _ => tr("a layer without a name").to_string(),
    }
}

/// The report in one sentence.
pub(crate) fn sentence(hit: &Value) -> String {
    let key = SENTENCES.iter().find(|(reason, _)| hit["reason"] == *reason).map_or(UNTESTED, |(_, text)| text);
    let percent = (hit["reach"]["fraction"].as_f64().unwrap_or(0.0) * 100.0).round();
    let (layer, cover) = (quoted(&hit["target"]), quoted(&hit["blockers"][0]));
    let (width, height) = (hit["viewport"]["width"].as_f64().unwrap_or(0.0), hit["viewport"]["height"].as_f64().unwrap_or(0.0));
    trf(key, &[("layer", &layer), ("cover", &cover), ("percent", &percent), ("width", &width), ("height", &height)])
}

/// The steps of a scenario's result that a pointer can't make, with what is in the way.
fn missed(result: &Value) -> impl Iterator<Item = (usize, &Value)> {
    let steps = result["steps"].as_array().into_iter().flatten().enumerate();
    steps.map(|(i, s)| (i, &s["hit"])).filter(|(_, hit)| hit["verdict"] == "contradicted")
}

/// [`missed`] as `ui.inspect` gives it.
pub(super) fn out_of_reach(result: &Value) -> Vec<Value> {
    missed(result)
        .map(|(i, hit)| json!({"step": i, "reason": hit["reason"], "layer": hit["target"]["id"], "cover": hit["blockers"][0]["id"]}))
        .collect()
}

/// Under a scenario that ran: its steps that a pointer can't make, said beside the result and
/// never part of it.
pub(super) fn summary(app: &mut FigApp, ui: &mut Ui, cx: &Cx, scenario: &str, result: &Value) {
    if missed(result).next().is_none() {
        return;
    }
    ui.add_space(4.0);
    flow_row(ui, |ui| chip(ui, tr("A pointer can't do this")));
    if result["passed"] == true {
        quiet(ui, tr("The steps work when they are sent to their layers. Somebody using a pointer or a finger is stopped here:"));
    }
    for (i, hit) in missed(result) {
        ui.add_space(2.0);
        quiet(ui, &trf("Step {step}", &[("step", &(i + 1))]));
        problem(app, ui, cx, &format!("reach {scenario} {i}"), hit);
    }
}

/// Under a step of an unfolded scenario: what the hit test said, unless [`summary`] says it.
pub(super) fn step(ui: &mut Ui, ran: &Value) {
    let hit = &ran["hit"];
    if hit.is_object() && hit["verdict"] != "contradicted" {
        quiet(ui, &sentence(hit));
    }
}

fn problem(app: &mut FigApp, ui: &mut Ui, cx: &Cx, key: &str, hit: &Value) {
    strong(ui, &sentence(hit));
    let open = app.ui.context.unfolded.contains(key);
    let target = id_of(&hit["target"]["id"]).filter(|id| cx.name(*id).is_some());
    flow_row(ui, |ui| {
        if let Some(target) = target
            && button(ui, tr("Show it on the canvas"))
        {
            point_out(app, cx, target, hit);
        }
        if button(ui, if open { tr("Hide the details") } else { tr("Details") }) {
            if open {
                app.ui.context.unfolded.remove(key);
            } else {
                app.ui.context.unfolded.insert(key.to_string());
            }
        }
    });
    if open {
        details(ui, hit);
    }
}

/// The measurement as it was made, for whoever repeats it.
fn details(ui: &mut Ui, hit: &Value) {
    body(ui, hit["message"].as_str().unwrap_or_default());
    let num = |v: &Value| v.as_f64().unwrap_or(0.0);
    for t in hit["tested"].as_array().into_iter().flatten() {
        quiet(ui, &trf("Tried at {x}, {y} from the top-left of the screen.", &[("x", &num(&t["screen"][0])), ("y", &num(&t["screen"][1]))]));
    }
    let v = &hit["viewport"];
    quiet(ui, &trf("Screen: {width} × {height}.", &[("width", &num(&v["width"])), ("height", &num(&v["height"]))]));
    quiet(ui, tr("Worked out from the layout by the player's own rules. No pointer was moved and nobody tried it."));
}

/// Points at what `hit` found: its layers in view, what lies over the target selected (it is what
/// there is to move), and the marks of [`Pointed`] on the canvas.
fn point_out(app: &mut FigApp, cx: &Cx, target: NodeId, hit: &Value) {
    // An open overlay is drawn elsewhere on the canvas: the layer behind it is shown alone.
    let cover = id_of(&hit["blockers"][0]["id"]).filter(|id| cx.name(*id).is_some() && hit["blockers"][0]["relation"] != "overlay");
    let layers: Vec<NodeId> = [Some(target), cover].into_iter().flatten().collect();
    app.run("select.set", json!({"ids": layers}));
    app.run("view.zoomSelection", json!({}));
    app.run("select.set", json!({"ids": [cover.unwrap_or(target)]}));
    let local = &hit["tested"][0]["local"];
    let point = local[0].as_f64().zip(local[1].as_f64()).map(|(x, y)| [x, y]);
    app.ui.context.pointed = Some(Pointed { uid: cx.uid, doc: cx.doc.clone(), target, cover, point });
}

/// What to mark on the canvas now: only while the panel is open and the file is as it was
/// measured.
pub(crate) fn pointed(app: &FigApp) -> Option<&Pointed> {
    let ds = app.session.ds().ok()?;
    app.ui.context.pointed.as_ref().filter(|p| app.ui.context.open && p.uid == ds.uid && Arc::ptr_eq(&p.doc, &ds.doc))
}
