use serde_json::{Value, json};

use super::NodeId;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("unknown command `{0}`")]
    UnknownCommand(String),
    #[error("command `{0}` is not available right now: {1}")]
    Disabled(String, String),
    /// `param`: the parameter the message is about, where the check knows its name. `step`: the
    /// batch step it came from and the command that step runs ([`EngineError::at_step`]).
    #[error("{}", bad_text(.cmd, .msg, .step.as_deref()))]
    BadParams { cmd: String, msg: String, param: Option<String>, step: Option<Box<(usize, String)>> },
    #[error("no open document")]
    NoDocument,
    /// A `document` (an id or a path) that names no open file.
    #[error("no open document {0} (`document` takes an `id` from doc.list, or an open file's path)")]
    NoSuchDocument(String),
    #[error("no such node {0}")]
    NoNode(NodeId),
    #[error("{0}")]
    Other(String),
    /// A path outside the automation roots ([`crate::file_access`]).
    #[error("{0}")]
    PathRejected(String),
    /// Writing `path` failed because the folder it goes in, `folder`, doesn't exist (`file`: a
    /// file is where that folder would be). A write never creates folders (F-15).
    #[error("{}", no_folder_text(.path, .folder, *.file))]
    NoFolder { path: String, folder: String, file: bool },
    /// The command can't do anything where it was called (the prototype player in a session
    /// without a window): refused instead of answering as if it had.
    #[error("`{cmd}` is not supported here: {msg}")]
    Unsupported { cmd: String, msg: String },
    /// `ifRevision` named another revision than the document is at ([`crate::Session::execute`]).
    #[error("{0}")]
    Conflict(Box<Conflict>),
    /// An AI agent's undo or redo would take back a step somebody else made, or its command
    /// (`file.revert`, `file.close`…) would throw away their unsaved work or undo history.
    #[error("{}", other_author_text(.cmd, .label, .author))]
    OtherAuthor { cmd: String, label: String, author: String },
    /// An AI agent's change to a document while somebody else (`by`: an agent's name, `None` for
    /// the user) is in the middle of a gesture or text edit on it: refused, nothing changed.
    #[error("{}", busy_text(.cmd, .by.as_deref()))]
    Busy { cmd: String, by: Option<String> },
    /// An AI agent's change to a layer somebody locked, or to something inside one: refused.
    #[error("{}", locked_text(.cmd, *.node, .name))]
    Locked { cmd: String, node: NodeId, name: String },
    /// Step `step` of a batch, which runs `command`, failed with `error`.
    #[error("step {step} ({command}): {error}")]
    Step { step: usize, command: String, error: Box<EngineError> },
    /// A command run in the background sent a request to a server and runs again with the answer
    /// ([`background`]); never returned to other callers.
    #[error("waiting for the server")]
    Waiting,
    /// A bug: the command panicked. The document was rolled back.
    #[error("internal error in `{cmd}`: {msg} (the document was left as it was before; please report this bug)")]
    Internal { cmd: String, msg: String },
}

/// What a refused conditional change (`ifRevision`) says: the revision the caller expected, the
/// one the document is at, and the changes made in between, as far as the document remembers them.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub cmd: String,
    /// The document's id (`doc.list`) and name.
    pub document: (u64, String),
    pub expected: u64,
    pub actual: u64,
    /// The changes after `expected`, oldest first.
    pub since: Vec<crate::Change>,
    /// The layers those changes left different (the first of them), and whether there are more.
    pub layers: Vec<crate::changes::Changed>,
    pub more_layers: bool,
}

impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Conflict { cmd, document: (_, name), expected, actual, since, layers, more_layers } = self;
        let name = prose(name);
        write!(f, "conflict: `{cmd}` expected revision {expected} of \"{name}\", but it is at revision {actual}: nothing was changed.")?;
        if expected > actual {
            return write!(f, " Revision {expected} is not one this document has had (was another document meant, or was the app restarted?).");
        }
        let missing = (actual - expected).saturating_sub(since.len() as u64);
        if !since.is_empty() {
            let list: Vec<String> = since.iter().map(|c| format!("{} ({})", prose(&c.label), prose(c.author_name()))).collect();
            write!(f, " Changed since: {}", list.join(", "))?;
            if missing > 0 {
                write!(f, ", after {missing} earlier change(s) no longer remembered")?;
            }
            write!(f, ".")?;
        }
        if !layers.is_empty() {
            let named: Vec<String> = layers.iter().take(5).map(crate::changes::Changed::say).collect();
            let more = if *more_layers || layers.len() > 5 { ", …" } else { "" };
            write!(f, " Layers: {}{more}.", named.join(", "))?;
        }
        write!(f, " Inspect the document again, then retry with ifRevision {actual}.")?;
        if !layers.is_empty() {
            write!(f, " Keep what others changed; `doc.changes {{since: {expected}}}` has the values before and after.")?;
        }
        Ok(())
    }
}

fn other_author_text(cmd: &str, label: &str, author: &str) -> String {
    let (label, author) = (prose(label), prose(author));
    match cmd {
        "edit.undo" | "edit.redo" => {
            let verb = if cmd == "edit.redo" { "redo" } else { "undo" };
            format!(
                "`{cmd}` would {verb} \"{label}\", a step made by {author}, not by you: nothing was changed. Leave it, or ask them; pass `others: true` only if the person asked you to {verb} their step"
            )
        }
        _ => format!(
            "`{cmd}` would discard \"{label}\", made by {author}, not by you, with the rest of the unsaved work or undo history that isn't yours: nothing was changed. Leave the file as it is, or ask them (they can save, revert or close it themselves)"
        ),
    }
}

fn no_folder_text(path: &str, folder: &str, file: bool) -> String {
    if file {
        format!("{path} wasn't written: {folder} is a file, not a folder. Choose a path in an existing folder")
    } else {
        format!(
            "{path} wasn't written: the folder {folder} doesn't exist (folders aren't created when saving or exporting). Create it first, or choose a path in an existing folder"
        )
    }
}

fn locked_text(cmd: &str, node: NodeId, name: &str) -> String {
    format!(
        "`{cmd}` would change layer {node} \"{}\", which is locked (or something in it): nothing was changed. An AI agent leaves locked layers as they are; if the person asks you to change it, take the lock off first (`node.set {{ids: [{node}], props: {{locked: false}}}}`)",
        prose(name)
    )
}

fn busy_text(cmd: &str, by: Option<&str>) -> String {
    let who = by.map_or_else(|| "a person".to_string(), |a| format!("another AI agent ({})", prose(a)));
    format!("`{cmd}`: {who} is in the middle of a gesture or text edit on this file; nothing was changed, try again shortly")
}

/// Text from a document (its name, a step's label, an author) as error prose shows it: one line
/// of at most 60 characters, control characters written as escapes and backticks as quotes, so
/// it can't break the message or pass for part of it.
pub(crate) fn prose(text: &str) -> String {
    const MAX: usize = 60;
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        if i == MAX {
            out.push('…');
            break;
        }
        match c {
            '`' => out.push('\''),
            c if c.is_control() => out.extend(c.escape_debug()),
            c => out.push(c),
        }
    }
    out
}

/// A [`EngineError::BadParams`] message. In a batch it leads with the step, and names the command
/// the step runs when the complaint is about the batch itself (a reference that doesn't resolve).
fn bad_text(cmd: &str, msg: &str, step: Option<&(usize, String)>) -> String {
    match step {
        Some((n, command)) if command != cmd && !command.is_empty() => format!("invalid parameters for `{cmd}`: {msg} (step {n} runs `{command}`)"),
        _ => format!("invalid parameters for `{cmd}`: {msg}"),
    }
}

impl From<figcraft_doc::DocError> for EngineError {
    fn from(e: figcraft_doc::DocError) -> Self {
        match e {
            figcraft_doc::DocError::NoNode(id) => EngineError::NoNode(id),
            other => EngineError::Other(other.to_string()),
        }
    }
}

impl EngineError {
    /// This error from step `step` of a batch, which runs `command`: its message and its
    /// [`detail`](Self::detail) say so. An invalid-parameters error stays one (its message leads
    /// with the step); the others are wrapped in [`EngineError::Step`]. Errors that steer the
    /// caller rather than report to it ([`EngineError::Waiting`], [`EngineError::Internal`]) stay
    /// as they are.
    pub(crate) fn at_step(self, step: usize, command: &str) -> Self {
        match self {
            EngineError::BadParams { cmd, msg, param, step: None } => {
                EngineError::BadParams { cmd, msg: format!("step {step}: {msg}"), param, step: Some(Box::new((step, command.to_string()))) }
            }
            e @ (EngineError::BadParams { .. } | EngineError::Waiting | EngineError::Internal { .. } | EngineError::Step { .. }) => e,
            e => EngineError::Step { step, command: command.to_string(), error: Box::new(e) },
        }
    }

    /// Note that this invalid-parameters error, whose message names step `step` already, is about
    /// that step, which runs `command` (nothing for other errors, or one that has a step).
    pub(crate) fn located(self, step: usize, command: &str) -> Self {
        match self {
            EngineError::BadParams { cmd, msg, param, step: None } => {
                EngineError::BadParams { cmd, msg, param, step: Some(Box::new((step, command.to_string()))) }
            }
            e => e,
        }
    }

    /// The stable, machine-readable kind of this error (see [`detail`](Self::detail)).
    pub fn code(&self) -> &'static str {
        match self {
            EngineError::UnknownCommand(_) => "unknownCommand",
            EngineError::Disabled(..) => "notAvailable",
            EngineError::BadParams { .. } => "badParams",
            EngineError::NoDocument | EngineError::NoSuchDocument(_) => "noDocument",
            EngineError::NoNode(_) => "noSuchNode",
            EngineError::Other(_) => "failed",
            EngineError::PathRejected(_) => "pathRejected",
            EngineError::NoFolder { .. } => "noSuchFolder",
            EngineError::Unsupported { .. } => "unsupportedHere",
            EngineError::Conflict(_) => "conflict",
            EngineError::OtherAuthor { .. } => "otherAuthor",
            EngineError::Busy { .. } => "busy",
            EngineError::Locked { .. } => "locked",
            EngineError::Step { error, .. } => error.code(),
            EngineError::Waiting => "waiting",
            EngineError::Internal { .. } => "internal",
        }
    }

    /// This error for a program: `{code, message}` and, where the error knows them, `command`,
    /// `param`, `node`, `step` (with `command` then the command that step runs), `expected` and
    /// `actual` (revisions), `since` (the changes in between: `[{revision, label, author}]`),
    /// `document` (`{id, name}` or the name asked for), `label` and `author` (the step an undo was
    /// refused for). `message` is the text [`Display`](std::fmt::Display) gives; the codes are
    /// stable and listed in `docs/mcp.md`.
    pub fn detail(&self) -> Value {
        let mut d = json!({"code": self.code(), "message": self.to_string()});
        self.fill_detail(&mut d);
        d
    }

    fn fill_detail(&self, d: &mut Value) {
        match self {
            EngineError::UnknownCommand(cmd)
            | EngineError::Disabled(cmd, _)
            | EngineError::Internal { cmd, .. }
            | EngineError::Unsupported { cmd, .. } => {
                d["command"] = json!(cmd);
            }
            EngineError::BadParams { cmd, param, step, .. } => {
                d["command"] = json!(cmd);
                if let Some(param) = param {
                    d["param"] = json!(param);
                }
                if let Some(at) = step {
                    let (n, command) = at.as_ref();
                    d["step"] = json!(n);
                    if !command.is_empty() {
                        d["command"] = json!(command);
                    }
                }
            }
            EngineError::NoSuchDocument(name) => d["document"] = json!(name),
            EngineError::NoFolder { path, folder, .. } => {
                d["path"] = json!(path);
                d["folder"] = json!(folder);
            }
            EngineError::NoNode(id) => d["node"] = json!(id),
            EngineError::Conflict(c) => {
                d["command"] = json!(c.cmd);
                d["document"] = json!({"id": c.document.0, "name": c.document.1});
                d["expected"] = json!(c.expected);
                d["actual"] = json!(c.actual);
                d["since"] = Value::Array(c.since.iter().map(crate::Change::to_json).collect());
                d["layers"] = Value::Array(c.layers.iter().map(crate::changes::Changed::to_json).collect());
                if c.more_layers {
                    d["moreLayers"] = json!(true);
                }
            }
            EngineError::OtherAuthor { cmd, label, author } => {
                d["command"] = json!(cmd);
                d["label"] = json!(label);
                d["author"] = json!(author);
            }
            EngineError::Locked { cmd, node, name } => {
                d["command"] = json!(cmd);
                d["node"] = json!(node);
                d["name"] = json!(name);
            }
            EngineError::Busy { cmd, by } => {
                d["command"] = json!(cmd);
                d["by"] = json!(by.as_deref().unwrap_or(crate::USER_AUTHOR));
            }
            EngineError::Step { step, command, error } => {
                error.fill_detail(d);
                d["step"] = json!(step);
                d["command"] = json!(command);
            }
            EngineError::NoDocument | EngineError::Other(_) | EngineError::PathRejected(_) | EngineError::Waiting => {}
        }
    }
}

pub type Result<T> = std::result::Result<T, EngineError>;

pub fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.to_string(), msg: msg.into(), param: None, step: None }
}

/// [`bad`] for a complaint about parameter `param`: [`EngineError::detail`] names it.
pub fn bad_param(cmd: &str, param: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.to_string(), msg: msg.into(), param: Some(param.to_string()), step: None }
}
