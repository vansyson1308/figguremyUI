//! Design contexts edited at the same time. The context travels as one value
//! ([`DocProp::Design`]), so a peer that knows nothing of this file still sends and reads it as it
//! always did. The *server* takes the batch as it is, works out what it changed since the context
//! its author was looking at, puts that on the context as it was ([`figcraft_doc::design::merge`])
//! and, when that isn't what the author sent, follows with a batch of its own ([`SERVER`]) that
//! sets it for everyone, the author too. All peers apply the same values in the same order, so
//! they agree, and a peer of an earlier version takes the second batch for one more person's edit.

use std::collections::BTreeMap;

use figcraft_doc::design::DesignContext;
use figcraft_doc::design::merge::{Merged, agreed, merge, rename, revert, unrelated};

use crate::Error;
use crate::change::{Change, DocProp, Json};

/// The author of the batches a server makes itself. No client has this id.
pub const SERVER: u32 = 0;

/// The context a change sets, when it sets one.
pub(crate) fn value(change: &Change) -> Option<&Json> {
    match change {
        Change::SetDoc { prop: DocProp::Design, value } => Some(value),
        _ => None,
    }
}

/// The last context `changes` set.
pub(crate) fn last(changes: &[Change]) -> Option<&Json> {
    changes.iter().rev().find_map(value)
}

/// What an author last sent, as they see it until they hear what became of it: their next change
/// was made on top of this.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sent {
    /// The number of the last batch it made here: whoever has seen that one knows what became of it.
    pub seq: u64,
    pub context: DesignContext,
    /// The ids the merge gave their entries, which they don't know yet.
    pub renamed: BTreeMap<String, String>,
}

/// `sent`, an author's whole context, on top of `now`: what they changed since `base` (or since
/// `prior`, what they sent just before) and nothing else. `base` is `None` when it isn't known any
/// more: then nothing is taken out. Returns the context for everyone, and what the author now
/// looks at.
pub(crate) fn rebase(
    base: Option<&DesignContext>,
    now: &DesignContext,
    sent: DesignContext,
    prior: Option<&Sent>,
) -> Result<(DesignContext, Sent), Error> {
    let bad = |e: serde_json::Error| Error::Invalid(format!("design: {e}"));
    let (Merged { context, renamed }, mut known) = match (prior, base) {
        (Some(p), _) => {
            let (from, _) = rename(&p.context, &p.renamed, now).map_err(bad)?;
            let (to, known) = rename(&sent, &p.renamed, now).map_err(bad)?;
            (merge(&from, now, &to).map_err(bad)?, known)
        }
        (None, Some(base)) => (merge(base, now, &sent).map_err(bad)?, BTreeMap::new()),
        (None, None) => (unrelated(now, &sent).map_err(bad)?, BTreeMap::new()),
    };
    // An entry renamed twice: from what its author calls it to what it is called now.
    let mut fresh = renamed;
    for id in known.values_mut() {
        if let Some(newer) = fresh.remove(id) {
            *id = newer;
        }
    }
    known.append(&mut fresh);
    Ok((context, Sent { seq: 0, context: sent, renamed: known }))
}

/// `view` without what a step did: `after` is the context the step left and `before` the one it
/// found. Where somebody changed the same thing since, their change stays. (Undo; redo is the
/// other way round.)
pub(crate) fn take_back(after: Option<&Json>, before: Option<&Json>, view: &Json) -> Result<Json, Error> {
    let read = |v: Option<&Json>| v.map_or_else(|| Ok(DesignContext::default()), |v| v.read::<DesignContext>("design"));
    let (after, before, now) = (read(after)?, read(before)?, view.read::<DesignContext>("design")?);
    Json::of(&revert(&after, &before, &now).map_err(|e| Error::Invalid(format!("design: {e}")))?)
}

/// Two versions of a file's context as one, when they changed nothing in different ways (for
/// merging a branch, or joining a session again: a real difference is the person's to settle).
pub(crate) fn settled(base: &DesignContext, a: &DesignContext, b: &DesignContext) -> Option<Json> {
    agreed(base, a, b).ok().flatten().and_then(|c| Json::of(&c).ok())
}
