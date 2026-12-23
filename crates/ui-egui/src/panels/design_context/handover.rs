//! Hand-off: what is known about the design and how it became known, and the versions handed
//! over. The four ways of knowing are told apart in words, and what no longer holds because the
//! design changed says so.

use egui::Ui;
use figcraft_doc::design::EvidenceKind;
use serde_json::{Value, json};

use super::records::submit;
use super::{
    Cx, Form, FormEnd, FormKind, act, body, button, chip, choice, draft, entry, flow_row, form_end, heading, layer_links, pad, primary, quiet,
    refusal_for, strong,
};
use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf, trn};

/// Kind, its name and what it does and doesn't say.
const KINDS: [(EvidenceKind, &str, &str); 4] = [
    (EvidenceKind::Simulated, tr_noop("Simulated"), tr_noop("the computer followed the steps; nobody looked")),
    (EvidenceKind::Rendered, tr_noop("Seen in a picture"), tr_noop("somebody looked at the screen; nothing was tapped")),
    (EvidenceKind::Player, tr_noop("Played"), tr_noop("somebody went through the prototype in the app")),
    (EvidenceKind::Human, tr_noop("Watched a person"), tr_noop("somebody watched a person use it")),
];

/// The kinds a person writes down (what is simulated is recorded by running it).
const SEEN: [EvidenceKind; 3] = [EvidenceKind::Rendered, EvidenceKind::Player, EvidenceKind::Human];

fn kind_label(id: &str) -> &'static str {
    KINDS.iter().find(|(k, ..)| k.id() == id).map_or("", |(_, label, _)| tr(label))
}

/// A moment the file recorded, in UTC as the engine keeps it.
fn when(at: &Value) -> String {
    at.as_i64().and_then(|s| chrono::DateTime::from_timestamp(s, 0)).map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string()).unwrap_or_default()
}

/// Ask `design.evidence.list` and what changed since the last version, unless the file is still
/// as it was when they were asked.
fn listed(app: &mut FigApp, cx: &Cx) -> Value {
    let kept = app.ui.context.results(cx.uid).and_then(|r| r.handover.as_ref()).filter(|ran| !ran.stale(&cx.doc));
    if let Some(ran) = kept {
        return ran.result.clone();
    }
    // Reads, run directly as `design.forNode` is (see `for_selected`).
    let mut read =
        |cmd: &str, p: Value| figcraft_engine::find_command(cmd).and_then(|spec| (spec.run)(&mut app.session, &p).ok()).unwrap_or(Value::Null);
    let evidence = read("design.evidence.list", json!({}));
    let since = read("design.handover.get", json!({"sections": ["history"]}));
    let result = json!({"evidence": evidence["evidence"], "counts": evidence["counts"], "latest": since["latest"], "history": since["history"]});
    super::keep(app, result.clone(), |r, ran| r.handover = Some(ran));
    result
}

pub(super) fn show(app: &mut FigApp, ui: &mut Ui, cx: &Cx) {
    let known = listed(app, cx);
    heading(ui, tr("What is known"), tr("How each thing was found out is kept apart, because each says less than the next:"));
    pad(ui, |ui| {
        for (_, label, about) in KINDS {
            quiet(ui, &format!("{}: {}", tr(label), tr(about)));
        }
    });
    let mut form = app.ui.context.form.take();
    ui.add_space(8.0);
    pad(ui, |ui| {
        if matches!(form.as_ref().map(|f| &f.kind), Some(FormKind::Evidence)) {
            evidence_form(app, ui, cx, &mut form);
        } else {
            flow_row(ui, |ui| {
                if !cx.design.scenarios.is_empty() && primary(ui, tr("Run the scenarios and keep the results")) {
                    act(app, "evidence", "design.evidence.simulate", json!({}));
                }
                if button(ui, tr("Write down what you saw")) {
                    form = Some(Form::new(FormKind::Evidence));
                }
            });
        }
        refusal_for(app, ui, "evidence");
        if known["evidence"].as_array().is_none_or(Vec::is_empty) {
            ui.add_space(4.0);
            quiet(ui, tr("Nothing is recorded yet: whether this works isn't known."));
        }
    });
    for e in known["evidence"].as_array().into_iter().flatten() {
        let id = e["id"].as_str().unwrap_or_default();
        entry(app, ui, id, |app, ui| evidence(app, ui, cx, e));
    }
    versions(app, ui, cx, &known, &mut form);
    app.ui.context.form = form;
}

fn evidence(app: &mut FigApp, ui: &mut Ui, cx: &Cx, e: &Value) {
    let text = |key: &str| e[key].as_str().unwrap_or_default();
    let id = text("id");
    let stale = e["stale"] == json!(true);
    flow_row(ui, |ui| {
        quiet(ui, id);
        chip(ui, kind_label(text("kind")));
        // Whether it held is about the design as it was: said first when that is no longer so.
        if stale {
            chip(ui, tr("Out of date"));
        }
        chip(ui, if e["passed"] == json!(true) { tr("Held") } else { tr("Did not hold") });
    });
    strong(ui, text("claim"));
    if stale {
        quiet(ui, tr("What it was about has changed since: look again before relying on it."));
    }
    if !text("result").is_empty() {
        body(ui, text("result"));
    }
    let by = match text("source") {
        "simulator" => tr("the simulator"),
        who => super::author_name(who),
    };
    quiet(ui, &trf("{who}, {when}", &[("who", &by), ("when", &when(&e["at"]))]));
    if !text("recordedBy").is_empty() && text("source") != "simulator" {
        quiet(ui, &trf("written down by {name}", &[("name", &super::author_name(text("recordedBy")))]));
    }
    let nodes: Vec<_> = e["nodes"].as_array().into_iter().flatten().filter_map(figcraft_engine::params::id_of).collect();
    if !nodes.is_empty() {
        layer_links(app, ui, cx, &nodes, false);
    }
    ui.add_space(4.0);
    flow_row(ui, |ui| {
        if !text("scenario").is_empty() && text("kind") == "simulated" && stale && button(ui, tr("Run it again")) {
            act(app, id, "design.evidence.simulate", json!({"scenarios": [text("scenario")]}));
        }
        if button(ui, tr("Remove")) {
            act(app, id, "design.evidence.remove", json!({"id": id}));
        }
    });
    refusal_for(app, ui, id);
}

fn evidence_form(app: &mut FigApp, ui: &mut Ui, cx: &Cx, slot: &mut Option<Form>) {
    let Some(f) = slot.as_mut() else { return };
    let focus = std::mem::take(&mut f.focus);
    quiet(ui, tr("How did you see it?"));
    let labels: Vec<&str> = SEEN.iter().map(|k| kind_label(k.id())).collect();
    if let Some(i) = choice(ui, &labels, f.pick[0]) {
        f.pick[0] = i;
    }
    ui.add_space(4.0);
    let [claim, result, source, ..] = &mut f.text;
    draft(ui, cx.id(("evidence", "claim")), tr("What did you want to know?"), claim, 1, focus);
    quiet(ui, tr("Was it so?"));
    if let Some(i) = choice(ui, &[tr("Yes"), tr("No")], f.pick[1]) {
        f.pick[1] = i;
    }
    ui.add_space(4.0);
    draft(ui, cx.id(("evidence", "result")), tr("What happened?"), result, 2, false);
    draft(ui, cx.id(("evidence", "source")), tr("Who saw it? (empty: you)"), source, 1, false);
    // What it is about, so that a change to it shows.
    match cx.selection.len() {
        0 => quiet(ui, tr("Select the screens it is about on the canvas.")),
        n => quiet(ui, &trn("It is about the {n} selected layers.", n, &[])),
    };
    match form_end(ui, f, tr("Save")) {
        FormEnd::Open => {}
        FormEnd::Cancel => *slot = None,
        FormEnd::Submit => {
            let kind = SEEN.get(f.pick[0]).copied().unwrap_or(EvidenceKind::Rendered);
            let mut p = json!({"kind": kind.id(), "claim": f.text(0), "passed": f.pick[1] == 0, "nodes": cx.selection});
            for (key, slot) in [("result", 1), ("source", 2)] {
                if !f.text(slot).trim().is_empty() {
                    p[key] = json!(f.text(slot));
                }
            }
            submit(app, slot, "design.evidence.add", p);
        }
    }
}

fn versions(app: &mut FigApp, ui: &mut Ui, cx: &Cx, known: &Value, form: &mut Option<Form>) {
    heading(ui, tr("Versions handed over"), tr("Keep a version when you give the design to somebody: later this says which screens changed since."));
    pad(ui, |ui| {
        if let (Some(FormKind::Version), Some(f)) = (form.as_ref().map(|f| f.kind.clone()), form.as_mut()) {
            let focus = std::mem::take(&mut f.focus);
            let [note, ..] = &mut f.text;
            draft(ui, cx.id(("version", "note")), tr("What is this version, or what is new in it?"), note, 2, focus);
            match form_end(ui, f, tr("Keep")) {
                FormEnd::Open => {}
                FormEnd::Cancel => *form = None,
                FormEnd::Submit => {
                    let p = json!({"note": f.text(0)});
                    submit(app, form, "design.handover.keep", p);
                }
            }
        } else {
            flow_row(ui, |ui| {
                if button(ui, tr("Keep this version")) {
                    *form = Some(Form::new(FormKind::Version));
                }
                if button(ui, tr("Copy the hand-off as text"))
                    && let Some(v) = act(app, "handover", "design.handover.get", json!({"format": "markdown", "limit": 100}))
                {
                    let text = v["markdown"].as_str().unwrap_or_default().to_string();
                    app.clipboard_set_text(&text);
                    app.toast(tr("Copied the hand-off as text"));
                }
            });
        }
        refusal_for(app, ui, "handover");
        if let Some(l) = known.get("latest").filter(|l| l.is_object()) {
            ui.add_space(4.0);
            let changed = known["history"]["changedSince"].as_array().map_or(&[][..], Vec::as_slice);
            let id = l["id"].as_str().unwrap_or_default();
            match changed.is_empty() {
                true => quiet(ui, &trf("The screens are as they were in {id}.", &[("id", &id)])),
                false => body(ui, &trn("{n} screens differ from {id}:", changed.len(), &[("id", &id)])),
            };
            for c in changed {
                let what = match c["change"].as_str() {
                    Some("new") => tr("new|screen"),
                    Some("removed") => tr("gone|screen"),
                    _ => tr("changed|screen"),
                };
                quiet(ui, &format!("{} ({what})", c["name"].as_str().unwrap_or_default()));
            }
        }
    });
    for h in known["history"]["versions"].as_array().into_iter().flatten() {
        let id = h["id"].as_str().unwrap_or_default();
        entry(app, ui, id, |_, ui| {
            flow_row(ui, |ui| {
                quiet(ui, id);
                quiet(
                    ui,
                    &trf("{who}, {when}", &[("who", &super::author_name(h["author"].as_str().unwrap_or_default())), ("when", &when(&h["at"]))]),
                );
            });
            body(ui, h["note"].as_str().unwrap_or_default());
        });
    }
}
