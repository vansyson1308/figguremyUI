//! Two people's edits of one design context, merged entry by entry: what each changed since the
//! context both started from is kept, so an assumption added on one side and a decision edited on
//! the other are both there afterwards.
//!
//! - Entries are the same when their identity is: an id (`A1`), a screen for an end of the flow, a
//!   screen with a kind and a name for a declared state, a layer for an alternative.
//! - Different fields of one entry merge. Where both sides changed the same field, the side that
//!   arrives (`mine`) wins, as with every other property of a live session.
//! - An entry removed on one side goes, unless the other side edited it since: then it stays, so
//!   nothing somebody just wrote vanishes unseen.
//! - What says whether a person stands behind an entry (its status, who accepted it) is one value.
//!   An acceptance holds for the words the person read: when the other side changed them at the
//!   same time, the entry stays the proposal it was.
//! - Two new entries that took the same id (a peer that doesn't number its own, see
//!   [`DesignContext::next_id`]) are two entries: the arriving one gets the next free id, and what
//!   its side wrote about it follows.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Map, Value};

use super::DesignContext;

type Object = Map<String, Value>;

/// How the entries of one list are told apart and what in them moves together.
struct List {
    key: &'static str,
    identity: &'static [&'static str],
    /// The fields that change as one value.
    together: &'static [&'static str],
    /// `together` says whether a person accepted the entry.
    accepts: bool,
}

const STANDING: &[&str] = &["status", "acceptedBy", "briefRevision"];

const LISTS: [List; 9] = [
    List { key: "assumptions", identity: &["id"], together: &["status", "evidence"], accepts: false },
    List { key: "decisions", identity: &["id"], together: STANDING, accepts: true },
    List { key: "scenarios", identity: &["id"], together: &[], accepts: false },
    List { key: "endStates", identity: &["node"], together: STANDING, accepts: true },
    List { key: "states", identity: &["frame", "kind", "name"], together: STANDING, accepts: true },
    List { key: "findings", identity: &["id"], together: &["status", "resolution", "verifiedBy", "verification", "recheck"], accepts: false },
    List { key: "alternatives", identity: &["id"], together: &["chosen", "decision", "proposal"], accepts: false },
    // What was seen, when and about what it was: one statement.
    List { key: "evidence", identity: &["id"], together: &["nodes", "passed", "result", "at", "basis", "recordedBy"], accepts: false },
    List { key: "handovers", identity: &["id"], together: &["at", "screens"], accepts: false },
];
const REQUIRED: List = List { key: "required", identity: &["id"], together: STANDING, accepts: true };
const MEMBERS: List = List { key: "members", identity: &["node"], together: &[], accepts: false };

/// Fields of the brief and of an alternative that are lists of texts, each its own entry.
const TEXTS: [&str; 2] = ["constraints", "success"];

/// A merged context, and the ids that `mine`'s new entries got because the other side had taken
/// theirs (`old → new`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Merged {
    pub context: DesignContext,
    pub renamed: BTreeMap<String, String>,
}

/// `mine` and `theirs`, both edited from `base`, as one. `theirs` is what stands already and
/// `mine` what arrives: where the two can't both be kept, `mine` wins.
///
/// An error only when a context doesn't turn to JSON and back, which a context the commands made
/// always does.
pub fn merge(base: &DesignContext, theirs: &DesignContext, mine: &DesignContext) -> Result<Merged, serde_json::Error> {
    combine(base, theirs, mine, true)
}

/// `now` without a change that turned `before` into `after`: undo. What somebody changed since
/// stays as they left it. An id that is in both `before` and `now` is one entry.
pub fn revert(after: &DesignContext, before: &DesignContext, now: &DesignContext) -> Result<DesignContext, serde_json::Error> {
    combine(after, before, now, false).map(|m| m.context)
}

/// `apart`: new entries on both sides with one id are two entries.
fn combine(base: &DesignContext, theirs: &DesignContext, mine: &DesignContext, apart: bool) -> Result<Merged, serde_json::Error> {
    if mine == base || mine == theirs {
        return Ok(Merged { context: theirs.clone(), renamed: BTreeMap::new() });
    }
    if theirs == base {
        return Ok(Merged { context: mine.clone(), renamed: BTreeMap::new() });
    }
    let (b, t, mut m) = (object(base)?, object(theirs)?, object(mine)?);
    let renamed = if apart { renumber(&b, &t, &mut m, theirs, mine) } else { BTreeMap::new() };
    let mut out = Object::new();
    for key in keys([&b, &t, &m]) {
        let (x, y, z) = (field(&b, &key), field(&t, &key), field(&m, &key));
        let value = match key.as_str() {
            "brief" => brief(&as_object(x), &as_object(y), &as_object(z)),
            "counters" => {
                let read = |v: &Value| BTreeMap::<String, u64>::deserialize(v).unwrap_or_default();
                serde_json::to_value(higher(&read(y), &read(z)))?
            }
            // Both sides counted their own changes of the brief: all of them happened.
            "briefRevision" => {
                let n = |v: &Value| v.as_u64().unwrap_or(0);
                Value::from(n(y).saturating_add(n(z).saturating_sub(n(x))))
            }
            _ => match LISTS.iter().find(|l| l.key == key) {
                Some(list) => entries(list, x, y, z),
                None => pick(x, y, z).clone(),
            },
        };
        if !value.is_null() {
            out.insert(key, value);
        }
    }
    Ok(Merged { context: serde_json::from_value(Value::Object(out))?, renamed })
}

/// [`merge`] when what `mine` was edited from isn't known (its author was away for longer than the
/// session remembers): new entries of both sides are kept, `mine` wins where both have an entry,
/// and what is missing from `mine` isn't taken for removed.
pub fn unrelated(theirs: &DesignContext, mine: &DesignContext) -> Result<Merged, serde_json::Error> {
    let mut base = theirs.clone();
    let m = mine;
    base.assumptions.retain(|x| m.assumptions.iter().any(|y| x.id == y.id));
    base.decisions.retain(|x| m.decisions.iter().any(|y| x.id == y.id));
    base.scenarios.retain(|x| m.scenarios.iter().any(|y| x.id == y.id));
    base.findings.retain(|x| m.findings.iter().any(|y| x.id == y.id));
    base.alternatives.retain(|x| m.alternatives.iter().any(|y| x.id == y.id));
    base.end_states.retain(|x| m.end_states.iter().any(|y| x.node == y.node));
    base.states.retain(|x| m.states.iter().any(|y| y.is(x.frame, x.kind, &x.name)));
    base.evidence.retain(|x| m.evidence.iter().any(|y| x.id == y.id));
    base.handovers.retain(|x| m.handovers.iter().any(|y| x.id == y.id));
    base.brief.required.retain(|x| m.brief.required.iter().any(|y| x.id == y.id));
    base.brief_revision = base.brief_revision.min(mine.brief_revision);
    if base == *theirs && *mine != *theirs {
        return Ok(Merged { context: mine.clone(), renamed: BTreeMap::new() });
    }
    merge(&base, theirs, mine)
}

/// The two merged, when that needs no choice between them: whichever arrives first, the same is
/// said. `None` when both changed one thing in different ways.
pub fn agreed(base: &DesignContext, a: &DesignContext, b: &DesignContext) -> Result<Option<DesignContext>, serde_json::Error> {
    let (ab, ba) = (merge(base, a, b)?.context, merge(base, b, a)?.context);
    // New entries stand in the order they arrived: that isn't a difference.
    let said = |c: &DesignContext| -> Result<Object, serde_json::Error> {
        let mut o = object(c)?;
        let sort = |v: &mut Value| {
            if let Value::Array(l) = v {
                l.sort_by_cached_key(Value::to_string);
            }
        };
        for list in &LISTS {
            if let Some(v) = o.get_mut(list.key) {
                sort(v);
            }
        }
        if let Some(Value::Object(brief)) = o.get_mut("brief") {
            brief.values_mut().for_each(sort);
        }
        Ok(o)
    };
    let same = said(&ab)? == said(&ba)?;
    Ok(same.then_some(ab))
}

/// Give the entries of `ctx` the ids of `renamed`, wherever an entry or what refers to it has the
/// old one: for a later edit made before its author learned of the new ids. An entry that already
/// has one of the new ids (its author gave it out meanwhile) gets the next id free in `now` too.
/// Returns the context and every id changed.
pub fn rename(
    ctx: &DesignContext,
    renamed: &BTreeMap<String, String>,
    now: &DesignContext,
) -> Result<(DesignContext, BTreeMap<String, String>), serde_json::Error> {
    if renamed.is_empty() {
        return Ok((ctx.clone(), BTreeMap::new()));
    }
    let mut v = serde_json::to_value(ctx)?;
    let mut all = renamed.clone();
    let mut counters = given(now, ctx);
    let lists = LISTS.iter().map(|l| v.get(l.key)).chain([v.get("brief").and_then(|b| b.get(REQUIRED.key))]);
    for id in lists.flatten().filter_map(Value::as_array).flatten().filter_map(|e| e.get("id").and_then(Value::as_str)) {
        if !renamed.contains_key(id)
            && renamed.values().any(|new| new == id)
            && let Some(new) = fresh(id, &mut counters)
        {
            all.insert(id.to_string(), new);
        }
    }
    follow(&mut v, &all);
    let mut out: DesignContext = serde_json::from_value(v)?;
    out.counters = counters;
    Ok((out, all))
}

/// The higher count for every prefix: no id either side gave out is given again.
fn higher(a: &BTreeMap<String, u64>, b: &BTreeMap<String, u64>) -> BTreeMap<String, u64> {
    let mut out = a.clone();
    for (key, n) in b {
        let top = out.entry(key.clone()).or_insert(0);
        *top = (*top).max(*n);
    }
    out
}

/// How far each prefix is counted, past every id in use on either side.
fn given(a: &DesignContext, b: &DesignContext) -> BTreeMap<String, u64> {
    let counted = |c: &DesignContext| {
        let mut c = c.clone();
        c.raise_counters();
        c.counters
    };
    higher(&counted(a), &counted(b))
}

/// The next free id of the same kind as `id` (`A3` → `A4`, `A3.2` → `A4.2`), counted.
fn fresh(id: &str, counters: &mut BTreeMap<String, u64>) -> Option<String> {
    let at = id.find(|c: char| c.is_ascii_digit())?;
    let (prefix, rest) = id.split_at_checked(at)?;
    let peer = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    let n = counters.entry(prefix.to_string()).or_insert(0);
    *n = n.saturating_add(1);
    Some(format!("{prefix}{n}{peer}"))
}

fn object(ctx: &DesignContext) -> Result<Object, serde_json::Error> {
    Ok(match serde_json::to_value(ctx)? {
        Value::Object(o) => o,
        _ => Object::new(),
    })
}

fn as_object(v: &Value) -> Object {
    v.as_object().cloned().unwrap_or_default()
}

/// A field, `null` when it is left out (its default).
fn field<'a>(o: &'a Object, key: &str) -> &'a Value {
    o.get(key).unwrap_or(&Value::Null)
}

/// Every key of the three, in order.
fn keys(of: [&Object; 3]) -> BTreeSet<String> {
    of.into_iter().flat_map(|o| o.keys().cloned()).collect()
}

/// The value one side changed; `mine` where both did.
fn pick<'a>(base: &'a Value, theirs: &'a Value, mine: &'a Value) -> &'a Value {
    if mine == base { theirs } else { mine }
}

fn brief(base: &Object, theirs: &Object, mine: &Object) -> Value {
    let mut out = Object::new();
    for key in keys([base, theirs, mine]) {
        let (x, y, z) = (field(base, &key), field(theirs, &key), field(mine, &key));
        let value = match key.as_str() {
            "required" => entries(&REQUIRED, x, y, z),
            k if TEXTS.contains(&k) => texts(x, y, z),
            _ => pick(x, y, z).clone(),
        };
        if !value.is_null() {
            out.insert(key, value);
        }
    }
    Value::Object(out)
}

/// A list of texts: those either side took out go, those either side added come.
fn texts(base: &Value, theirs: &Value, mine: &Value) -> Value {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let (x, y, z) = (list(base), list(theirs), list(mine));
    if y == x || z == x || y == z {
        return pick(base, theirs, mine).clone();
    }
    let mut out: Vec<Value> = y.iter().filter(|v| z.contains(v) || !x.contains(v)).cloned().collect();
    out.extend(z.iter().filter(|v| !x.contains(v) && !y.contains(v)).cloned());
    Value::Array(out)
}

/// What makes an entry of `list` itself, as text.
fn identity(list: &List, entry: &Value) -> String {
    let part = |key: &&str| match entry.get(key) {
        // Names and ids are looked up without case or surrounding space.
        Some(Value::String(s)) => s.trim().to_lowercase(),
        Some(v) => v.to_string(),
        None => String::new(),
    };
    list.identity.iter().map(part).collect::<Vec<_>>().join("\n")
}

/// The entries of a list by identity. The first with an identity has it, as the commands find it.
fn by_identity<'a>(list: &List, v: &'a Value) -> BTreeMap<String, &'a Value> {
    let mut out = BTreeMap::new();
    for e in v.as_array().into_iter().flatten() {
        out.entry(identity(list, e)).or_insert(e);
    }
    out
}

/// One list, in the order it stands in with the arriving entries after.
fn entries(list: &List, base: &Value, theirs: &Value, mine: &Value) -> Value {
    let (b, t, m) = (by_identity(list, base), by_identity(list, theirs), by_identity(list, mine));
    let mut order: Vec<&str> = Vec::new();
    let mut seen = BTreeSet::new();
    // The arriving order only where that side moved entries and the other didn't.
    let sequence = |v: &'_ Value| v.as_array().into_iter().flatten().map(|e| identity(list, e)).collect::<Vec<_>>();
    let (sb, st, sm) = (sequence(base), sequence(theirs), sequence(mine));
    let (first, second) = if st == sb { (&sm, &st) } else { (&st, &sm) };
    for id in first.iter().chain(second) {
        if seen.insert(id.as_str()) {
            order.push(id);
        }
    }
    let kept = order.into_iter().filter_map(|id| match (b.get(id), t.get(id), m.get(id)) {
        (Some(x), Some(y), Some(z)) => Some(entry(list, x, y, z)),
        // Removed on one side: gone, unless the other side changed it since.
        (Some(x), Some(e), None) | (Some(x), None, Some(e)) => (x != e).then(|| (*e).clone()),
        // Said on both sides (a state, an end of the flow): what a person accepted stands before
        // what is only proposed.
        (None, Some(y), Some(z)) => {
            let proposal = list.accepts && accepted(list, &as_object(y)) && !accepted(list, &as_object(z));
            Some(if proposal { (*y).clone() } else { (*z).clone() })
        }
        (None, Some(e), None) | (None, None, Some(e)) => Some((*e).clone()),
        (_, None, None) => None,
    });
    Value::Array(kept.collect())
}

fn entry(list: &List, base: &Value, theirs: &Value, mine: &Value) -> Value {
    if mine == base || mine == theirs {
        return theirs.clone();
    }
    if theirs == base {
        return mine.clone();
    }
    let (x, y, z) = (as_object(base), as_object(theirs), as_object(mine));
    let all = keys([&x, &y, &z]);
    let mut out = Object::new();
    for key in all.iter().filter(|k| !list.together.contains(&k.as_str())) {
        let (a, b, c) = (field(&x, key), field(&y, key), field(&z, key));
        let value = match key.as_str() {
            "members" if list.key == "alternatives" => entries(&MEMBERS, a, b, c),
            "constraints" => texts(a, b, c),
            _ => pick(a, b, c).clone(),
        };
        if !value.is_null() {
            out.insert(key.clone(), value);
        }
    }
    let same = |p: &Object, q: &Object| list.together.iter().all(|k| field(p, k) == field(q, k));
    let words = |p: &Object, q: &Object| all.iter().filter(|k| !list.together.contains(&k.as_str())).any(|k| field(p, k) != field(q, k));
    let (from, other) = if same(&z, &x) { (&y, &z) } else { (&z, &y) };
    let moved = !same(from, &x);
    // Accepted on one side while the other side changed what was accepted: still a proposal.
    let unread = list.accepts && moved && accepted(list, from) && !accepted(list, &x) && words(other, &x);
    for key in list.together {
        let value = field(if unread { &x } else { from }, key);
        if !value.is_null() {
            out.insert((*key).to_string(), value.clone());
        }
    }
    Value::Object(out)
}

/// Whether a person stands behind an entry. A decision says so; what the others leave out is
/// their default, accepted (as files from before proposals read).
fn accepted(list: &List, e: &Object) -> bool {
    match field(e, "status") {
        Value::Null => list.key != "decisions",
        v => v == "accepted",
    }
}

/// Give new ids to `mine`'s new entries whose ids `theirs` gave to others. Returns `old → new`.
fn renumber(base: &Object, theirs: &Object, mine: &mut Object, t: &DesignContext, m: &DesignContext) -> BTreeMap<String, String> {
    let of = |o: &Object, list: &List| -> Value {
        if list.key == REQUIRED.key {
            as_object(field(o, "brief")).get(REQUIRED.key).cloned().unwrap_or_default()
        } else {
            field(o, list.key).clone()
        }
    };
    let mut counters = given(t, m);
    let mut renamed = BTreeMap::new();
    for list in LISTS.iter().chain([&REQUIRED]).filter(|l| l.identity == ["id"]) {
        let (x, y, z) = (of(base, list), of(theirs, list), of(mine, list));
        let (b, t, m) = (by_identity(list, &x), by_identity(list, &y), by_identity(list, &z));
        for (id, new) in m.iter().filter(|(id, new)| !b.contains_key(*id) && t.get(*id).is_some_and(|other| other != *new)) {
            let old = new.get("id").and_then(Value::as_str).unwrap_or(id);
            if let Some(new) = fresh(old, &mut counters) {
                renamed.insert(old.to_string(), new);
            }
        }
    }
    if renamed.is_empty() {
        return renamed;
    }
    // Only in what this side wrote: the same words in an entry it didn't touch mean the old one.
    for list in LISTS.iter().chain([&REQUIRED]) {
        let before = of(base, list);
        let known = by_identity(list, &before);
        let place = if list.key == REQUIRED.key { mine.get_mut("brief").and_then(|b| b.get_mut(REQUIRED.key)) } else { mine.get_mut(list.key) };
        for e in place.and_then(Value::as_array_mut).into_iter().flatten() {
            if known.get(&identity(list, e)).is_none_or(|old| *old != e) {
                follow(e, &renamed);
            }
        }
    }
    mine.insert("counters".into(), counters.into_iter().map(|(key, n)| (key, Value::from(n))).collect::<Object>().into());
    renamed
}

/// Every text in `v` that is one of the ids, or names one (`scenario:S1`), gets the new one.
fn follow(v: &mut Value, renamed: &BTreeMap<String, String>) {
    match v {
        Value::String(s) => {
            let (before, id) = s.rsplit_once(':').map_or(("", s.as_str()), |(kind, id)| (kind, id));
            if let Some(new) = renamed.get(id) {
                *s = if before.is_empty() { new.clone() } else { format!("{before}:{new}") };
            }
        }
        Value::Array(l) => l.iter_mut().for_each(|v| follow(v, renamed)),
        Value::Object(o) => o.values_mut().for_each(|v| follow(v, renamed)),
        _ => {}
    }
}

#[cfg(test)]
mod tests;
