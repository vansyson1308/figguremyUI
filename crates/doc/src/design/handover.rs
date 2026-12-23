//! What is known about a design and how it became known, and the versions of it handed over.

use serde::{Deserialize, Serialize};

use crate::NodeId;

/// How something became known. Each says less, or something else, than the next: a rule that
/// computed a state isn't a picture somebody looked at, a picture isn't the prototype played,
/// and playing it oneself isn't watching a person use it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EvidenceKind {
    /// The simulator ran a stored scenario.
    #[default]
    Simulated,
    /// Somebody looked at a picture of the design.
    Rendered,
    /// Somebody played it in the app's player.
    Player,
    /// Somebody watched a person use it.
    Human,
}

impl EvidenceKind {
    pub const ALL: [EvidenceKind; 4] = [Self::Simulated, Self::Rendered, Self::Player, Self::Human];

    /// The name commands and files use.
    pub fn id(self) -> &'static str {
        match self {
            Self::Simulated => "simulated",
            Self::Rendered => "rendered",
            Self::Player => "player",
            Self::Human => "human",
        }
    }
}

/// One thing seen or computed, about the layers as they were then.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Evidence {
    pub id: String,
    pub kind: EvidenceKind,
    /// What it is evidence for, in words.
    pub claim: String,
    /// The scenario it is about (`S1`), when it is about one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub scenario: String,
    /// The screens and layers it depends on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<NodeId>,
    /// Whether what was claimed held.
    pub passed: bool,
    /// What was seen.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub result: String,
    /// Who saw it: a person's name, an agent's, or `simulator`.
    pub source: String,
    /// Who wrote it down, when that is somebody else.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub recorded_by: String,
    /// When (seconds since 1970, UTC).
    pub at: u64,
    /// A digest of what it depends on, as it was: another one now means that changed.
    pub basis: String,
}

/// One version of the design that was handed over.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Handover {
    pub id: String,
    /// What this version is, or what is new in it, in words.
    pub note: String,
    pub author: String,
    /// When (seconds since 1970, UTC).
    pub at: u64,
    /// The screens as they were, to say later which changed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub screens: Vec<ScreenMark>,
}

/// A screen of a [`Handover`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenMark {
    pub id: NodeId,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub basis: String,
}
