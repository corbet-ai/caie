//! The final outcome of one attempt, as the factory reports it.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{Event, check_commit_id, check_request_id, check_verdict};

/// The only report version this crate reads; any other is refused.
pub const OUTCOME_VERSION: u32 = 1;
/// The `event` value of an outcome line. A journal line without `event` is a verdict.
pub(crate) const OUTCOME_EVENT: &str = "outcome";

/// Result of the check run on the exact commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Check {
    Green,
    Red,
}

/// The review verdict the factory acted on, with the exact commits reviewed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub verdict: String,
    pub base: String,
    pub tip: String,
    /// Fields this version does not know, kept as reported.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// How one attempt ended: it landed as `landed_commit`, or it never landed and
/// `not_landed_reason` says why.
///
/// This crate never derives an outcome (a `LAND` verdict is not a landing). It records the
/// factory's report: read one with [`OutcomeEvent::from_report`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutcomeEvent {
    pub version: u32,
    #[serde(default = "outcome_event")]
    pub event: String,
    /// The attempt's request.
    pub request_id: String,
    /// What was asked for.
    pub order_id: String,
    /// The piece of the order the attempt was at.
    pub slice_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<Check>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landed_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_landed_reason: Option<String>,
    /// `true`: no further attempt at the slice follows. Absent or `false` leaves it open,
    /// except beside a landing, which closes its slice by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slice_closed: Option<bool>,
    /// A `FIX` stands beside a `LAND` or a landing on this request. Set by the journal.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disagreement: bool,
    /// Seconds; set when the report is recorded, unless the report already says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ts: Option<u64>,
    /// Fields this version does not know, kept as reported.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn outcome_event() -> String {
    OUTCOME_EVENT.to_owned()
}

/// An outcome line from before the three ids, with what it has.
#[derive(Debug, Clone, PartialEq)]
pub struct OldOutcome {
    pub order_id: Option<String>,
    pub slice_id: Option<String>,
    pub request_id: Option<String>,
    pub landed_commit: Option<String>,
    pub not_landed_reason: Option<String>,
    /// The whole line.
    pub fields: Map<String, Value>,
}

/// One outcome line of a journal. Without all three ids it is the old form, which meets every
/// other rule of an outcome.
pub(crate) fn read_line(value: Value) -> Result<Event> {
    let Value::Object(fields) = value else {
        bail!("an outcome line is a JSON object");
    };
    let missing: Vec<&str> = ["order_id", "slice_id", "request_id"]
        .into_iter()
        .filter(|id| fields.get(*id).is_none_or(Value::is_null))
        .collect();
    if missing.is_empty() {
        return OutcomeEvent::from_value(Value::Object(fields)).map(Event::Outcome);
    }
    let mut complete = fields.clone();
    for id in missing {
        complete.insert(id.to_owned(), "absent".into());
    }
    let checked = OutcomeEvent::from_value(Value::Object(complete))?;
    let text = |name: &str| fields.get(name).and_then(Value::as_str).map(str::to_owned);
    Ok(Event::OldOutcome(OldOutcome {
        order_id: text("order_id"),
        slice_id: text("slice_id"),
        request_id: text("request_id"),
        landed_commit: checked.landed_commit,
        not_landed_reason: checked.not_landed_reason,
        fields,
    }))
}

impl OutcomeEvent {
    /// Read a report of the factory (or a line recorded from one).
    pub fn from_report(text: &str) -> Result<Self> {
        let value: Value = serde_json::from_str(text).context("outcome report is not JSON")?;
        Self::from_value(value)
    }

    pub(crate) fn from_value(value: Value) -> Result<Self> {
        // The version comes first: another version may mean other shapes for the same names.
        let version = value.get("version");
        if version.and_then(Value::as_u64) != Some(u64::from(OUTCOME_VERSION)) {
            bail!(
                "outcome report version must be {OUTCOME_VERSION}, got {}",
                version.unwrap_or(&Value::Null)
            );
        }
        let outcome: Self = serde_json::from_value(value).context("malformed outcome report")?;
        outcome.validate()?;
        Ok(outcome)
    }

    /// Whether this outcome closes its slice.
    pub fn closes_slice(&self) -> bool {
        self.landed_commit.is_some() || self.slice_closed == Some(true)
    }

    /// The rules every written and read outcome meets.
    pub fn validate(&self) -> Result<()> {
        if self.version != OUTCOME_VERSION {
            bail!("outcome report version must be {OUTCOME_VERSION}");
        }
        if self.event != OUTCOME_EVENT {
            bail!(
                "event of an outcome must be {OUTCOME_EVENT:?}, got {:?}",
                self.event
            );
        }
        // A flattened extra key with a known name overwrites it on read-back.
        crate::check_extra(
            &self.extra,
            &[
                "version",
                "event",
                "request_id",
                "order_id",
                "slice_id",
                "review",
                "check",
                "landed_commit",
                "not_landed_reason",
                "slice_closed",
                "disagreement",
                "ts",
            ],
            "outcome",
        )?;
        check_request_id(&self.request_id)?;
        for (field, value) in [("order_id", &self.order_id), ("slice_id", &self.slice_id)] {
            if value.trim().is_empty() {
                bail!("outcome {field} must not be empty");
            }
        }
        if let Some(review) = &self.review {
            check_verdict(&review.verdict)?;
            check_commit_id("review base", &review.base)?;
            check_commit_id("review tip", &review.tip)?;
            crate::check_extra(&review.extra, &["verdict", "base", "tip"], "review")?;
        }
        match (&self.landed_commit, &self.not_landed_reason) {
            (Some(commit), None) => check_commit_id("landed_commit", commit)?,
            (None, Some(reason)) if !reason.trim().is_empty() => {}
            _ => bail!("an outcome has either a landed_commit or a not_landed_reason"),
        }
        // A report is final: one that contradicts itself must not take the request's place.
        if self.landed_commit.is_some() {
            if self.slice_closed == Some(false) {
                bail!("slice_closed false contradicts a landed_commit: a landing closes its slice");
            }
            if self
                .review
                .as_ref()
                .is_some_and(|review| review.verdict == "FIX")
            {
                bail!("a landed_commit contradicts the review verdict FIX");
            }
            if self.check == Some(Check::Red) {
                bail!("a landed_commit contradicts the red check");
            }
        }
        Ok(())
    }
}
