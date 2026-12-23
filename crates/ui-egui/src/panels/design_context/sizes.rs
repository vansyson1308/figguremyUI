//! Other screen sizes: the prototype laid out on copies at the widths its people may have, and
//! with longer or larger texts, walked by its scenarios (`proto.stress`). The file never changes:
//! nobody has to stretch their design to see what a narrow phone does to it.

use egui::{Ui, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::params::id_of;
use serde_json::{Value, json};

use super::{Cx, Ran, act, body, button, chip, flow_row, go_to, heading, keep, link, pad, plain, primary, quiet, refusal_for, severity_label};
use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::widgets;

/// The widths tried, by the widest design each list is for: phones up to a large one, then a
/// tablet; tablets with what is beside them; and a desk.
const WIDTHS: [(f64, &[u32]); 3] = [(500.0, &[320, 360, 430, 768]), (1100.0, &[390, 768, 1024]), (f64::INFINITY, &[390, 768, 1024, 1440])];

/// How a kind of text reads in a list.
const TEXTS: [(&str, &str); 3] = [("asIs", ""), ("long", tr_noop("longer texts")), ("enlarged", tr_noop("texts at twice their size"))];

/// The most problems listed: the first are the worst and the most widespread.
const LISTED: usize = 12;

/// The picture of one problem, as the copy it was found on looks there.
pub struct Picture {
    /// Which of the run's problems it shows.
    problem: usize,
    texture: egui::TextureHandle,
}

/// The widths to try for this file: by its widest screen a scenario starts on, else on the page.
fn widths(app: &FigApp, cx: &Cx) -> &'static [u32] {
    let page = app.session.ds().map(|d| cx.doc.top_frames(d.page)).unwrap_or_default();
    let starts: Vec<NodeId> = cx.design.scenarios.iter().map(|s| s.start).collect();
    let screens = if starts.is_empty() { page } else { starts };
    let own = screens.iter().filter_map(|id| cx.doc.node(*id)).map(|n| n.width).fold(0.0, f64::max);
    WIDTHS.iter().find(|(up_to, _)| own <= *up_to).map_or(&[], |(_, list)| list)
}

fn run(app: &mut FigApp, cx: &Cx, texts: &[&str]) {
    let params = json!({"sizes": widths(app, cx), "texts": texts});
    if let Some(result) = act(app, "sizes", "proto.stress", params) {
        keep(app, result, |r, ran| {
            r.sizes = Some(ran);
            r.picture = None;
        });
    }
}

/// One copy looked at, in words: "360 px wide", with what was done to its texts.
fn cell_name(cell: &Value) -> String {
    let width = cell["width"].as_f64().unwrap_or_default().round();
    let kind = cell["text"].as_str().unwrap_or_default();
    match TEXTS.iter().find(|(id, _)| *id == kind) {
        Some((_, text)) if !text.is_empty() => trf("{width} px wide, {texts}", &[("width", &width), ("texts", &tr(text))]),
        _ => trf("{width} px wide", &[("width", &width)]),
    }
}

/// What the look at one copy came to. A copy with nothing to report has no failed scenario either:
/// a scenario that fails is a problem of its own.
fn cell_says(cell: &Value) -> String {
    let count = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
    match count(&cell["newProblems"]) {
        0 => tr("nothing new found").to_string(),
        n => trn("{n} new problems", n, &[]),
    }
}

pub(super) fn show(app: &mut FigApp, ui: &mut Ui, cx: &Cx) {
    heading(
        ui,
        tr("Other screen sizes"),
        tr("Lays out copies of your screens on narrower and wider displays and walks the scenarios through each. Your file doesn't change."),
    );
    pad(ui, |ui| {
        let list = widths(app, cx).iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
        quiet(ui, &trf("Widths tried: {widths} px.", &[("widths", &list)]));
        ui.add_space(4.0);
        flow_row(ui, |ui| {
            if primary(ui, tr("Try other sizes")) {
                run(app, cx, &["asIs"]);
            }
            if button(ui, tr("Try longer and larger texts")) {
                run(app, cx, &["long", "enlarged"]);
            }
        });
        refusal_for(app, ui, "sizes");
    });
    let Some(ran) = app.ui.context.results(cx.uid).and_then(|r| r.sizes.as_ref()) else { return };
    let (stale, result) = (ran.stale(&cx.doc), ran.result.clone());
    let items = |key: &str| result[key].as_array().cloned().unwrap_or_default();
    let (cells, problems) = (items("cells"), items("problems"));
    pad(ui, |ui| {
        ui.add_space(4.0);
        if stale {
            quiet(ui, tr("The file has changed since this ran: the results below are from before."));
        }
        for c in &cells {
            body(ui, &format!("{}: {}", cell_name(c), cell_says(c)));
        }
        ui.add_space(4.0);
        if problems.is_empty() {
            quiet(ui, tr("The rules found nothing these sizes break. Whether it reads well there is for you to judge."));
        }
    });
    for (i, p) in problems.iter().take(LISTED).enumerate() {
        ui.add_space(8.0);
        pad(ui, |ui| problem(app, ui, cx, &cells, i, p, stale));
        ui.add_space(8.0);
        widgets::separator(ui);
    }
    let more = problems.len().saturating_sub(LISTED) + result["more"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
    let known = items("atDesign").len();
    pad(ui, |ui| {
        if more > 0 {
            quiet(ui, &trn("{n} more problems aren't listed. Mend these first, then try again.", more, &[]));
        }
        if known > 0 {
            quiet(ui, &trn("{n} problems are there at the design's own size too: Findings lists them.", known, &[]));
        }
    });
}

fn problem(app: &mut FigApp, ui: &mut Ui, cx: &Cx, cells: &[Value], i: usize, p: &Value, stale: bool) {
    let at = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok()).and_then(|n| cells.get(n));
    let places: Vec<String> = p["cells"].as_array().into_iter().flatten().filter_map(at).map(cell_name).collect();
    flow_row(ui, |ui| {
        chip(ui, severity_label(p["severity"].as_str().unwrap_or_default()));
        quiet(ui, &places.join(" · "));
    });
    plain::say_found(app, ui, p);
    ui.add_space(2.0);
    flow_row(ui, |ui| {
        for n in p["nodes"].as_array().into_iter().flatten() {
            // A layer the simulated screen swapped in may not be in the file: then only its name.
            let name = n["name"].as_str().unwrap_or_default();
            match id_of(&n["id"]).filter(|id| cx.name(*id).is_some()) {
                Some(id) => {
                    if link(ui, name).clicked() {
                        go_to(app, id);
                    }
                }
                None => {
                    quiet(ui, name);
                }
            }
        }
    });
    let shown = app.ui.context.results(cx.uid).and_then(|r| r.picture.as_ref()).filter(|pic| pic.problem == i);
    let texture = shown.map(|pic| (pic.texture.id(), pic.texture.size_vec2()));
    ui.add_space(2.0);
    if button(ui, if texture.is_some() { tr("Hide the picture") } else { tr("Show a picture") }) {
        if texture.is_some() {
            app.ui.context.results_mut(cx.uid).picture = None;
        } else if stale {
            // The picture would be of the file as it is now, not of what the finding is about.
            app.ui.context.error = Some(("picture".into(), tr("The file has changed since: try the sizes again first.").into()));
        } else {
            take(app, ui.ctx(), cx, cells, i, p);
        }
    }
    refusal_for(app, ui, "picture");
    if let Some((id, size)) = texture {
        let scale = (ui.available_width() / size.x.max(1.0)).min(1.0);
        ui.add_space(4.0);
        let resp = ui.add(egui::Image::new((id, size * scale)).fit_to_exact_size(vec2(size.x * scale, size.y * scale)));
        let what = trf("The screen at {place}, around the problem", &[("place", &places.first().map(String::as_str).unwrap_or_default())]);
        crate::a11y::image(&resp, &what);
    }
}

/// Draw the first copy the problem is on, played to where it was found.
fn take(app: &mut FigApp, ctx: &egui::Context, cx: &Cx, cells: &[Value], problem: usize, p: &Value) {
    let Some(cell) = p["cells"][0].as_u64().and_then(|n| cells.get(usize::try_from(n).ok()?)) else { return };
    let place = &p["where"];
    let scenario = cx.design.scenarios.iter().find(|s| place["scenario"] == json!(s.id));
    let taken = place["stepsTaken"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
    let mut params = json!({
        "start": place["screen"]["id"],
        "as": {"width": cell["width"], "text": cell["text"]},
        "around": p["nodes"][0]["id"],
    });
    if let Some(s) = scenario {
        params["start"] = json!(s.start);
        params["steps"] = json!(s.steps.iter().take(taken).collect::<Vec<_>>());
    }
    let Some(shot) = act(app, "picture", "proto.snapshot", params) else { return };
    let Some(texture) = decoded(ctx, shot["data"].as_str().unwrap_or_default()) else { return };
    app.ui.context.results_mut(cx.uid).picture = Some(Picture { problem, texture });
}

fn decoded(ctx: &egui::Context, data: &str) -> Option<egui::TextureHandle> {
    use base64::Engine as _;
    /// Twice the panel's width: sharp on a dense display.
    const SIDE: u32 = 640;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
    let pic = figcraft_format::thumbnail::decode_thumbnail(&bytes, SIDE)?;
    let image = egui::ColorImage::from_rgba_unmultiplied([pic.width as usize, pic.height as usize], &pic.rgba);
    Some(ctx.load_texture("design-context-size", image, egui::TextureOptions::LINEAR))
}

/// For `ui.inspect`.
pub(super) fn inspect(ran: &Ran, picture: Option<&Picture>, stale: bool) -> Value {
    let r = &ran.result;
    let cells: Vec<Value> = r["cells"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| json!({"width": c["width"], "text": c["text"], "newProblems": c["newProblems"], "scenarios": c["scenarios"]}))
        .collect();
    let problems: Vec<Value> =
        r["problems"].as_array().into_iter().flatten().map(|p| json!({"rule": p["rule"], "nodes": p["nodes"], "cells": p["cells"]})).collect();
    json!({"cells": cells, "problems": problems, "picture": picture.map(|p| p.problem), "stale": stale})
}
