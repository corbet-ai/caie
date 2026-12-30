//! The verdicts of the media family, taken from the events its generators already send. They change
//! nothing for us: this module reads three of their events (`cgs.order.accepted`,
//! `cgs.round.judged`, `cgs.creation.made`) and says the same in a judged line.
//!
//! A round that was turned down leaves no bytes behind, so its line names the round instead of a
//! digest; and their events do not name the commit of the gate, only that of each check.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::judged::{
    Cause, Gate, JUDGED_EVENT, JUDGED_VERSION, Judge, JudgedEvent, Judgement, Part, Piece, Reason,
};

/// An event in the envelope of CloudEvents 1.0, as far as it is needed here.
#[derive(Deserialize)]
struct Envelope {
    id: String,
    source: String,
    #[serde(rename = "type")]
    kind: String,
    time: String,
    #[serde(default)]
    causationid: Option<String>,
    data: Value,
}

#[derive(Deserialize)]
struct OrderAccepted {
    order: String,
    kind: String,
    style: Option<String>,
}

#[derive(Deserialize)]
struct RoundJudged {
    order: String,
    slice: String,
    round: String,
    request: String,
    accepted: bool,
    reasons: Vec<RoundReason>,
    judge: Judge,
    checks: Vec<RoundCheck>,
}

#[derive(Deserialize)]
struct RoundReason {
    code: String,
    cause: Cause,
}

#[derive(Deserialize)]
struct RoundCheck {
    id: String,
    commit: Option<String>,
}

#[derive(Deserialize)]
struct CreationMade {
    outputs: Vec<String>,
}

/// Whether a JSON value is an event in such an envelope and not a line of ours.
pub fn is_envelope(value: &Value) -> bool {
    value.get("specversion").is_some()
}

/// One judged line for every `cgs.round.judged` among `events`, in their order. Events are
/// delivered at least once, so one that comes twice is read once. An error stands for a round that
/// could not be read; it blocks no other.
pub fn judged_in_media(events: &[Value]) -> Vec<Result<JudgedEvent>> {
    let mut seen = HashSet::new();
    let mut kinds: HashMap<String, String> = HashMap::new();
    // By the id of the event before it: the round that was accepted.
    let mut made: HashMap<String, Vec<String>> = HashMap::new();
    let mut rounds = Vec::new();
    for event in events {
        let Ok(event) = Envelope::deserialize(event) else {
            continue;
        };
        if !seen.insert((event.kind.clone(), event.id.clone())) {
            continue;
        }
        match event.kind.as_str() {
            "cgs.order.accepted" => {
                if let Ok(order) = OrderAccepted::deserialize(&event.data) {
                    let kind = match order.style {
                        Some(style) => format!("{}/{style}", order.kind),
                        None => order.kind,
                    };
                    kinds.insert(order.order, kind);
                }
            }
            "cgs.creation.made" => {
                if let (Some(cause), Ok(creation)) =
                    (event.causationid, CreationMade::deserialize(&event.data))
                {
                    made.insert(cause, creation.outputs);
                }
            }
            "cgs.round.judged" => rounds.push(event),
            _ => {}
        }
    }
    rounds
        .into_iter()
        .map(|event| {
            let id = event.id.clone();
            line(event, &kinds, &made).with_context(|| format!("event {id}"))
        })
        .collect()
}

fn line(
    event: Envelope,
    kinds: &HashMap<String, String>,
    made: &HashMap<String, Vec<String>>,
) -> Result<JudgedEvent> {
    let round = RoundJudged::deserialize(&event.data).context("malformed cgs.round.judged")?;
    let kind = kinds
        .get(&round.order)
        .ok_or_else(|| anyhow!("the event that accepted order {} is not here", round.order))?;
    if round.accepted != round.reasons.is_empty() {
        bail!("accepted and its reasons contradict each other");
    }
    let result = if round.accepted {
        Judgement::Passed
    } else if round.reasons.iter().any(|r| r.cause == Cause::Model) {
        Judgement::Failed
    } else {
        Judgement::Void
    };
    // One file is the piece itself. Several have no digest in common, and none is made up here.
    let digest = match made.get(&event.id).map(Vec::as_slice) {
        Some([only]) if round.accepted => Some(only.clone()),
        _ => None,
    };
    let mut extra = Map::new();
    extra.insert("order_id".into(), round.order.into());
    extra.insert("slice_id".into(), round.slice.into());
    let judged = JudgedEvent {
        event: JUDGED_EVENT.to_owned(),
        version: JUDGED_VERSION,
        ts: Some(unix_seconds(&event.time)?),
        gate: Gate {
            name: event.source.clone(),
            commit: None,
            extra: Map::new(),
        },
        judge: round.judge,
        piece: Piece {
            // `/cgs/g`: the family is the first word, the generator the second.
            place: event
                .source
                .trim_start_matches('/')
                .split('/')
                .next()
                .unwrap_or_default()
                .to_owned(),
            kind: kind.clone(),
            digest,
            id: Some(round.round.clone()),
            previous: None,
            extra: Map::new(),
        },
        result,
        reasons: round
            .reasons
            .into_iter()
            .map(|reason| Reason {
                code: reason.code,
                cause: reason.cause,
                check: None,
                extra: Map::new(),
            })
            .collect(),
        checks: Vec::new(),
        // A round made by code asked nobody; their event then repeats the id of the round.
        request_id: (round.request != round.round).then_some(round.request),
        made_by: None,
        // Their event says which checks ran, not what each one found.
        parts: round
            .checks
            .into_iter()
            .map(|check| Part {
                role: "check".to_owned(),
                id: check.id,
                commit: check.commit,
                extra: Map::new(),
            })
            .collect(),
        target: None,
        from_event: Some(event.id),
        extra,
    };
    judged.validate()?;
    Ok(judged)
}

/// `2027-01-04T09:00:00.000Z` in seconds since 1970. Their times are always in UTC.
fn unix_seconds(time: &str) -> Result<u64> {
    let parse = || -> Option<u64> {
        let (date, clock) = time.strip_suffix('Z')?.split_once('T')?;
        let number = |text: &str, digits: usize| {
            (text.len() == digits && text.bytes().all(|b| b.is_ascii_digit()))
                .then(|| text.parse::<u64>().ok())
                .flatten()
        };
        let mut date = date.split('-');
        let (year, month, day) = (
            number(date.next()?, 4)?,
            number(date.next()?, 2)?,
            number(date.next()?, 2)?,
        );
        let mut clock = clock.split('.').next()?.split(':');
        let (hour, minute, second) = (
            number(clock.next()?, 2)?,
            number(clock.next()?, 2)?,
            number(clock.next()?, 2)?,
        );
        if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        // Days since 1970 in a year that starts in March, so that the leap day is its last day.
        let (year, month) = if month > 2 {
            (year, month - 3)
        } else {
            (year - 1, month + 9)
        };
        let days = 365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day;
        Some((days - 719_469) * 86_400 + hour * 3600 + minute * 60 + second)
    };
    parse().ok_or_else(|| anyhow!("time is not of the form 2027-01-04T09:00:00.000Z: {time:?}"))
}

#[cfg(test)]
mod tests {
    use super::unix_seconds;

    #[test]
    fn times_are_read_as_utc() {
        for (text, seconds) in [
            ("1970-01-01T00:00:00Z", 0),
            ("2000-02-29T12:00:00.500Z", 951_825_600),
            ("2027-01-04T09:00:00.000Z", 1_799_053_200),
            ("2100-03-01T00:00:00Z", 4_107_542_400),
        ] {
            assert_eq!(unix_seconds(text).unwrap(), seconds, "{text}");
        }
        for text in [
            "2027-01-04 09:00:00Z",
            "2027-01-04T09:00:00+01:00",
            "2027-13-04T09:00:00Z",
            "",
        ] {
            assert!(unix_seconds(text).is_err(), "{text}");
        }
    }
}
