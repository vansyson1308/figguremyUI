//! `proto.hitTest`: whether a pointer over a layer reaches it in a state of the prototype; and
//! the `hitTest` option of the commands that run steps, which asks it of every step made with
//! the pointer, beside what the step does ([`crate::proto_hit`]).

use std::collections::HashMap;

use figcraft_doc::design::{Gesture, MAX_ENTRIES};
use figcraft_doc::proto::PrototypeSettings;
use figcraft_doc::{Document, NodeId};
use serde_json::{Map, Value, json};

use super::parse;
use super::run::{self, Run};
use crate::error::bad_param;
use crate::params::{bool_of, f64_of, get, id_of, opt_id};
use crate::proto_hit::{self, At, Detail, LIMITS, Look, Verdict};
use crate::proto_sim::Sim;
use crate::{Result, Session, bad};

pub(super) const CMD: &str = "proto.hitTest";

fn shown(v: &Value) -> String {
    figcraft_format::clip(&v.to_string(), 60)
}

/// The object `v`, refusing keys it doesn't take.
fn object<'a>(cmd: &str, key: &str, v: &'a Value, known: &[&str]) -> Result<&'a Map<String, Value>> {
    let form = known.join(", ");
    let o = v.as_object().ok_or_else(|| bad_param(cmd, key, format!("`{key}` must be an object {{{form}}} (got {})", shown(v))))?;
    match o.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(bad_param(cmd, key, format!("`{key}`: unknown key `{}` (it takes {form})", figcraft_format::clip(k, 40)))),
        None => Ok(o),
    }
}

fn number(cmd: &str, key: &str, o: &Map<String, Value>, field: &str) -> Result<f64> {
    let v = o.get(field).ok_or_else(|| bad_param(cmd, key, format!("`{key}.{field}` is required")))?;
    f64_of(v).filter(|x| x.is_finite()).ok_or_else(|| bad_param(cmd, key, format!("`{key}.{field}` must be a number (got {})", shown(v))))
}

/// `viewport: {width, height}`, as large as a prototype's custom screen may be.
pub(super) fn viewport(cmd: &str, p: &Value) -> Result<Option<(f64, f64)>> {
    let Some(v) = get(p, "viewport") else { return Ok(None) };
    let o = object(cmd, "viewport", v, &["width", "height"])?;
    let side = |field: &str| {
        let x = number(cmd, "viewport", o, field)?;
        PrototypeSettings::custom_side(x).filter(|s| (*s - x).abs() < 1e-9).ok_or_else(|| {
            bad_param(cmd, "viewport", format!("`viewport.{field}` must be a whole number from 1 to {} (got {x})", PrototypeSettings::CUSTOM_MAX))
        })
    };
    Ok(Some((side("width")?, side("height")?)))
}

/// The `hitTest` and `viewport` options of a command that runs steps: `None` leaves every step to
/// its layer, as ever.
pub(super) fn option(cmd: &str, p: &Value) -> Result<Option<Look>> {
    let on = match get(p, "hitTest") {
        Some(v) => bool_of(v).ok_or_else(|| bad_param(cmd, "hitTest", format!("`hitTest` must be true or false (got {})", shown(v))))?,
        None => false,
    };
    let viewport = viewport(cmd, p)?;
    match (on, viewport) {
        (true, viewport) => Ok(Some(Look { viewport, scroll: None })),
        (false, Some(_)) => Err(bad_param(cmd, "viewport", "`viewport` is the screen the hit test looks at: give `hitTest: true` with it")),
        (false, None) => Ok(None),
    }
}

/// How the steps of `runs` answered the hit test: counts, never a grade.
pub(super) fn totals<'a>(runs: impl IntoIterator<Item = &'a Run>) -> Value {
    let mut n = [0usize; 4];
    let mut tested = 0;
    for hit in runs.into_iter().flat_map(|r| &r.steps).filter_map(|s| s.hit.as_ref()) {
        tested += 1;
        let i = match hit.verdict {
            Verdict::Verified => 0,
            Verdict::Contradicted => 1,
            Verdict::Inconclusive => 2,
            Verdict::Unsupported => 3,
        };
        if let Some(c) = n.get_mut(i) {
            *c += 1;
        }
    }
    let [verified, contradicted, inconclusive, unsupported] = n;
    json!({
        "tested": tested,
        "verified": verified,
        "contradicted": contradicted,
        "inconclusive": inconclusive,
        "unsupported": unsupported,
        "method": "geometry",
        "limits": LIMITS,
    })
}

/// `at: {x, y, from?}`.
fn at(p: &Value) -> Result<Option<At>> {
    let Some(v) = get(p, "at") else { return Ok(None) };
    let o = object(CMD, "at", v, &["x", "y", "from"])?;
    let (x, y) = (number(CMD, "at", o, "x")?, number(CMD, "at", o, "y")?);
    match o.get("from").filter(|v| !v.is_null()) {
        None => Ok(Some(At::Layer(x, y))),
        Some(Value::String(s)) if s == "layer" => Ok(Some(At::Layer(x, y))),
        Some(Value::String(s)) if s == "screen" => Ok(Some(At::Screen(x, y))),
        Some(v) => Err(bad_param(CMD, "at", format!("`at.from` must be layer or screen (got {})", shown(v)))),
    }
}

/// `scroll: [{frame, x?, y?}]`: frames of what shows that scroll.
fn scroll(p: &Value, doc: &Document) -> Result<Option<HashMap<NodeId, (f64, f64)>>> {
    let Some(v) = get(p, "scroll") else { return Ok(None) };
    let list = v.as_array().ok_or_else(|| bad_param(CMD, "scroll", format!("`scroll` must be a list [{{frame, x, y}}] (got {})", shown(v))))?;
    if list.len() > MAX_ENTRIES {
        return Err(bad_param(CMD, "scroll", format!("`scroll`: {} entries, at most {MAX_ENTRIES}", list.len())));
    }
    let mut out = HashMap::new();
    for v in list {
        let o = object(CMD, "scroll", v, &["frame", "x", "y"])?;
        let id = o.get("frame").and_then(id_of).filter(|id| doc.contains(*id));
        let id = id.ok_or_else(|| bad_param(CMD, "scroll", format!("`scroll.frame` must be the id of a frame (got {})", shown(v))))?;
        let along = |field: &str| if o.get(field).is_some_and(|v| !v.is_null()) { number(CMD, "scroll", o, field) } else { Ok(0.0) };
        out.insert(id, (along("x")?, along("y")?));
    }
    Ok(Some(out))
}

pub(super) fn hit_test(s: &mut Session, p: &Value) -> Result<Value> {
    let steps = get(p, "steps").map(|v| parse::steps(CMD, v, "steps")).transpose()?.unwrap_or_default();
    let gesture = get(p, "gesture").map(|v| parse::gesture(CMD, v, "gesture")).transpose()?.unwrap_or(Gesture::Click);
    let (target, at) = (opt_id(CMD, p, "target")?, at(p)?);
    let ds = s.ds()?;
    let look = Look { viewport: viewport(CMD, p)?, scroll: scroll(p, &ds.doc)? };
    if let Some(t) = target.filter(|t| !ds.doc.contains(*t)) {
        return Err(bad_param(CMD, "target", format!("`target`: no layer {t}")));
    }
    let start = match opt_id(CMD, p, "start")? {
        Some(id) => id,
        // The screen the layer is on, when nothing has to happen first to get there.
        None => target
            .filter(|_| steps.is_empty())
            .and_then(|t| ds.doc.top_level_frame(t))
            .or_else(|| crate::cmd::proto::default_start(ds))
            .ok_or_else(|| bad(CMD, "no frame to start at: the page has no top-level frame"))?,
    };
    let mut sim = Sim::new(&ds.doc, start).map_err(|why| bad_param(CMD, "start", format!("`start`: {why}")))?;
    // The steps lead to the state that is asked about: one that fails leads somewhere else.
    for (i, step) in steps.iter().enumerate() {
        let failed = run::take(&mut sim, step).problems();
        if !failed.is_empty() {
            return Err(bad_param(CMD, "steps", format!("`steps[{i}]` fails, so the state asked about isn't reached: {}", failed.join("; "))));
        }
    }
    let mut out = match (target, at) {
        (Some(t), at) => json!(proto_hit::probe(&sim, t, gesture, at, &look, Detail::Full)),
        (None, Some(At::Screen(x, y))) => proto_hit::receiver_at(&sim, (x, y), gesture, &look).ok_or_else(|| bad(CMD, "the screen has no size"))?,
        (None, Some(At::Layer(..))) => return Err(bad_param(CMD, "at", "`at` counts from a layer: give `target`, or `from: \"screen\"`")),
        (None, None) => return Err(bad_param(CMD, "target", "`target` (a layer id) is required, or `at` with `from: \"screen\"`")),
    };
    if let Some(o) = out.as_object_mut() {
        o.insert("start".into(), json!(start));
        o.insert("stepsTaken".into(), json!(steps.len()));
        o.insert("simulated".into(), json!(true));
        o.insert("method".into(), json!("geometry"));
        o.insert("limits".into(), json!(LIMITS));
    }
    Ok(out)
}
