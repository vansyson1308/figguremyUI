//! `proto.stress`: the prototype at other screen sizes and with other texts, on copies. A design
//! is drawn at one width with the texts its author had in mind; this lays copies of it out at
//! the sizes asked for, as a responsive prototype would, puts longer, bigger or missing texts in
//! them, walks the stored scenarios through each and measures what shows on the way: text cut
//! off, texts over each other, layers cut off, targets too small, steps a pointer can't make.
//!
//! What the design already has at its own size is marked (`atDesign`), so what the change of
//! size or text did stands out. With `try`, the same matrix is run again on copies with a
//! proposed edit, and what it mends is listed beside what it breaks: an edit that mends one
//! width and breaks another is seen before it is made. The file never changes.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use figcraft_doc::design::{Expect, Scenario, Severity, StepAction};
use figcraft_doc::{Document, LetterSpacing, LineHeight, NodeId, NodeKind, TextData, TextStyle};
use figcraft_geom::Rect;
use serde_json::{Map, Value, json};

use super::hit::totals;
use super::run::{Play, Run, run_watched};
use super::{parse, scenario};
use crate::check::Found;
use crate::error::{bad_param, prose};
use crate::params::{f64_of, get, id_of};
use crate::proto_hit::{Detail, Look, Verdict};
use crate::proto_sim::{Dress, Sim};
use crate::proto_view;
use crate::{Result, Session, bad};

pub(super) const CMD: &str = "proto.stress";
const OVERLAP: &str = "text.overlap";
const BROKEN: &str = "text.brokenWord";

const MAX_SIZES: usize = 12;
const MAX_TEXTS: usize = 8;
const MAX_CELLS: usize = 48;
const MAX_SCREENS: usize = 40;
const MAX_TRY: usize = 50;
/// The sizes a screen can be tried at (px).
const SIDES: std::ops::RangeInclusive<f64> = 40.0..=10_000.0;
/// Problems listed; the rest are counted.
const MAX_PROBLEMS: usize = 100;
/// The most text layers of one screen compared with each other for overlap.
const MAX_TEXT_LAYERS: usize = 400;
/// How much `enlarged` text grows (WCAG 2.2 SC 1.4.4 Resize Text: up to 200 percent).
const ENLARGED: f64 = 2.0;

/// What this doesn't answer, said with every result.
const LIMITS: [&str; 5] = [
    "frames are resized as a responsive prototype resizes them (constraints and auto layout); how the design should change at another size is not known to it",
    "only what the scenarios show, or the screens asked for as they open, is looked at",
    "texts bound to a variable are changed as they are shown: the variable, the conditions that read it and what a scenario expects a text to read keep the prototype's value",
    "steps are simulated and hit tests worked out from the layout; nobody watched the player, and no real device, browser or system text-size setting was used",
    "whether a layout reads well at a size is for a person to judge: look at the picture (proto.snapshot with `as`)",
];

/// What a copy's texts are changed to.
#[derive(Clone, Debug, PartialEq)]
enum Texts {
    AsIs,
    Long,
    BigNumbers,
    Unbroken,
    Empty,
    Enlarged,
    Given { name: String, set: BTreeMap<NodeId, String> },
}

const TEXTS: [(&str, Texts); 6] = [
    ("asIs", Texts::AsIs),
    ("long", Texts::Long),
    ("bigNumbers", Texts::BigNumbers),
    ("unbroken", Texts::Unbroken),
    ("empty", Texts::Empty),
    ("enlarged", Texts::Enlarged),
];

impl Texts {
    fn name(&self) -> &str {
        match self {
            Texts::Given { name, .. } => name,
            _ => TEXTS.iter().find(|(_, t)| t == self).map_or("asIs", |(n, _)| n),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Size {
    width: f64,
    height: Option<f64>,
}

/// A copy to look at: `size: None` is the design's own.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Case {
    size: Option<Size>,
    texts: Texts,
}

impl Case {
    /// The texts a variable decides, changed as the copy shows them ([`Sim::dressed`]).
    pub(crate) fn dress(&self) -> Option<Dress> {
        let texts = self.texts.clone();
        (texts != Texts::AsIs).then(|| -> Dress { Arc::new(move |doc| retext(doc, &texts, true)) })
    }
}

fn shown(v: &Value) -> String {
    figcraft_format::clip(&v.to_string(), 60)
}

fn size(cmd: &str, key: &str, v: &Value) -> Result<Size> {
    let side = |v: &Value, what: &str| {
        let x = f64_of(v).filter(|x| SIDES.contains(x));
        x.ok_or_else(|| bad_param(cmd, key, format!("`{key}`: {what} must be a number from {} to {} (got {})", SIDES.start(), SIDES.end(), shown(v))))
    };
    let Some(o) = v.as_object() else { return Ok(Size { width: side(v, "a width")?, height: None }) };
    let width = o.get("width").ok_or_else(|| bad_param(cmd, key, format!("`{key}`: a size needs a `width`")))?;
    Ok(Size { width: side(width, "`width`")?, height: o.get("height").filter(|h| !h.is_null()).map(|h| side(h, "`height`")).transpose()? })
}

fn texts(cmd: &str, key: &str, doc: &Document, v: &Value) -> Result<Texts> {
    let known = || TEXTS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ");
    let form = || bad_param(cmd, key, format!("`{key}`: a kind of text is {} or {{name, set: {{layer id: text}}}} (got {})", known(), shown(v)));
    if let Some(name) = v.as_str() {
        return TEXTS.iter().find(|(n, _)| *n == name).map(|(_, t)| t.clone()).ok_or_else(form);
    }
    let o = v.as_object().ok_or_else(form)?;
    let (Some(name), Some(given)) = (o.get("name").and_then(Value::as_str), o.get("set").and_then(Value::as_object)) else { return Err(form()) };
    let mut set = BTreeMap::new();
    for (layer, text) in given {
        let id = id_of(&json!(layer)).filter(|id| doc.node(*id).is_some_and(|n| matches!(n.kind, NodeKind::Text(_))));
        let id = id.ok_or_else(|| bad_param(cmd, key, format!("`{key}`: `{}` isn't a text layer", prose(layer))))?;
        set.insert(id, parse::text(cmd, text, &format!("{key}.set.{id}"))?);
    }
    if set.is_empty() || name.trim().is_empty() {
        return Err(form());
    }
    Ok(Texts::Given { name: figcraft_format::clip(name.trim(), 60), set })
}

/// `as: {width?, text?}` of [`crate::proto_snapshot`]: the copy a picture is taken of.
pub(crate) fn case(cmd: &str, doc: &Document, p: &Value) -> Result<Option<Case>> {
    let Some(v) = get(p, "as") else { return Ok(None) };
    let o = v.as_object().filter(|o| o.keys().all(|k| ["width", "text"].contains(&k.as_str())));
    let o = o.ok_or_else(|| bad_param(cmd, "as", format!("`as` must be an object {{width, text}} (got {})", shown(v))))?;
    let size = o.contains_key("width").then(|| size(cmd, "as", v)).transpose()?;
    let texts = o.get("text").map(|t| texts(cmd, "as", doc, t)).transpose()?.unwrap_or(Texts::AsIs);
    Ok(Some(Case { size, texts }))
}

/// `text` with its own words added until it is 40% longer, a short one (a label) twice as long.
fn longer(text: &str) -> String {
    let len = text.chars().count();
    let goal = if len <= 10 { len * 2 } else { len + len * 2 / 5 };
    let (mut out, mut count) = (text.trim_end().to_string(), len);
    for word in text.split_whitespace().cycle() {
        if count >= goal {
            break;
        }
        out.push(' ');
        out.push_str(word);
        count += 1 + word.chars().count();
    }
    out
}

/// A number or an amount with its first group of digits three digits longer; `None` for other
/// text (times and dates keep their digits).
fn bigger_number(text: &str) -> Option<String> {
    let (digits, letters) = text.chars().fold((0, 0), |(d, l), c| (d + usize::from(c.is_ascii_digit()), l + usize::from(c.is_alphabetic())));
    if digits == 0 || letters > digits + 3 || text.contains([':', '/']) {
        return None;
    }
    let end = text
        .find(|c: char| c.is_ascii_digit())
        .and_then(|at| text.get(at..).map(|t| at + t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len())))?;
    Some(format!("{}888{}", text.get(..end)?, text.get(end..)?))
}

/// The texts of `doc` changed as `texts` says, laid out again: those a variable decides
/// (`bound`, which are let go of it) or the others.
fn retext(doc: &mut Document, texts: &Texts, bound: bool) {
    if *texts == Texts::AsIs {
        return;
    }
    let before = doc.clone();
    let field = if *texts == Texts::Enlarged { "fontSize" } else { "characters" };
    let mut any = false;
    for n in before.nodes().filter(|n| n.bound.contains_key(field) == bound) {
        let NodeKind::Text(t) = &n.kind else { continue };
        let Some(new) = changed(t, n.id, texts) else { continue };
        let Some(n) = doc.node_mut(n.id) else { continue };
        n.bound.remove(field);
        if let NodeKind::Text(t) = &mut n.kind {
            *t = new;
            any = true;
        }
    }
    if any {
        crate::normalize(doc, &before);
    }
}

/// Everything about the size of the text, as zooming it does: a line height in px grows with it.
fn enlarge(s: &mut TextStyle) {
    s.font_size *= ENLARGED;
    if let LineHeight::Pixels(v) = &mut s.line_height {
        *v *= ENLARGED;
    }
    if let LetterSpacing::Pixels(v) = &mut s.letter_spacing {
        *v *= ENLARGED;
    }
}

fn changed(t: &TextData, id: NodeId, texts: &Texts) -> Option<TextData> {
    let characters = match texts {
        Texts::AsIs => return None,
        Texts::Enlarged => {
            let mut t = t.clone();
            enlarge(&mut t.style);
            t.runs.iter_mut().for_each(|r| enlarge(&mut r.style));
            t.paragraph_spacing *= ENLARGED;
            return Some(t);
        }
        Texts::Long => t.characters.chars().any(char::is_alphabetic).then(|| longer(&t.characters)),
        Texts::BigNumbers => bigger_number(&t.characters),
        // A space that doesn't break the line: a word as long as the text.
        Texts::Unbroken => Some(t.characters.replace(' ', "\u{a0}")),
        Texts::Empty => Some(String::new()),
        Texts::Given { set, .. } => set.get(&id).cloned(),
    }?;
    if characters == t.characters {
        return None;
    }
    let kept = characters.chars().count();
    let mut t = TextData { characters, saved_breaks: None, ..t.clone() };
    t.runs.retain(|r| r.start < kept);
    t.runs.iter_mut().for_each(|r| r.end = r.end.min(kept));
    Some(t)
}

/// Make `doc` the copy `case` asks for, with `frames` at its size. The texts a variable decides
/// are changed as the copy is played ([`Case::dress`]).
fn become_case(doc: &mut Document, case: &Case, frames: &[NodeId]) {
    retext(doc, &case.texts, false);
    if let Some(size) = case.size {
        for f in frames {
            if let Some(h) = doc.node(*f).map(|n| n.height) {
                crate::cmd::proto::respond(doc, *f, (size.width, h));
            }
        }
    }
}

/// [`become_case`] for a picture: the screens as wide as `start` take the size.
pub(crate) fn copy_as(doc: &Document, start: NodeId, case: &Case) -> Document {
    let mut copy = doc.clone();
    let width = |id: NodeId| doc.node(id).map(|n| n.width);
    let screens = doc.page_of(start).map(|p| doc.top_frames(p)).unwrap_or_default();
    let frames: Vec<NodeId> = screens.into_iter().filter(|f| width(*f) == width(start)).collect();
    become_case(&mut copy, case, &frames);
    copy
}

/// What a problem is, from copy to copy.
type Key = (&'static str, Vec<NodeId>, String);

/// Where a problem was first seen: the scenario, how many of its steps were taken, the screen.
#[derive(Clone)]
struct Place {
    scenario: Option<String>,
    step: usize,
    screen: NodeId,
    /// On the screen or overlay that holds it (x, y, width, height).
    area: Option<[f64; 4]>,
}

#[derive(Clone)]
struct Problem {
    found: Found,
    place: Place,
}

/// What looking at one copy gave.
#[derive(Default)]
struct Seen {
    problems: BTreeMap<Key, Problem>,
    runs: Vec<Run>,
    /// The screens and overlays shown.
    frames: BTreeSet<NodeId>,
}

/// What is walked through every copy.
struct Plan<'a> {
    scenarios: Vec<&'a Scenario>,
    /// Looked at as they open.
    screens: Vec<NodeId>,
    /// Take the size.
    frames: Vec<NodeId>,
}

fn round(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Layer `id` on the screen or overlay it is in.
fn area(doc: &Document, id: NodeId) -> Option<[f64; 4]> {
    let (b, f) = (doc.world_bounds(id)?, doc.world_bounds(doc.top_level_frame(id)?)?);
    let r = [b.x0 - f.x0, b.y0 - f.y0, b.width(), b.height()];
    r.iter().all(|v| v.is_finite()).then(|| r.map(round))
}

/// The lines text layer `id` draws, as boxes on the page (upright text only), as far as the
/// frames around it that clip their content let them show.
fn lines(doc: &Document, id: NodeId) -> Vec<Rect> {
    let Some((n, t)) = doc.node(id).and_then(|n| if let NodeKind::Text(t) = &n.kind { Some((n, t)) } else { None }) else { return Vec::new() };
    let to_page = doc.world_transform(id);
    let [_, b, c, ..] = to_page.as_coeffs();
    if t.path.is_some() || b.abs() > 1e-6 || c.abs() > 1e-6 || !crate::fonts::lays_out(t) {
        return Vec::new();
    }
    let cuts = |a: &NodeId| doc.node(*a).is_some_and(|n| n.clip && n.kind.is_frame_like());
    let shows: Vec<Rect> = doc.ancestors(id).into_iter().filter(cuts).filter_map(|a| doc.world_bounds(a)).collect();
    let l = figcraft_text::layout_cached(t, Some(n.width), Some(n.height));
    let line = |line: &figcraft_text::Line| {
        let glyphs = l.glyphs.get(line.glyph_start..line.glyph_end)?;
        let x0 = glyphs.iter().map(|g| g.x.min(g.x + g.advance)).fold(f64::INFINITY, f64::min);
        let x1 = glyphs.iter().map(|g| g.x.max(g.x + g.advance)).fold(f64::NEG_INFINITY, f64::max);
        (x1 > x0).then(|| figcraft_geom::transform_rect_bbox(to_page, Rect::new(x0, line.top, x1, line.top + line.height)))
    };
    let cut = |r: Rect| shows.iter().fold(r, |r, by| r.intersect(*by));
    l.lines.iter().filter_map(line).map(cut).filter(|r| r.width() > 0.0 && r.height() > 0.0).collect()
}

/// The word of `text` that a line ends in the middle of ("08:3|0"), when its box is too narrow for
/// it. Writing that breaks between any two letters has no such word, and one held together on
/// purpose (by no-break spaces) breaks where it must.
fn broken_word(t: &TextData, l: &figcraft_text::TextLayout) -> Option<String> {
    let chars: Vec<char> = t.characters.chars().collect();
    let anywhere = |c: char| matches!(u32::from(c), 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x2E80..);
    let letter = |c: char| (c.is_alphanumeric() || matches!(u32::from(c), 0x0300..=0x036F)) && !anywhere(c);
    let space = |c: &char| c.is_whitespace() && *c != '\u{a0}';
    l.lines.iter().zip(l.lines.iter().skip(1)).filter(|(line, _)| !line.para_end && !line.break_after).find_map(|(_, next)| {
        let at = next.char_start;
        let (a, b) = (*chars.get(at.checked_sub(1)?)?, *chars.get(at)?);
        if !(letter(b) && (letter(a) || matches!(a, ':' | '.' | ',' | '\''))) {
            return None;
        }
        let from = chars.get(..at)?.iter().rposition(space).map_or(0, |i| i + 1);
        let to = chars.get(at..)?.iter().position(space).map_or(chars.len(), |i| at + i);
        let word = chars.get(from..to)?;
        (!word.contains(&'\u{a0}')).then(|| word.iter().collect())
    })
}

/// `text.brokenWord`: a word split over two lines without a hyphen because its box is narrower
/// than the word.
fn broken_words(doc: &Document, root: NodeId) -> Vec<Found> {
    let mut out = Vec::new();
    for id in crate::design::shown_layers(doc, &[root]) {
        let Some((n, t)) = doc.node(id).and_then(|n| if let NodeKind::Text(t) = &n.kind { Some((n, t)) } else { None }) else { continue };
        if t.path.is_some() || !crate::fonts::lays_out(t) {
            continue;
        }
        let Some(word) = broken_word(t, &figcraft_text::layout_cached(t, Some(n.width), Some(n.height))) else { continue };
        out.push(Found {
            rule: BROKEN,
            severity: Severity::Major,
            nodes: vec![id],
            subject: String::new(),
            message: format!("the word \"{}\" of the text {} is split over two lines", prose(&word), crate::proto_sim::label(doc, id)),
            evidence: format!("its box is {} px wide, narrower than the word", round(n.width)),
            suggestion: "give it more width: less padding around it, fewer things beside it, or let the row wrap".into(),
        });
    }
    out
}

/// `text.overlap`: two texts drawn over each other on one screen. Text under or over anything
/// else may be meant (a badge on a picture); two texts in the same place can't both be read.
fn overlapping(doc: &Document, root: NodeId) -> Vec<Found> {
    let texts: Vec<NodeId> = crate::design::shown_layers(doc, &[root])
        .into_iter()
        .filter(|id| doc.node(*id).is_some_and(|n| matches!(n.kind, NodeKind::Text(_)) && n.opacity > 0.0))
        .take(MAX_TEXT_LAYERS)
        .collect();
    let drawn: Vec<(NodeId, Vec<Rect>)> = texts.into_iter().map(|id| (id, lines(doc, id))).filter(|(_, l)| !l.is_empty()).collect();
    // A shared edge or the air in a line's height isn't an overlap.
    let over = |a: &Rect, b: &Rect| {
        let r = a.intersect(*b);
        r.width() > 2.0 && r.height() > a.height().min(b.height()) * 0.3
    };
    let mut out = Vec::new();
    for (i, (a, la)) in drawn.iter().enumerate() {
        for (b, lb) in drawn.iter().skip(i + 1) {
            let Some((x, y)) = la.iter().find_map(|x| lb.iter().find(|y| over(x, y)).map(|y| (x, y))) else { continue };
            let r = x.intersect(*y);
            let name = |id: NodeId| crate::proto_sim::label(doc, id);
            out.push(Found {
                rule: OVERLAP,
                severity: Severity::Major,
                nodes: vec![*a, *b],
                subject: String::new(),
                message: format!("the texts {} and {} are drawn over each other", name(*a), name(*b)),
                evidence: format!("a line of one lies {}×{} px over a line of the other", round(r.width()), round(r.height())),
                suggestion: "put them in an auto layout stack, or let the box of the longer one grow and push the other".into(),
            });
        }
    }
    out
}

/// Look at `doc` as `case`: walk the plan through a copy and measure what shows on the way.
fn look_at(doc: &Document, case: &Case, plan: &Plan<'_>) -> Seen {
    let mut copy = doc.clone();
    become_case(&mut copy, case, &plan.frames);
    let dress = case.dress();
    let device = |start: NodeId| {
        let size = case.size?;
        let own = proto_view::page_settings(&copy, start).device().map(|d| d.height);
        size.height.or(own).map(|h| (size.width, h))
    };
    let seen = RefCell::new(Seen::default());
    let measured: RefCell<HashSet<String>> = RefCell::default();
    let measure = |sim: &Sim, scenario: Option<&str>, step: usize| {
        // Many scenarios begin alike: a state is measured once.
        let state = serde_json::to_value(sim.state()).unwrap_or_default();
        let part = |k: &str| state.get(k).map(Value::to_string).unwrap_or_default();
        let key = ["screen", "overlays", "variables", "modes", "variants"].map(part).join("|");
        if !measured.borrow_mut().insert(key) {
            return;
        }
        let d = sim.document();
        let mut out = seen.borrow_mut();
        for root in std::iter::once(sim.screen()).chain(sim.overlays().iter().map(|o| o.id)) {
            out.frames.insert(root);
            let mut found = crate::design::measured(d, &[root]);
            found.extend(overlapping(d, root));
            found.extend(broken_words(d, root));
            for f in found {
                let area = f.nodes.first().and_then(|id| area(d, *id));
                let place = Place { scenario: scenario.map(str::to_string), step, screen: root, area };
                out.problems.entry((f.rule, f.nodes.clone(), f.subject.clone())).or_insert(Problem { found: f, place });
            }
        }
    };
    for sc in &plan.scenarios {
        let look = Look { viewport: device(sc.start), scroll: None };
        let mut step = 0;
        let how = Play { stop_on_failure: true, look: Some((&look, Detail::Quick)), dress: dress.as_ref() };
        let run = run_watched(&copy, sc.start, &sc.steps, &sc.expect, how, &mut |sim| {
            measure(sim, Some(&sc.id), step);
            step += 1;
        });
        let mut out = seen.borrow_mut();
        let mut add = |found: Found, step: usize, screen: NodeId, id: Option<NodeId>| {
            let place = Place { scenario: Some(sc.id.clone()), step, screen, area: id.and_then(|id| area(&copy, id)) };
            out.problems.entry((found.rule, id.into_iter().collect(), found.subject.clone())).or_insert(Problem { found, place });
        };
        for (i, (s, r)) in sc.steps.iter().zip(&run.steps).enumerate() {
            let Some(hit) = r.hit.as_ref().filter(|h| h.verdict == Verdict::Contradicted) else { continue };
            let node = if let StepAction::Gesture { node, .. } = &s.action { Some(*node) } else { None };
            let blockers = hit.blockers.iter().map(|b| b.layer.id);
            let found = Found {
                rule: scenario::BLOCKED,
                severity: Severity::Major,
                nodes: node.into_iter().chain(blockers).collect(),
                subject: String::new(),
                message: hit.message.clone(),
                evidence: format!("step {} of scenario {} ({}), at {}×{} px", i + 1, sc.id, prose(&sc.name), hit.viewport.width, hit.viewport.height),
                suggestion: "make room for it, let the frame around it scroll, or move what covers it".into(),
            };
            add(found, i, hit.frame.as_ref().map_or(sc.start, |f| f.id), node);
        }
        if !run.passed {
            add(scenario::failure(&copy, sc, &run), run.failed_step.unwrap_or(sc.steps.len()), sc.start, None);
        }
        out.runs.push(run);
    }
    for start in &plan.screens {
        run_watched(&copy, *start, &[], &Expect::default(), Play { dress: dress.as_ref(), ..Play::PLAIN }, &mut |sim| measure(sim, None, 0));
    }
    seen.into_inner()
}

/// The list at `key`, of 1 to `most` entries.
fn list<'a>(p: &'a Value, key: &str, most: usize) -> Result<Option<&'a Vec<Value>>> {
    let Some(v) = get(p, key) else { return Ok(None) };
    let l = v.as_array().filter(|l| (1..=most).contains(&l.len()));
    l.map(Some).ok_or_else(|| bad_param(CMD, key, format!("`{key}` must be a list of 1 to {most} (got {})", shown(v))))
}

fn plan<'a>(s: &Session, doc: &'a Document, p: &Value) -> Result<Plan<'a>> {
    let stored = &doc.design.scenarios;
    let scenarios = match list(p, "scenarios", stored.len().max(1))? {
        Some(l) => l
            .iter()
            .map(|v| {
                let id = v.as_str().unwrap_or_default();
                stored
                    .iter()
                    .find(|sc| sc.id == id)
                    .ok_or_else(|| bad_param(CMD, "scenarios", format!("`scenarios`: there is no scenario {}", shown(v))))
            })
            .collect::<Result<Vec<_>>>()?,
        None if get(p, "screens").is_some() => Vec::new(),
        None => stored.iter().collect(),
    };
    let screens = match list(p, "screens", MAX_SCREENS)? {
        Some(l) => l
            .iter()
            .map(|v| {
                let id = id_of(v).filter(|id| doc.top_level_frame(*id) == Some(*id));
                id.ok_or_else(|| bad_param(CMD, "screens", format!("`screens`: {} isn't a top-level frame", shown(v))))
            })
            .collect::<Result<Vec<_>>>()?,
        None if scenarios.is_empty() => doc.top_frames(s.ds()?.page).into_iter().take(MAX_SCREENS).collect(),
        None => Vec::new(),
    };
    if screens.is_empty() && scenarios.is_empty() {
        return Err(bad(CMD, "nothing to look at: the page has no screen and the file no scenario"));
    }
    Ok(Plan { scenarios, screens, frames: Vec::new() })
}

/// The commands a proposed edit may be made of: those that change layers and what they share.
/// Nothing that reaches past the document.
const TRIED: [&str; 14] = [
    "node.",
    "frame.",
    "layout.",
    "text.",
    "object.",
    "arrange.",
    "align.",
    "fill.",
    "stroke.",
    "effect.",
    "style.",
    "variable.",
    "component.",
    "instance.",
];

/// `doc` with the commands in `try` run on it.
fn tried(s: &Session, doc: &Document, steps: &[Value]) -> Result<Document> {
    let mut copy = Session::new();
    copy.docs = vec![crate::DocState::new(doc.clone(), None)];
    copy.active = 0;
    if let (Ok(from), Ok(to)) = (s.ds(), copy.ds_mut()) {
        to.page = from.page;
    }
    for (i, step) in steps.iter().enumerate() {
        let no = |why: String| bad_param(CMD, "try", format!("`try[{i}]`: {why}"));
        let cmd = step.get("command").and_then(Value::as_str).ok_or_else(|| no("needs a `command`".into()))?;
        let spec = crate::cmd::find_command(cmd).ok_or_else(|| no(format!("there is no command `{}`", prose(cmd))))?;
        if !spec.history || !TRIED.iter().any(|t| cmd.starts_with(t)) {
            return Err(no(format!("`{cmd}` can't be tried: only undoable commands that edit layers, styles, variables and components can")));
        }
        let none = json!({});
        copy.execute_as(s.agent.as_deref(), cmd, step.get("params").unwrap_or(&none)).map_err(|e| no(e.to_string()))?;
    }
    Ok(copy.doc()?.clone())
}

/// The cells of a matrix, and what the design's own size and texts show.
struct Matrix {
    design: Seen,
    cells: Vec<Seen>,
}

fn matrix(doc: &Document, cases: &[Case], plan: &mut Plan<'_>) -> Matrix {
    let own = Case { size: None, texts: Texts::AsIs };
    let design = look_at(doc, &own, plan);
    // The screens take the size, and the sheets as wide as they are; a dialog keeps its own.
    let width = |id: NodeId| doc.node(id).map_or(0.0, |n| n.width);
    let widest = plan.scenarios.iter().map(|s| s.start).chain(plan.screens.iter().copied()).map(width).fold(0.0, f64::max);
    plan.frames = design.frames.iter().copied().filter(|f| (width(*f) - widest).abs() < 0.5 || plan.screens.contains(f)).collect();
    Matrix { cells: cases.iter().map(|c| look_at(doc, c, plan)).collect(), design }
}

fn named(doc: &Document, id: NodeId) -> Value {
    json!({"id": id, "name": doc.node(id).map(|n| n.name.as_str()).unwrap_or_default()})
}

fn problem(doc: &Document, p: &Problem, cells: &[usize]) -> Value {
    let f = &p.found;
    let mut place = json!({"screen": named(doc, p.place.screen), "stepsTaken": p.place.step});
    if let Some(o) = place.as_object_mut() {
        if let Some(sc) = &p.place.scenario {
            o.insert("scenario".into(), json!(sc));
        }
        if let Some(a) = p.place.area {
            o.insert("area".into(), json!(a));
        }
    }
    json!({
        "rule": f.rule,
        "severity": f.severity,
        "nodes": f.nodes.iter().map(|id| named(doc, *id)).collect::<Vec<_>>(),
        "message": f.message,
        "evidence": f.evidence,
        "suggestion": f.suggestion,
        "cells": cells,
        "where": place,
    })
}

/// Problems with the cells they are in, worst and most widespread first.
fn grouped<'a>(cells: impl Iterator<Item = (usize, &'a Key, &'a Problem)>) -> Vec<(&'a Key, &'a Problem, Vec<usize>)> {
    let mut by: BTreeMap<&Key, (&Problem, Vec<usize>)> = BTreeMap::new();
    for (i, k, p) in cells {
        by.entry(k).or_insert((p, Vec::new())).1.push(i);
    }
    let mut out: Vec<_> = by.into_iter().map(|(k, (p, cells))| (k, p, cells)).collect();
    out.sort_by_key(|(_, p, cells)| (p.found.severity, std::cmp::Reverse(cells.len())));
    out
}

pub(super) fn stress(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let sizes = list(p, "sizes", MAX_SIZES)?
        .ok_or_else(|| bad_param(CMD, "sizes", "`sizes` is required: the widths to try, like [320, 390, {\"width\": 390, \"height\": 568}]"))?;
    let sizes = sizes.iter().map(|v| size(CMD, "sizes", v)).collect::<Result<Vec<_>>>()?;
    let kinds = match list(p, "texts", MAX_TEXTS)? {
        Some(l) => l.iter().map(|v| texts(CMD, "texts", doc, v)).collect::<Result<Vec<_>>>()?,
        None => vec![Texts::AsIs],
    };
    let cases: Vec<Case> = kinds.iter().flat_map(|t| sizes.iter().map(|z| Case { size: Some(*z), texts: t.clone() })).collect();
    if cases.len() > MAX_CELLS {
        return Err(bad(
            CMD,
            format!(
                "{} sizes with {} kinds of text are {} copies to look at, at most {MAX_CELLS}: ask in parts",
                sizes.len(),
                kinds.len(),
                cases.len()
            ),
        ));
    }
    let edit = list(p, "try", MAX_TRY)?.map(|steps| tried(s, doc, steps)).transpose()?;
    let mut plan = plan(s, doc, p)?;
    let m = matrix(doc, &cases, &mut plan);
    let own_width = plan.frames.iter().filter_map(|f| doc.node(*f)).map(|n| n.width).fold(0.0, f64::max);
    let cells: Vec<Value> = cases.iter().zip(&m.cells).enumerate().map(|(i, (c, seen))| cell(i, c, seen, &m.design, own_width)).collect();
    let all = grouped(m.cells.iter().enumerate().flat_map(|(i, c)| c.problems.iter().map(move |(k, p)| (i, k, p))));
    let (new, known): (Vec<_>, Vec<_>) = all.into_iter().partition(|(k, ..)| !m.design.problems.contains_key(k));
    let new_total = new.len();
    let mut out = json!({
        "simulated": true,
        "designed": {"width": own_width, "problems": m.design.problems.len()},
        "resized": plan.frames.iter().map(|f| named(doc, *f)).collect::<Vec<_>>(),
        "cells": cells,
        "problems": new.iter().take(MAX_PROBLEMS).map(|(_, p, cells)| problem(doc, p, cells)).collect::<Vec<_>>(),
        "more": new_total.saturating_sub(MAX_PROBLEMS),
        "atDesign": known.iter().take(MAX_PROBLEMS).map(|(k, p, cells)| json!({"rule": k.0, "nodes": p.found.nodes, "message": p.found.message, "cells": cells})).collect::<Vec<_>>(),
        "missingFonts": crate::fonts::missing(doc).into_iter().map(|m| json!({"family": m.family, "layers": m.layers})).collect::<Vec<_>>(),
        "limits": LIMITS,
    });
    if let (Some(o), Some(edit)) = (out.as_object_mut(), edit) {
        let after = matrix(&edit, &cases, &mut plan);
        o.insert("tried".into(), compare(doc, &edit, &m, &after));
    }
    Ok(out)
}

fn cell(index: usize, c: &Case, seen: &Seen, design: &Seen, own_width: f64) -> Value {
    let width = c.size.map_or(own_width, |s| s.width);
    // What the size and the texts are to the design: its own, one it may be expected to follow,
    // or a question asked of it.
    let kind = match (c.texts == Texts::AsIs, (width - own_width).abs() < 0.5) {
        (true, true) => "designed",
        (true, false) => "adaptation",
        (false, _) => "exploratory",
    };
    let hits = totals(&seen.runs);
    let mut v = json!({
        "index": index,
        "width": width,
        "text": c.texts.name(),
        "kind": kind,
        "newProblems": seen.problems.keys().filter(|k| !design.problems.contains_key(k)).count(),
        "scenarios": {"run": seen.runs.len(), "failed": seen.runs.iter().filter(|r| !r.passed).count()},
        "pointerSteps": {"tested": hits.get("tested"), "contradicted": hits.get("contradicted"), "inconclusive": hits.get("inconclusive")},
    });
    if let (Some(o), Some(h)) = (v.as_object_mut(), c.size.and_then(|s| s.height)) {
        o.insert("height".into(), json!(h));
    }
    v
}

/// What an edit mends and breaks, over the whole matrix and at the design's own size.
fn compare(doc: &Document, edit: &Document, before: &Matrix, after: &Matrix) -> Value {
    let only = |a: &Matrix, b: &Matrix, doc: &Document| -> Vec<Value> {
        let gone = |a: &Seen, b: &Seen| {
            a.problems.iter().filter(|(k, _)| !b.problems.contains_key(k)).map(|(k, p)| (k.clone(), p.clone())).collect::<Vec<_>>()
        };
        let cells: Vec<(usize, (Key, Problem))> =
            a.cells.iter().zip(&b.cells).enumerate().flat_map(|(i, (a, b))| gone(a, b).into_iter().map(move |x| (i, x))).collect();
        let own = gone(&a.design, &b.design);
        let mut list: Vec<Value> = grouped(cells.iter().map(|(i, (k, p))| (*i, k, p)))
            .into_iter()
            .map(|(k, p, cells)| {
                let mut v = problem(doc, p, &cells);
                if own.iter().any(|(o, _)| o == k)
                    && let Some(o) = v.as_object_mut()
                {
                    o.insert("atDesign".into(), json!(true));
                }
                v
            })
            .collect();
        for (_, p) in own.iter().filter(|(k, _)| !cells.iter().any(|(_, (c, _))| c == k)) {
            let mut v = problem(doc, p, &[]);
            if let Some(o) = v.as_object_mut() {
                o.insert("atDesign".into(), json!(true));
            }
            list.push(v);
        }
        list
    };
    let (mends, breaks) = (only(before, after, doc), only(after, before, edit));
    let stays: BTreeSet<&Key> =
        before.cells.iter().zip(&after.cells).flat_map(|(a, b)| a.problems.keys().filter(|k| b.problems.contains_key(k))).collect();
    let mut o = Map::new();
    o.insert("breaksNothing".into(), json!(breaks.is_empty()));
    o.insert("mended".into(), json!(mends.len()));
    o.insert("broken".into(), json!(breaks.len()));
    o.insert("stays".into(), json!(stays.len()));
    o.insert("mends".into(), json!(mends.into_iter().take(MAX_PROBLEMS).collect::<Vec<_>>()));
    o.insert("breaks".into(), json!(breaks.into_iter().take(MAX_PROBLEMS).collect::<Vec<_>>()));
    Value::Object(o)
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn texts_grow_by_their_own_words_and_numbers_by_digits() {
        assert_eq!(longer("Họ và tên"), "Họ và tên Họ và tên", "a label doubles and keeps its marks");
        assert_eq!(longer("Đăng ký lớp bơi cho bé"), "Đăng ký lớp bơi cho bé Đăng ký");
        assert_eq!(longer(""), "");
        let style = TextStyle { font_size: 16.0, line_height: LineHeight::Pixels(22.0), ..TextStyle::default() };
        let big = changed(&TextData { style, ..TextData::default() }, NodeId(1), &Texts::Enlarged).map(|t| (t.style.font_size, t.style.line_height));
        assert_eq!(big, Some((32.0, LineHeight::Pixels(44.0))), "lines of enlarged text don't close up");
        let n = |t| bigger_number(t);
        assert_eq!((n("12"), n("250.000 đ"), n("Còn 3")), (Some("12888".into()), Some("250888.000 đ".into()), Some("Còn 3888".into())));
        assert_eq!((n("09:30"), n("12/5"), n("Thay lốp xe 26 inch"), n("Tên")), (None, None, None, None), "times, dates and words keep theirs");
    }
}
