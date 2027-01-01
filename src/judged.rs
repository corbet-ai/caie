//! What a quality gate found about one piece of work, whatever the piece is: a page, a picture, a
//! plan. One line for all gates.
//!
//! A gate judges; this crate only records what it says. Most gates do not know which model made a
//! piece, so the line names the request (or the maker, where that is known), and whoever reads the
//! journal joins it to the attempt. The rules below keep one thing apart from everything else: a
//! fault of the maker. A fault of the order, of the gate or of our own code says nothing about a
//! model, and counted as one it would spoil every comparison.

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{Event, check_commit_id, check_request_id};

/// The only version of a judged line this crate reads; any other is refused.
pub const JUDGED_VERSION: u32 = 1;
/// The `event` value of a judged line.
pub(crate) const JUDGED_EVENT: &str = "judged";

/// What the gate says in the end. The gate says it: nobody works it out from the checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Judgement {
    Passed,
    /// The maker's work is at fault.
    Failed,
    /// Says nothing about the maker: the order or the gate was at fault, or a check the gate
    /// cannot do without is unproven.
    Void,
}

/// Whose fault a reason is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cause {
    /// The maker's.
    Model,
    /// The order's, the gate's or that of our own code.
    Ours,
    /// Rights or safety: the piece goes to a person.
    Stop,
}

/// What one check of the gate says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckResult {
    Passed,
    Failed,
    /// Nobody could tell. Never a failure.
    Unproven,
}

/// Who judged: `"code"`, `"person"`, or a model as `{"maker": …, "model": …}`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Judge {
    Kind(JudgeKind),
    Model(JudgeModel),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JudgeKind {
    Code,
    Person,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JudgeModel {
    pub maker: String,
    pub model: String,
}

/// The gate, and which state of its code judged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    pub name: String,
    /// Full commit id: a changed gate may judge the same piece otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// What was judged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    /// Whose words `type` is made of: two families may use one word for two things.
    pub place: String,
    /// The family's own word for the kind of piece, or a path of words (`page/landing`).
    #[serde(rename = "type")]
    pub kind: String,
    /// `sha256:` and the hash of the file; for a folder the hash of its sorted `sha256sum` lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// The gate's own id of the piece, for one whose bytes nobody kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Digest of the version this one replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Why a piece did not pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reason {
    pub code: String,
    pub cause: Cause,
    /// The check that says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One check of the gate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GateCheck {
    pub id: String,
    pub result: CheckResult,
    /// Who judged this one, where it was not the judge of the line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judge: Option<Judge>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Who made the piece, as far as the gate was told. Never a guess: a missing maker costs one data
/// point, a wrong one spoils the comparison.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MadeBy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Something the verdict rests on: the design a page was held against, the set of checks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub role: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One verdict of one gate about one piece.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JudgedEvent {
    pub event: String,
    pub version: u32,
    /// Seconds; set when the line is recorded, unless the gate already says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ts: Option<u64>,
    pub gate: Gate,
    pub judge: Judge,
    pub piece: Piece,
    pub result: Judgement,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<Reason>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<GateCheck>,
    /// The request (one attempt) that made the piece, where a model was asked through `cai`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_by: Option<MadeBy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
    /// What the piece was judged for, where the same bytes can pass for one use and fail for
    /// another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The event of another family this line was taken from. Only such a line may lack the gate's
    /// commit or the digest: it says no more than the event did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_event: Option<String>,
    /// Fields this version does not know, kept as read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl JudgedEvent {
    /// Read the line of a gate, from the gate itself or from a journal.
    pub fn from_value(value: Value) -> Result<Self> {
        // The version comes first: another version may mean other shapes for the same names.
        let version = value.get("version");
        if version.and_then(Value::as_u64) != Some(u64::from(JUDGED_VERSION)) {
            bail!(
                "version of a judged line must be {JUDGED_VERSION}, got {}",
                version.unwrap_or(&Value::Null)
            );
        }
        let judged: Self = serde_json::from_value(value).context("malformed judged line")?;
        judged.validate()?;
        Ok(judged)
    }

    /// The rules every written and read line meets.
    pub fn validate(&self) -> Result<()> {
        if self.version != JUDGED_VERSION || self.event != JUDGED_EVENT {
            bail!("a judged line has version {JUDGED_VERSION} and event {JUDGED_EVENT:?}");
        }
        word("gate name", &self.gate.name)?;
        match &self.gate.commit {
            Some(commit) => check_commit_id("gate commit", commit)?,
            None if self.from_event.is_some() => {}
            None => {
                bail!("gate commit is missing: a changed gate may judge the same piece otherwise")
            }
        }
        word("piece place", &self.piece.place)?;
        word("piece type", &self.piece.kind)?;
        for (field, digest) in [
            ("piece digest", &self.piece.digest),
            ("piece previous", &self.piece.previous),
        ] {
            if let Some(digest) = digest {
                check_digest(field, digest)?;
            }
        }
        if self.piece.digest.is_some() && self.piece.digest == self.piece.previous {
            bail!("piece previous is the digest of the piece itself");
        }
        if let Some(id) = &self.piece.id {
            word("piece id", id)?;
        }
        if self.piece.digest.is_none() && (self.from_event.is_none() || self.piece.id.is_none()) {
            bail!("piece digest is missing: it ties the verdict to these very bytes");
        }
        self.check_result()?;
        for check in &self.checks {
            word("check id", &check.id)?;
        }
        for judge in self
            .checks
            .iter()
            .filter_map(|check| check.judge.as_ref())
            .chain([&self.judge])
        {
            if let Judge::Model(judge) = judge {
                word("judge maker", &judge.maker)?;
                word("judge model", &judge.model)?;
            }
        }
        if let Some(request) = &self.request_id {
            check_request_id(request)?;
        }
        if let Some(made_by) = &self.made_by {
            let known = [&made_by.maker, &made_by.model, &made_by.session_id];
            if known.iter().all(|field| field.is_none()) {
                bail!("made_by names nobody: leave it out where the maker is not known");
            }
            for value in known.into_iter().flatten() {
                word("made_by", value)?;
            }
        }
        for part in &self.parts {
            word("part role", &part.role)?;
            word("part id", &part.id)?;
            if let Some(commit) = &part.commit {
                check_commit_id("part commit", commit)?;
            }
        }
        for (field, value) in [("target", &self.target), ("from_event", &self.from_event)] {
            if let Some(value) = value {
                word(field, value)?;
            }
        }
        // A known name among the unknown fields would be written twice and read back as something
        // else, wherever in the line it stands.
        let written = serde_json::to_string(self)?;
        if serde_json::from_str::<Self>(&written).ok().as_ref() != Some(self) {
            bail!("an unknown field of the line has the name of a known one");
        }
        Ok(())
    }

    /// Result and reasons say the same thing.
    fn check_result(&self) -> Result<()> {
        for reason in &self.reasons {
            word("reason code", &reason.code)?;
        }
        let model = self.reasons.iter().any(|r| r.cause == Cause::Model);
        let other = self.reasons.iter().any(|r| r.cause != Cause::Model);
        match self.result {
            Judgement::Passed if !self.reasons.is_empty() => {
                bail!("a piece that passed has no reasons against it")
            }
            Judgement::Failed if !model => bail!(
                "failed needs a reason with cause \"model\": without one the line is void, \
                 or it would count against the maker"
            ),
            Judgement::Void if !other => {
                bail!("void needs a reason with cause \"ours\" or \"stop\"")
            }
            _ => Ok(()),
        }
    }

    /// What a later line shares with the one it replaces.
    fn about(&self) -> (&str, &str, Option<&str>) {
        let piece = self.piece.digest.as_deref().or(self.piece.id.as_deref());
        (
            &self.gate.name,
            piece.unwrap_or_default(),
            self.target.as_deref(),
        )
    }

    /// Whether two lines say the same; when they were written is left aside.
    fn says_the_same(&self, other: &Self) -> bool {
        let said = |judged: &Self| Self {
            ts: None,
            ..judged.clone()
        };
        said(self) == said(other)
    }
}

/// A word that names something: not empty, no space around it, nothing that breaks a line.
fn word(field: &str, text: &str) -> Result<()> {
    if text.is_empty() || text.trim() != text || text.contains(char::is_control) {
        bail!("{field} must be a plain word or name, got {text:?}");
    }
    Ok(())
}

fn check_digest(field: &str, digest: &str) -> Result<()> {
    let hex = digest.strip_prefix("sha256:").unwrap_or_default();
    if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        bail!("{field} must be sha256: and 64 lowercase hex digits, got {digest:?}");
    }
    Ok(())
}

/// The lines among `new` that `known` does not already say, each stamped `now` where it has no
/// time of its own. `None` stands for a line that is already there: the last line about the same
/// piece says the same, or an earlier one is this very line, its time included. A gate hands over
/// its whole journal each time, and a verdict it has replaced since must not become the last word.
pub(crate) fn not_yet_said(
    known: &[Event],
    new: &[JudgedEvent],
    now: u64,
) -> Vec<Option<JudgedEvent>> {
    let mut said: HashMap<(&str, &str, Option<&str>), Vec<&JudgedEvent>> = HashMap::new();
    for event in known {
        if let Event::Judged(judged) = event {
            said.entry(judged.about()).or_default().push(judged);
        }
    }
    let mut out = Vec::with_capacity(new.len());
    for judged in new {
        let lines = said.entry(judged.about()).or_default();
        // Without a time of its own a line cannot be told from the gate coming back to its first
        // verdict, so only the last one is compared.
        let again = lines.last().is_some_and(|last| last.says_the_same(judged))
            || (judged.ts.is_some() && lines.contains(&judged));
        out.push((!again).then(|| JudgedEvent {
            ts: judged.ts.or(Some(now)),
            ..judged.clone()
        }));
        if !again {
            lines.push(judged);
        }
    }
    out
}

/// The judged lines that count among `events`, in file order: of all lines of one gate about one
/// piece (and one target) only the last. A gate that finds itself at fault says so with a later
/// line, and the earlier one is gone from every count.
pub fn counting_judged(events: &[Event]) -> Vec<&JudgedEvent> {
    let mut last: HashMap<(&str, &str, Option<&str>), usize> = HashMap::new();
    let judged: Vec<&JudgedEvent> = events
        .iter()
        .filter_map(|event| match event {
            Event::Judged(judged) => Some(judged.as_ref()),
            _ => None,
        })
        .collect();
    for (at, line) in judged.iter().enumerate() {
        last.insert(line.about(), at);
    }
    let mut counting: Vec<usize> = last.into_values().collect();
    counting.sort_unstable();
    counting.into_iter().map(|at| judged[at]).collect()
}
