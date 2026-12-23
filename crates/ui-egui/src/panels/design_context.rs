//! The Design context panel, shown in the left sidebar in place of Pages and Layers: what the
//! file records about why it is the way it is and how to tell whether it works. The brief as
//! plain questions, the assumptions it rests on, the decisions taken, the scenarios that walk the
//! prototype and what the flow check finds, the findings from checks and reviews, and the
//! alternatives explored for a screen.
//!
//! Everything shown is read from the document each frame, so what an AI agent records through
//! the control channel appears as it is written and undo and redo show at once. Every edit runs
//! a `design.*` or `proto.*` command; what the engine refuses is shown, in its words, next to
//! what was asked. Nothing here grades the file: no score, no percentage, no mark for a brief
//! with empty answers.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Id, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_doc::design::{DecisionStatus, DesignContext, FindingStatus, Stage};
use figcraft_doc::{Document, NodeId};
use serde_json::{Value, json};

use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets::{self, PAD};

mod alternatives;
mod brief;
mod findings;
mod flow;
mod handover;
pub(crate) mod plain;
pub(crate) mod reach;
mod records;
mod sizes;
mod states;
pub(crate) mod steps;

/// The narrowest the left sidebar is drawn while it shows the design context: sentences need
/// more room than layer names.
pub const MIN_WIDTH: f32 = 320.0;

/// The least a control of the panel measures each way (WCAG 2.2, 2.5.8).
pub(crate) const TARGET: f32 = 24.0;

/// The parts of the design context, one shown at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Brief,
    Assumptions,
    Decisions,
    Flow,
    Findings,
    Alternatives,
    Handover,
}

impl Section {
    pub const ALL: [Section; 7] =
        [Section::Brief, Section::Assumptions, Section::Decisions, Section::Flow, Section::Findings, Section::Alternatives, Section::Handover];

    /// Its name in commands (`view.designContext {section}`) and `ui.inspect`.
    pub fn id(self) -> &'static str {
        match self {
            Section::Brief => "brief",
            Section::Assumptions => "assumptions",
            Section::Decisions => "decisions",
            Section::Flow => "flow",
            Section::Findings => "findings",
            Section::Alternatives => "alternatives",
            Section::Handover => "handover",
        }
    }

    pub fn parse(s: &str) -> Option<Section> {
        Self::ALL.into_iter().find(|x| x.id().eq_ignore_ascii_case(s.trim()))
    }

    fn label(self) -> &'static str {
        match self {
            Section::Brief => tr("Brief"),
            Section::Assumptions => tr("Assumptions"),
            Section::Decisions => tr("Decisions"),
            Section::Flow => tr("Scenarios and flow"),
            Section::Findings => tr("Findings"),
            Section::Alternatives => tr("Alternatives"),
            Section::Handover => tr("Hand-off"),
        }
    }

    /// How many entries the section holds (the brief isn't counted: it has no "done").
    fn count(self, c: &DesignContext) -> Option<usize> {
        match self {
            Section::Brief => None,
            Section::Assumptions => Some(c.assumptions.len()),
            Section::Decisions => Some(c.decisions.len()),
            Section::Flow => Some(c.scenarios.len()),
            Section::Findings => Some(c.findings.len()),
            Section::Alternatives => Some(c.alternatives.len()),
            Section::Handover => Some(c.evidence.len()),
        }
    }
}

/// What a read-only command answered, with the document it answered about: when the file has
/// changed since, the answer is shown as being about an earlier state.
pub struct Ran {
    pub result: Value,
    doc: Arc<Document>,
}

impl Ran {
    fn new(app: &FigApp, result: Value) -> Option<Ran> {
        Some(Ran { result, doc: app.session.ds().ok()?.doc.clone() })
    }

    /// The file is no longer the one this was run on.
    pub fn stale(&self, doc: &Arc<Document>) -> bool {
        !Arc::ptr_eq(&self.doc, doc)
    }
}

/// What the read-only commands last answered about one open file. Kept by file: another file's
/// results are never shown (a tab switch, a file opened), and coming back to a file shows its own.
#[derive(Default)]
pub(crate) struct Results {
    /// The last `proto.scenario.run`, `proto.check` and `design.check` shown.
    pub scenario_run: Option<Ran>,
    pub flow: Option<Ran>,
    pub checks: Option<Ran>,
    /// The last `proto.stress`: the screens at other sizes and with other texts.
    pub sizes: Option<Ran>,
    /// The picture asked for of one of its problems.
    pub picture: Option<sizes::Picture>,
    /// What the last `design.check.record` stored.
    pub recorded: Option<Ran>,
    /// The last `design.alternative.compare` shown, and its set.
    pub compare: Option<(String, Ran)>,
    /// What `proto.state.list` says about the declared states (asked when the file changed).
    pub states: Option<Ran>,
    /// What `design.evidence.list` and `design.handover.get` say (asked when the file changed).
    pub handover: Option<Ran>,
    /// The layers of required elements the file hides and declared states show, by element, and
    /// the document they were worked out for: worked out again only when the file changes, not
    /// on every frame.
    pub required_facts: Option<(Arc<Document>, Arc<RequiredFacts>)>,
}

/// Of each required element (by id), its layers that show only in declared states, with those
/// states in words.
pub(crate) type RequiredFacts = BTreeMap<String, Vec<(NodeId, String)>>;

impl Results {
    /// The panel's own edit of the file (storing what the checks found) changed nothing the
    /// results are about: those that were up to date before it are about `now` too, so they
    /// aren't shown as being about an earlier state.
    fn carry_over(&mut self, before: &Arc<Document>, now: &Arc<Document>) {
        let rans = [
            self.scenario_run.as_mut(),
            self.flow.as_mut(),
            self.checks.as_mut(),
            self.compare.as_mut().map(|(_, r)| r),
            self.states.as_mut(),
            self.sizes.as_mut(),
        ];
        for ran in rans.into_iter().flatten() {
            if !ran.stale(before) {
                ran.doc = now.clone();
            }
        }
    }
}

/// What an inline form is for. The texts it holds are in [`Form::text`], by the slots named in
/// each variant.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FormKind {
    /// A new assumption, or the one with this id: 0 statement, 1 evidence; pick 0 status.
    Assumption(Option<String>),
    /// A new decision, or the one with this id: 0 title, 1 rationale, 2 what was rejected;
    /// `checks`: the assumptions it rests on.
    Decision(Option<String>),
    /// A finding added by hand: 0 label, 1 message, 2 evidence, 3 suggestion, 4 source; pick 0
    /// kind, pick 1 severity; `checks[0]`: it is about the selected layers.
    Finding,
    /// One text a finding's action needs (what changed, what was looked at, why it stays): 0.
    FindingAct(String, findings::Act),
    /// A new alternative of this frame: 0 name, 1 constraint, 2 intent, 3 the set's question, 4
    /// the set's constraints (one a line).
    Alternative(NodeId),
    /// A member of a set: 0 name, 1 constraint, 2 intent, 3 trade-offs.
    Member(String, NodeId),
    /// A set's question (0) and constraints (1, one a line).
    Set(String),
    /// Choosing a member of a set: 0 rationale.
    Choose(String, NodeId),
    /// A state of this screen: a new one (`None`; pick 0 its kind), or the one with this kind id
    /// and name. 0 name, 1 why, 2 the variant an instance shows it with; `checks[0]`: the selected
    /// layer shows it.
    State(NodeId, Option<(String, String)>),
    /// A required element of the brief: a new one, or the one with this id. 0 what must show;
    /// `checks[0]`: the selected layers are it, `checks[1]`: only on their screens.
    Required(Option<String>),
    /// A scenario itself, a new one or the one with this id: 0 name, 1 what passing it shows;
    /// [`Form::node`]: the screen it starts on.
    Scenario(Option<String>),
    /// One place of a scenario's walk, held in [`Form::step`]: 0 the step's note.
    Step(String, steps::Place),
    /// What somebody saw: 0 what they wanted to know, 1 what happened, 2 who saw it; pick 0 how it
    /// was seen, pick 1 whether it was so. It is about the selected layers.
    Evidence,
    /// A version handed over: 0 its note.
    Version,
}

/// A form open in the panel: one at a time, drawn where it belongs.
pub(crate) struct Form {
    pub kind: FormKind,
    pub text: [String; 6],
    pub pick: [usize; 2],
    pub checks: Vec<(String, bool)>,
    /// A layer the form is about.
    pub node: Option<NodeId>,
    /// The step being written ([`FormKind::Step`]).
    pub(crate) step: Option<Box<steps::StepDraft>>,
    /// What the engine answered to the last submit, when it refused.
    pub error: Option<String>,
    /// Put the keyboard in the first field on the next frame.
    focus: bool,
}

impl Form {
    pub(crate) fn new(kind: FormKind) -> Form {
        Form { kind, text: Default::default(), pick: [0, 0], checks: Vec::new(), node: None, step: None, error: None, focus: true }
    }

    pub(crate) fn with_text(mut self, slot: usize, value: &str) -> Form {
        if let Some(t) = self.text.get_mut(slot) {
            *t = value.to_string();
        }
        self
    }

    pub(crate) fn text(&self, slot: usize) -> &str {
        self.text.get(slot).map_or("", String::as_str)
    }

    /// The non-empty lines of a text slot (a list written one entry a line).
    pub(crate) fn lines(&self, slot: usize) -> Vec<String> {
        self.text(slot).lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
    }
}

/// How a form's frame ended.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FormEnd {
    Open,
    Submit,
    Cancel,
}

/// A file's open form and refusal, put aside while another file is in front.
type Parked = (Option<Form>, Option<(String, String)>);

/// The panel's state.
#[derive(Default)]
pub struct ContextUi {
    pub open: bool,
    pub section: Section,
    pub(crate) form: Option<Form>,
    /// The control the keyboard was on when the form opened, and whether the form has closed
    /// since: the keyboard goes back there.
    opener: Option<(Id, bool)>,
    /// What the engine refused outside a form, and the entry it was about (`A1`, `brief`…).
    pub(crate) error: Option<(String, String)>,
    /// What the read-only commands answered, by the file (its uid) they were run on.
    results: BTreeMap<u64, Results>,
    /// The file (its uid) the form and the refusal above are about: the one the panel showed last.
    shown: Option<u64>,
    /// The form and refusal of the other open files, put aside while another file is in front.
    parked: BTreeMap<u64, Parked>,
    /// Scenarios whose steps are unfolded.
    pub(crate) unfolded: BTreeSet<String>,
    /// What the canvas points out: a layer a pointer can't reach.
    pub(crate) pointed: Option<reach::Pointed>,
    /// A layer being chosen on the canvas for the open form or a repair.
    pub(crate) picking: Option<steps::Picking>,
    /// The entry to point out (a link to it was followed), and whether to scroll to it still.
    pub(crate) highlight: Option<String>,
    pub(crate) scroll_to: bool,
    /// `design.forNode` of the selected layer, kept while neither changes.
    for_node: Option<(NodeId, Ran)>,
    /// Where the panel was last drawn (window points), and the part of it that scrolls.
    pub(crate) rect: Option<Rect>,
    pub(crate) body: Option<Rect>,
    /// The entry (`A1`, `S2`…) whose control has the keyboard, as the last frame drew it.
    pub(crate) focus_entry: Option<String>,
    /// [`Self::focus_entry`] as this frame draws it.
    focus_entry_next: Option<String>,
}

impl ContextUi {
    /// The results shown for the file with this uid.
    pub(crate) fn results(&self, uid: u64) -> Option<&Results> {
        self.results.get(&uid)
    }

    pub(crate) fn results_mut(&mut self, uid: u64) -> &mut Results {
        self.results.entry(uid).or_default()
    }

    /// The panel shows the file `uid` now: the form and the refusal of the file it showed before
    /// are put aside with that file, and this file's own come back. What the files that are no
    /// longer open had goes.
    fn show_file(&mut self, uid: u64, open: &BTreeSet<u64>) {
        if self.shown != Some(uid) {
            if let Some(before) = self.shown {
                let kept = (self.form.take(), self.error.take());
                if kept.0.is_some() || kept.1.is_some() {
                    self.parked.insert(before, kept);
                }
            }
            (self.form, self.error) = self.parked.remove(&uid).unwrap_or_default();
            // An entry pointed out, or scenarios unfolded, were the other file's (ids repeat).
            self.highlight = None;
            self.scroll_to = false;
            self.unfolded.clear();
            self.shown = Some(uid);
        }
        self.results.retain(|uid, _| open.contains(uid));
        self.parked.retain(|uid, _| open.contains(uid));
    }
}

/// The uid of the file in front, whose results the panel shows.
pub(crate) fn front(app: &FigApp) -> Option<u64> {
    app.session.ds().ok().map(|d| d.uid)
}

/// Keep what a read-only command answered about the file in front, in the slot `put` names.
pub(crate) fn keep(app: &mut FigApp, result: Value, put: impl FnOnce(&mut Results, Ran)) {
    let (Some(uid), Some(ran)) = (front(app), Ran::new(app, result)) else { return };
    put(app.ui.context.results_mut(uid), ran);
}

/// Run a command of the panel's own that edits the file without changing what its results are
/// about (storing what the checks found): the results up to date before stay up to date.
pub(crate) fn act_keeping(app: &mut FigApp, target: &str, cmd: &str, params: Value) -> Option<Value> {
    let before = app.session.ds().ok().map(|d| (d.uid, d.doc.clone()));
    let out = act(app, target, cmd, params)?;
    if let (Some((uid, before)), Some(now)) = (before, app.session.ds().ok().map(|d| d.doc.clone()))
        && front(app) == Some(uid)
        && let Some(r) = app.ui.context.results.get_mut(&uid)
    {
        r.carry_over(&before, &now);
    }
    Some(out)
}

/// What a frame of the panel reads: the document as it is now (not borrowed from the app, so
/// commands can run while it is being drawn).
pub(crate) struct Cx {
    pub doc: Arc<Document>,
    pub design: Arc<DesignContext>,
    /// The file's id among the open ones: field ids carry it, so a draft never moves to another file.
    pub uid: u64,
    pub selection: Vec<NodeId>,
}

impl Cx {
    pub(crate) fn name(&self, id: NodeId) -> Option<&str> {
        self.doc.node(id).map(|n| n.name.as_str())
    }

    pub(crate) fn id(&self, salt: impl egui::AsIdSalt) -> Id {
        field_id(self.uid, salt)
    }
}

/// The id of a field of the panel in the file with this `uid`.
pub(crate) fn field_id(uid: u64, salt: impl egui::AsIdSalt) -> Id {
    Id::unique(("design_context", uid)).with(salt)
}

/// Open the panel, on `section` when one is named (View ▸ Panels ▸ Design context, the rail).
pub fn open(app: &mut FigApp, section: Option<Section>) {
    app.ui.context.open = true;
    if let Some(s) = section {
        app.ui.context.section = s;
    }
    app.ui.versions = Default::default();
    app.ui.open_left_panel();
}

pub fn close(app: &mut FigApp) {
    app.ui.context.open = false;
    app.ui.context.form = None;
    app.ui.context.picking = None;
}

/// A UI request from `view.designContext {section?, on?}`.
pub fn request(app: &mut FigApp, data: &Value) {
    if data.get("on").and_then(Value::as_bool) == Some(false) {
        close(app);
    } else {
        open(app, data.get("section").and_then(Value::as_str).and_then(Section::parse));
    }
}

/// Run a command for the panel: the result, or the engine's error kept to show next to
/// `target` (an entry id, or a part of the panel).
pub(crate) fn act(app: &mut FigApp, target: &str, cmd: &str, params: Value) -> Option<Value> {
    match app.try_run(cmd, params) {
        Ok(v) => {
            app.ui.context.error = None;
            Some(v)
        }
        Err(e) => {
            app.ui.context.error = Some((target.to_string(), e));
            None
        }
    }
}

/// Select `id` and bring it into view (on its own page when it is on another).
pub(crate) fn go_to(app: &mut FigApp, id: NodeId) {
    app.run("select.set", json!({"ids": [id]}));
    app.run("view.zoomSelection", json!({}));
}

/// Follow a link to entry `id` of the context (`A1`, `D2`, `S1`, `F3`, `V1`).
pub(crate) fn go_to_entry(app: &mut FigApp, id: &str) {
    let section = match id.chars().next() {
        Some('A') => Section::Assumptions,
        Some('D') => Section::Decisions,
        Some('S') => Section::Flow,
        Some('F') => Section::Findings,
        Some('V') => Section::Alternatives,
        Some('R') => Section::Brief,
        Some('E' | 'H') => Section::Handover,
        _ => return,
    };
    let ui = &mut app.ui.context;
    ui.section = section;
    ui.highlight = Some(id.to_string());
    ui.scroll_to = true;
}

// ---------------------------------------------------------------------------------------------
// Small pieces the sections share. Text always wraps; colours are the theme's text colours,
// which reach 4.5:1 on the panel and on fields in both themes.

/// `add` inside the panel's side padding.
pub(crate) fn pad<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(PAD as i8, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn wrapped(ui: &mut Ui, text: &str, font: egui::FontId, color: Color32) -> Response {
    ui.add(egui::Label::new(egui::RichText::new(text).font(font).color(color)).wrap())
}

/// Body text.
pub(crate) fn body(ui: &mut Ui, text: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    wrapped(ui, text, regular(11.0), t.text)
}

/// A name or a title.
pub(crate) fn strong(ui: &mut Ui, text: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    wrapped(ui, text, semibold(11.0), t.text)
}

/// Secondary text: explanations, what something is.
pub(crate) fn quiet(ui: &mut Ui, text: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    wrapped(ui, text, regular(11.0), t.text_secondary)
}

/// A labelled piece of an entry ("Evidence", then the text), left out when it is empty.
pub(crate) fn part(ui: &mut Ui, label: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    ui.add_space(2.0);
    quiet(ui, label);
    body(ui, text);
}

/// Text that goes somewhere when clicked.
pub(crate) fn link(ui: &mut Ui, text: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    let label = egui::Label::new(egui::RichText::new(text).font(regular(11.0)).color(t.accent_text).underline()).sense(Sense::hover());
    let size = ui.painter().layout_no_wrap(text.to_string(), regular(11.0), t.accent_text).size();
    let (shown, takes) = if size.x < TARGET {
        // "S1": what takes the click is wider than the text. As tall as the text, so that a row
        // centres it like the longer links beside it.
        let r = ui.allocate_ui(vec2(TARGET, size.y), |ui| {
            ui.set_min_width(TARGET);
            ui.add(label).rect
        });
        (r.inner, r.response.rect)
    } else {
        let r = ui.add(label.wrap()).rect;
        (r, r)
    };
    // A line of text is 13 points tall: what takes the click reaches a little above and below it.
    let takes = takes.expand2(vec2(0.0, ((TARGET - takes.height()) / 2.0).max(0.0)));
    let resp = ui.interact(takes, ui.next_auto_id().with("link"), Sense::click());
    ui.skip_ahead_auto_ids(1);
    crate::a11y::link(&resp, text);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(shown.expand(2.0), CornerRadius::same(3), Stroke::new(1.5, t.focus), StrokeKind::Outside);
    }
    resp
}

/// A small label in an outline: a status, a severity, an id. It states, it doesn't grade.
pub(crate) fn chip(ui: &mut Ui, text: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    let galley = ui.painter().layout_no_wrap(text.to_string(), regular(10.0), t.text);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 12.0, 18.0), Sense::hover());
    crate::a11y::status(&resp, text, "");
    ui.painter().rect_filled(rect, CornerRadius::same(9), t.field);
    ui.painter().rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0, t.border_strong), StrokeKind::Inside);
    ui.painter().galley(pos2(rect.min.x + 6.0, rect.center().y - galley.size().y / 2.0), galley, t.text);
    resp
}

/// A text button. A label too long for the panel (a long translation) ends in an ellipsis and
/// shows whole on hover, so the button never runs past the panel's edge.
pub(crate) fn button(ui: &mut Ui, label: &str) -> bool {
    text_button(ui, label, false).clicked()
}

/// [`button`], filled with the accent colour: the thing a section is there to do.
pub(crate) fn primary(ui: &mut Ui, label: &str) -> bool {
    text_button(ui, label, true).clicked()
}

fn text_button(ui: &mut Ui, label: &str, primary: bool) -> Response {
    let room = (ui.max_rect().width() - 24.0).max(40.0);
    let shown = widgets::elide(ui, label, room);
    let resp = widgets::button(ui, &shown, primary, true);
    if shown == label { resp } else { resp.on_hover_text(label) }
}

/// A row of things that wraps onto more lines when the panel is narrow.
pub(crate) fn flow_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        add(ui)
    })
    .inner
}

/// A field of a form, with what it asks above it. `rows` 1 is one line that still wraps.
pub(crate) fn draft(ui: &mut Ui, id: Id, label: &str, text: &mut String, rows: usize, focus: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    quiet(ui, label);
    let w = ui.available_width();
    let r = egui::Frame::NONE
        .fill(t.field)
        .corner_radius(CornerRadius::same(5))
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.add(egui::TextEdit::multiline(text).id(id).frame(egui::Frame::NONE).font(regular(11.0)).desired_rows(rows).desired_width(w - 12.0))
        })
        .inner;
    crate::a11y::text(&r, label, text);
    crate::a11y::ring_around(ui, r.rect.expand(6.0), &r);
    if r.has_focus() {
        ui.painter().rect_stroke(r.rect.expand(6.0), CornerRadius::same(5), Stroke::new(1.0, t.focus), StrokeKind::Inside);
    }
    if focus {
        // A form just opened: the keyboard goes to its first field, brought into view.
        r.request_focus();
        // The whole focus ring, not only the field, comes into view (QC2-06).
        crate::a11y::scroll_ring_into_view(ui, r.rect.expand(6.0));
    }
    ui.add_space(4.0);
    r
}

/// A choice among a few named options, each on its own pill so long names wrap to the next line
/// instead of being cut. Returns the option clicked.
pub(crate) fn choice(ui: &mut Ui, labels: &[&str], active: usize) -> Option<usize> {
    let mut out = None;
    flow_row(ui, |ui| {
        for (i, label) in labels.iter().enumerate() {
            if pill(ui, label, i == active).clicked() {
                out = Some(i);
            }
        }
    });
    out
}

/// One option of a [`choice`], or a tab.
fn pill(ui: &mut Ui, label: &str, active: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let font = if active { semibold(11.0) } else { regular(11.0) };
    let color = if active { t.text } else { t.text_secondary };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, color);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, 24.0), Sense::click());
    crate::a11y::toggle(&resp, label, active);
    let fill = if active {
        t.selected_row
    } else if resp.hovered() {
        t.hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
    if !active {
        ui.painter().rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, t.border), StrokeKind::Inside);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.5, t.focus), StrokeKind::Outside);
    }
    ui.painter().galley(pos2(rect.min.x + 8.0, rect.center().y - galley.size().y / 2.0), galley, color);
    resp
}

/// The Save and Cancel of a form, with what the engine said to the last Save above them.
pub(crate) fn form_end(ui: &mut Ui, form: &Form, submit: &str) -> FormEnd {
    if let Some(e) = &form.error {
        refusal(ui, e);
    }
    let mut end = FormEnd::Open;
    flow_row(ui, |ui| {
        if widgets::button(ui, submit, true, true).clicked() {
            end = FormEnd::Submit;
        }
        if widgets::button(ui, tr("Cancel"), false, true).clicked() {
            end = FormEnd::Cancel;
        }
    });
    ui.add_space(6.0);
    end
}

/// What the engine refused, in its words: beside a bar in the danger colour, in body text.
pub(crate) fn refusal(ui: &mut Ui, message: &str) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(2.0);
    let r = egui::Frame::NONE.inner_margin(egui::Margin { left: 10, right: 0, top: 2, bottom: 2 }).show(ui, |ui| body(ui, message)).response;
    ui.painter().rect_filled(Rect::from_min_max(r.rect.min, pos2(r.rect.min.x + 3.0, r.rect.max.y)), CornerRadius::same(1), t.danger);
    ui.add_space(4.0);
}

/// The engine's refusal about `target`, when the last action on it was refused.
pub(crate) fn refusal_for(app: &FigApp, ui: &mut Ui, target: &str) {
    if let Some((about, message)) = &app.ui.context.error
        && about == target
    {
        refusal(ui, message);
    }
}

/// The layers an entry links to, each a link that selects the layer and brings it into view. A
/// link whose layer is gone stays listed as missing. With `unlink`, each has a button that
/// reports the layer to take off the list.
pub(crate) fn layer_links(app: &mut FigApp, ui: &mut Ui, cx: &Cx, layers: &[NodeId], unlink: bool) -> Option<NodeId> {
    let mut gone = None;
    flow_row(ui, |ui| {
        for id in layers {
            let missing = trf("missing layer ({id})", &[("id", id)]);
            let text = cx.name(*id).unwrap_or(&missing);
            // A layer and its remove button wrap together: the button never starts a line alone.
            let text_w = ui.painter().layout_no_wrap(text.to_string(), regular(11.0), Color32::WHITE).size().x;
            let w = (text_w + if unlink { TARGET + 6.0 } else { 0.0 } + 2.0).min(ui.max_rect().width());
            ui.allocate_ui_with_layout(vec2(w, TARGET), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                match cx.name(*id) {
                    Some(name) => {
                        if link(ui, name).on_hover_text(tr("Select this layer and show it")).clicked() {
                            go_to(app, *id);
                        }
                    }
                    None => {
                        quiet(ui, &missing);
                    }
                }
                // Named after what it takes away: several in a row aren't heard alike (QC2-11).
                let what = trf("Remove the link to {name}", &[("name", &text)]);
                if unlink && icons::button(ui, Icon::Close, TARGET, false, &what).clicked() {
                    gone = Some(*id);
                }
            });
        }
    });
    gone
}

/// Where an entry begins: a rule, a little room, and the tint of an entry a link pointed to. Returns the
/// place to paint the tint once the entry's height is known.
pub(crate) fn entry<R>(app: &mut FigApp, ui: &mut Ui, id: &str, add: impl FnOnce(&mut FigApp, &mut Ui) -> R) -> R {
    let t = Tokens::get(ui.ctx());
    let pointed = app.ui.context.highlight.as_deref() == Some(id);
    let mark = ui.painter().add(egui::Shape::Noop);
    ui.add_space(8.0);
    let r = pad(ui, |ui| ui.vertical(|ui| add(app, ui)));
    ui.add_space(8.0);
    let rect = Rect::from_min_max(pos2(ui.max_rect().min.x, r.response.rect.min.y - 8.0), pos2(ui.max_rect().max.x, r.response.rect.max.y + 8.0));
    // The entry the keyboard is in, for `ui.inspect`.
    let focused = ui.ctx().memory(|m| m.focused()).and_then(|f| ui.ctx().read_response(f));
    if focused.is_some_and(|f| rect.contains(f.rect.center())) {
        app.ui.context.focus_entry_next = Some(id.to_string());
    }
    if pointed {
        ui.painter().set(mark, egui::Shape::rect_filled(rect, CornerRadius::ZERO, t.selected_row_child));
        if std::mem::take(&mut app.ui.context.scroll_to) {
            ui.scroll_to_rect(rect, Some(egui::Align::Center));
        }
    }
    ui.painter().line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, t.border));
    r.inner
}

/// The heading of a list inside a section, with what it holds said once, quietly.
pub(crate) fn heading(ui: &mut Ui, title: &str, about: &str) {
    ui.add_space(10.0);
    pad(ui, |ui| {
        let t = Tokens::get(ui.ctx());
        wrapped(ui, title, semibold(12.0), t.text);
        if !about.is_empty() {
            quiet(ui, about);
        }
    });
    ui.add_space(4.0);
}

// ---------------------------------------------------------------------------------------------

fn stage_label(stage: Stage) -> &'static str {
    match stage {
        Stage::Exploring => tr("Exploring"),
        Stage::Converging => tr("Converging"),
        Stage::Ready => tr("Ready"),
    }
}

/// What a stage changes, in one line: which checks run.
fn stage_about(stage: Stage) -> &'static str {
    match stage {
        Stage::Exploring => {
            tr("Trying directions. Checks report only what would break the file: actions that lead nowhere and links to layers that are gone.")
        }
        Stage::Converging => tr(
            "A direction is chosen. Checks also measure contrast, clipped text and content, the size of things to tap, and the flow and its scenarios.",
        ),
        Stage::Ready => tr(
            "About to be handed over. Checks also read the reasoning: the brief, assumptions nobody tested, decisions made under an earlier brief, and screens no scenario shows.",
        ),
    }
}

/// How far along the design is, with what that changes in one line: which checks run. Shown
/// where it matters, with the brief and above the checks.
pub(crate) fn stage(app: &mut FigApp, ui: &mut Ui, cx: &Cx) {
    pad(ui, |ui| {
        strong(ui, tr("How far along is the design?"));
        ui.add_space(2.0);
        let labels: Vec<&str> = Stage::ALL.iter().map(|s| stage_label(*s)).collect();
        let at = Stage::ALL.iter().position(|s| *s == cx.design.stage).unwrap_or(0);
        if let Some(stage) = choice(ui, &labels, at).and_then(|i| Stage::ALL.get(i)) {
            act(app, "stage", "design.stage.set", json!({"stage": stage.id()}));
        }
        ui.add_space(2.0);
        quiet(ui, stage_about(cx.design.stage));
        refusal_for(app, ui, "stage");
    });
}

/// Draw the panel.
pub fn panel(app: &mut FigApp, ui: &mut Ui) {
    let focused = ui.ctx().memory(|m| m.focused());
    let (section, had_form) = (app.ui.context.section, app.ui.context.form.is_some());
    draw(app, ui);
    let state = &mut app.ui.context;
    let has_form = state.form.is_some();
    match state.opener {
        Some((id, false)) if !has_form => {
            state.opener = (section == state.section).then_some((id, true));
            ui.ctx().request_repaint();
        }
        // Drawn once since the form closed: [`give_back`] had its turn.
        Some((_, true)) if !had_form && !has_form => state.opener = None,
        _ if has_form && !had_form => state.opener = focused.map(|id| (id, false)),
        _ => {}
    }
}

/// A form took the place of the button it was opened with. When it closes, that button is drawn
/// again where it was and has the keyboard again: without this, a person working without a
/// pointer starts over from the top of the window after every form.
fn give_back(app: &mut FigApp, ui: &Ui) {
    let ctx = ui.ctx();
    let Some((id, true)) = app.ui.context.opener else { return };
    let drawn = |id: Id| ctx.viewport(|v| v.this_pass.widgets.get(id).is_some());
    let lost = ctx.memory(|m| m.focused()).is_none_or(|f| !drawn(f));
    if crate::a11y::keyboard(ctx) && lost && drawn(id) {
        ctx.memory_mut(|m| m.request_focus(id));
        app.ui.nav.scroll_to = Some(id);
    }
}

fn draw(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let w = ui.available_width();
    app.ui.context.rect = Some(ui.max_rect());
    app.ui.context.focus_entry_next = None;
    // Header: title and close.
    let (head, _) = ui.allocate_exact_size(vec2(w, 48.0), Sense::hover());
    ui.painter().text(pos2(head.min.x + 16.0, head.center().y), Align2::LEFT_CENTER, tr("Design context"), semibold(13.0), t.text);
    let mut bar =
        ui.new_child(egui::UiBuilder::new().max_rect(head.shrink2(vec2(12.0, 12.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
    if icons::button(&mut bar, Icon::Close, 24.0, false, tr("Close design context")).clicked() {
        close(app);
        app.ui.left_tab = crate::LeftTab::File;
        return;
    }
    ui.painter().line_segment([head.left_bottom(), head.right_bottom()], Stroke::new(1.0, t.border));
    let Ok(ds) = app.session.ds() else {
        widgets::note(ui, tr("Open a file to see its design context."), t.text_secondary);
        return;
    };
    let cx = Cx { doc: ds.doc.clone(), design: ds.doc.design.clone(), uid: ds.uid, selection: ds.selection.clone() };
    // Each file shows its own results, form and refusal; a closed file's go with it.
    let open_files: BTreeSet<u64> = app.session.docs.iter().map(|d| d.uid).collect();
    app.ui.context.show_file(cx.uid, &open_files);

    // The sections.
    ui.add_space(10.0);
    pad(ui, |ui| {
        flow_row(ui, |ui| {
            for s in Section::ALL {
                let label = match s.count(&cx.design) {
                    Some(n) if n > 0 => format!("{} {n}", s.label()),
                    _ => s.label().to_string(),
                };
                if pill(ui, &label, s == app.ui.context.section).clicked() {
                    app.ui.context.section = s;
                    app.ui.context.form = None;
                }
            }
        });
    });
    waiting_line(app, ui, &cx);
    ui.add_space(8.0);
    widgets::separator(ui);
    let body = egui::ScrollArea::vertical().id_salt(("design_context", app.ui.context.section.id())).auto_shrink([false, false]).show(ui, |ui| {
        selected_layer(app, ui, &cx);
        // What the simulator says comes from the engine, in English (it is shared with AI
        // agents): said once where it shows, when the UI is in another language. What the rules
        // find is said in the UI's language (`plain.rs`).
        let english = crate::i18n::current().is_none_or(|l| l.code == "en");
        if !english && app.ui.context.section == Section::Flow {
            ui.add_space(8.0);
            pad(ui, |ui| quiet(ui, tr("Messages from the simulator are in English.")));
        }
        match app.ui.context.section {
            Section::Brief => brief::show(app, ui, &cx),
            Section::Assumptions => records::assumptions(app, ui, &cx),
            Section::Decisions => records::decisions(app, ui, &cx),
            Section::Flow => flow::show(app, ui, &cx),
            Section::Findings => findings::show(app, ui, &cx),
            Section::Alternatives => alternatives::show(app, ui, &cx),
            Section::Handover => handover::show(app, ui, &cx),
        }
        ui.add_space(24.0);
        give_back(app, ui);
        // Tab moved the keyboard to a control scrolled out of sight: bring it into view.
        crate::a11y::scroll_focus(&mut app.ui.nav, ui, crate::a11y::Region::Layers);
    });
    app.ui.context.body = Some(body.inner_rect);
    app.ui.context.focus_entry = app.ui.context.focus_entry_next.take();
}

/// What AI agents proposed that waits for a person, said once above the sections, each kind a
/// link to where it is accepted. Nothing when nothing waits.
fn waiting_line(app: &mut FigApp, ui: &mut Ui, cx: &Cx) {
    let (decisions, ends) = waiting(&cx.design);
    let choices = cx.design.alternatives.iter().filter(|v| v.proposal.is_some()).count();
    if decisions + ends == 0 {
        return;
    }
    ui.add_space(6.0);
    pad(ui, |ui| {
        flow_row(ui, |ui| {
            quiet(ui, &trn("{n} proposals wait for you:", decisions + ends, &[]));
            let mut go = |ui: &mut Ui, text: String, section: Section| {
                if link(ui, &text).clicked() {
                    app.ui.context.section = section;
                    app.ui.context.form = None;
                }
            };
            // A proposed choice among alternatives is its proposed decision: counted once.
            let other = decisions.saturating_sub(choices);
            if other > 0 {
                go(ui, trn("{n} decisions", other, &[]), Section::Decisions);
            }
            if choices > 0 {
                go(ui, trn("{n} choices among alternatives", choices, &[]), Section::Alternatives);
            }
            if ends > 0 {
                go(ui, trn("{n} ends of the flow", ends, &[]), Section::Flow);
            }
        });
    });
}

/// `design.forNode` of the first selected layer, asked again only when the file or the selection
/// changed.
fn for_selected(app: &mut FigApp, cx: &Cx) -> Option<(NodeId, Value)> {
    let node = *cx.selection.first()?;
    let kept = app.ui.context.for_node.as_ref().filter(|(n, ran)| *n == node && !ran.stale(&cx.doc));
    if let Some((_, ran)) = kept {
        return Some((node, ran.result.clone()));
    }
    // A read, so not through `Session::execute`: that ends a live text preview (a font or style
    // hovered in a menu), whose change of the file would ask this again, and so on: a flicker.
    let spec = figcraft_engine::find_command("design.forNode")?;
    let result = (spec.run)(&mut app.session, &json!({"id": node})).ok()?;
    app.ui.context.for_node = Ran::new(app, result.clone()).map(|ran| (node, ran));
    Some((node, result))
}

/// With a layer selected: what in the design context refers to it, each a link to the entry.
fn selected_layer(app: &mut FigApp, ui: &mut Ui, cx: &Cx) {
    let Some((node, refs)) = for_selected(app, cx) else {
        app.ui.context.for_node = None;
        return;
    };
    let Some(name) = cx.name(node) else { return };
    let ids = |key: &str| -> Vec<String> { refs[key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect() };
    let entries: Vec<String> = ["assumptions", "decisions", "scenarios", "findings", "alternatives", "required"].into_iter().flat_map(ids).collect();
    let end = refs["endState"].as_bool() == Some(true);
    let states = refs["states"].as_array().is_some_and(|a| !a.is_empty());
    ui.add_space(8.0);
    pad(ui, |ui| {
        quiet(ui, &trf("Selected: {name}", &[("name", &name)]));
        if entries.is_empty() && !end && !states {
            quiet(ui, tr("Nothing in the design context refers to this layer."));
            return;
        }
        flow_row(ui, |ui| {
            quiet(ui, tr("Referred to by"));
            for id in &entries {
                if link(ui, id).clicked() {
                    go_to_entry(app, id);
                }
            }
            if end && link(ui, tr("an end of the flow")).clicked() {
                app.ui.context.section = Section::Flow;
            }
            if states && link(ui, tr("a state of a screen")).clicked() {
                app.ui.context.section = Section::Flow;
            }
        });
    });
    ui.add_space(8.0);
    widgets::separator(ui);
}

/// The panel's state for `ui.inspect`: what the person sees.
pub fn inspect(app: &FigApp) -> Value {
    let ui = &app.ui.context;
    let ds = app.session.ds().ok();
    let design = ds.map(|d| d.doc.design.clone());
    // Only the file in front's own results, form and refusal.
    let shown = ds.and_then(|d| ui.results(d.uid));
    let front_form = ui.form.as_ref().filter(|_| ui.shown.is_some() && ui.shown == ds.map(|d| d.uid));
    let front_error = ui.error.as_ref().filter(|_| ui.shown.is_some() && ui.shown == ds.map(|d| d.uid));
    let stale = |ran: &Ran| ds.is_none_or(|d| ran.stale(&d.doc));
    let counts = design.as_ref().map(|c| {
        let (decisions, ends) = waiting(c);
        json!({
            "assumptions": c.assumptions.len(),
            "decisions": c.decisions.len(),
            "proposedDecisions": decisions,
            "scenarios": c.scenarios.len(),
            "endStates": c.end_states.len(),
            "proposedEndStates": ends,
            "findings": c.findings.len(),
            "openFindings": c.findings.iter().filter(|f| f.status == FindingStatus::Open).count(),
            "alternatives": c.alternatives.len(),
            "evidence": c.evidence.len(),
            "handovers": c.handovers.len(),
            // Sets with a choice an AI agent proposed (its decision is among `proposedDecisions`).
            "proposedChoices": c.alternatives.iter().filter(|v| v.proposal.is_some()).count(),
            // What waits for a person to accept: the proposed decisions and end states.
            "waitingForAPerson": decisions + ends,
        })
    });
    let scenario_run = shown.and_then(|r| r.scenario_run.as_ref()).map(|ran| {
        let results: Vec<Value> = ran.result["results"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| json!({"id": r["id"], "passed": r["passed"], "failedStep": r["failedStep"], "failures": r["failures"], "outOfReach": reach::out_of_reach(r)}))
            .collect();
        json!({"passed": ran.result["passed"], "total": ran.result["total"], "failed": ran.result["failed"], "results": results, "simulated": ran.result["simulated"], "notModelled": ran.result["notModelled"], "stale": stale(ran)})
    });
    let problems = |list: &Value| -> Vec<Value> {
        list.as_array()
            .into_iter()
            .flatten()
            .map(|f| json!({"rule": f["rule"], "severity": f["severity"], "nodes": f["nodes"], "message": f["message"]}))
            .collect()
    };
    let flow = shown.and_then(|r| r.flow.as_ref()).map(|ran| {
        let screens = ran.result["screens"].as_array().map_or(&[][..], Vec::as_slice);
        // The frames an AI agent proposed as ends of the flow, waiting for a person.
        let proposed: Vec<&Value> = screens.iter().filter(|s| s["endStateProposedBy"].is_string()).map(|s| &s["id"]).collect();
        // As the panel counts them: components and component sets aren't screens.
        let counted: Vec<&Value> = screens.iter().filter(|s| s["component"].as_bool() != Some(true)).collect();
        let reached = counted.iter().filter(|s| s["reachable"].as_bool() == Some(true)).count();
        json!({"problems": problems(&ran.result["problems"]), "screens": counted.len(), "reachable": reached, "prototyped": ran.result["prototyped"], "proposedEndStates": proposed, "stale": stale(ran)})
    });
    let checks = shown.and_then(|r| r.checks.as_ref()).map(|ran| {
        let skipped: Vec<&Value> = ran.result["skipped"].as_array().into_iter().flatten().map(|s| &s["id"]).collect();
        json!({"findings": problems(&ran.result["findings"]), "summary": ran.result["summary"], "skipped": skipped, "stage": ran.result["stage"], "stale": stale(ran)})
    });
    let compare = shown.and_then(|r| r.compare.as_ref()).map(|(set, ran)| {
        json!({"set": set, "members": ran.result["members"].as_array().map_or(0, Vec::len), "warnings": ran.result["warnings"], "stale": stale(ran)})
    });
    json!({
        "open": ui.open,
        "rect": ui.rect.filter(|_| ui.open).map(|r| [r.min.x, r.min.y, r.max.x, r.max.y]),
        "section": ui.section.id(),
        "stage": design.as_ref().map(|c| c.stage),
        "briefRevision": design.as_ref().map(|c| c.brief_revision),
        "counts": counts,
        "form": front_form.map(|f| form_name(&f.kind)),
        "refused": front_error.map(|(about, message)| json!({"about": about, "message": message})).or_else(|| front_form.and_then(|f| f.error.as_ref()).map(|m| json!({"about": "form", "message": m}))),
        "highlight": ui.highlight,
        "focusEntry": ui.focus_entry,
        "selected": ui.for_node.as_ref().map(|(node, ran)| json!({"node": node, "refs": ran.result})),
        "scenarioRun": scenario_run,
        "picking": steps::is_picking(app),
        "pointed": reach::pointed(app).map(|p| json!({"layer": p.target, "cover": p.cover, "point": p.point})),
        "flowCheck": flow,
        "sizes": shown.and_then(|r| r.sizes.as_ref().map(|ran| sizes::inspect(ran, r.picture.as_ref(), stale(ran)))),
        "checks": checks,
        "recorded": shown.and_then(|r| r.recorded.as_ref()).map(|ran| &ran.result),
        "compare": compare,
        "states": design.as_ref().map(|c| states::inspect(c, shown.and_then(|r| r.states.as_ref()).map(|ran| &ran.result))),
        "required": design.as_ref().map(|c| json!({
            "total": c.brief.required.len(),
            "unlinked": c.brief.required.iter().filter(|r| r.nodes.is_empty()).count(),
            "proposed": c.brief.required.iter().filter(|r| !r.status.is_accepted()).count(),
        })),
    })
}

fn form_name(kind: &FormKind) -> &'static str {
    match kind {
        FormKind::Assumption(_) => "assumption",
        FormKind::Decision(_) => "decision",
        FormKind::Finding => "finding",
        FormKind::FindingAct(..) => "findingAction",
        FormKind::Alternative(_) => "alternative",
        FormKind::Member(..) => "alternativeMember",
        FormKind::Set(_) => "alternativeSet",
        FormKind::Choose(..) => "choose",
        FormKind::State(..) => "state",
        FormKind::Required(_) => "required",
        FormKind::Scenario(_) => "scenario",
        FormKind::Step(..) => "step",
        FormKind::Evidence => "evidence",
        FormKind::Version => "version",
    }
}

/// The statuses and severities as the panel names them (the engine's ids stay English).
pub(crate) const SEVERITIES: [(&str, &str); 4] =
    [("blocker", tr_noop("Blocker")), ("major", tr_noop("Major")), ("minor", tr_noop("Minor")), ("note", tr_noop("Note"))];

/// A severity id (`major`) as the panel shows it.
pub(crate) fn severity_label(id: &str) -> &str {
    SEVERITIES.iter().find(|(k, _)| *k == id).map_or(id, |(_, label)| tr(label))
}

/// Who an entry is by, as the panel names them: the person using the app is "you" (`user`, or
/// nobody named in a file from before entries had authors); an AI agent by its signed name.
pub(crate) fn author_name(author: &str) -> &str {
    if author.is_empty() || author == "user" { tr("you") } else { author }
}

/// Who an entry a person stands behind came from, in a row of quiet texts: "by you" for the
/// person's own; an AI agent's is "proposed by" it (an agent never accepts), then "accepted by"
/// the person who did when the file records it (`acceptedBy`).
pub(crate) fn authorship(ui: &mut Ui, author: &str, accepted_by: &str) {
    let by_agent = !(author.is_empty() || author == "user");
    let key = if by_agent { tr_noop("proposed by {name}") } else { tr_noop("by {name}") };
    quiet(ui, &trf(key, &[("name", &author_name(author))]));
    if !accepted_by.is_empty() {
        quiet(ui, &trf("accepted by {name}", &[("name", &author_name(accepted_by))]));
    }
}

/// The proposals of AI agents that wait for a person: decisions (a choice among alternatives an
/// agent put forward is its proposed decision) and end states.
pub(crate) fn waiting(c: &DesignContext) -> (usize, usize) {
    let decisions = c.decisions.iter().filter(|d| d.status == DecisionStatus::Proposed).count();
    let ends = c.end_states.iter().filter(|e| !e.status.is_accepted()).count();
    (decisions, ends)
}

/// "3 steps", "1 layer"… helpers the sections share.
pub(crate) fn steps_text(n: usize) -> String {
    trn("{n} steps", n, &[])
}
