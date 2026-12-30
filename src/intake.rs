//! Taking in what other programs wrote down about a piece of work: files, folders, standard input.

use std::io::{Read, stdin};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

use crate::outcome::OUTCOME_EVENT;
use crate::{
    JudgedEvent, OutcomeEvent, Recorded, is_envelope, judged_in_media, record_judged,
    record_outcome,
};

/// What [`take`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken {
    pub recorded: usize,
    /// Lines that say what the journal says already.
    pub already: usize,
    /// Why each of the others is not recorded. They block none of the good ones.
    pub refused: Vec<String>,
}

/// Record in the journal `events` what `from` says about pieces of work: the lines of quality gates,
/// the events of the media family ([`judged_in_media`]) and the factory's reports of how an attempt
/// ended. They may stand mixed. `from` is a file that holds one JSON value, a list of them or one
/// after the other, a folder of `.json` files, or standard input (`None` or `-`). `now` stamps a
/// line that has no `ts`.
pub fn take(events: &Path, from: Option<&Path>, now: u64) -> Result<Taken> {
    let mut taken = Taken::default();
    let (mut media, mut judged, mut outcomes) = (Vec::new(), Vec::new(), Vec::new());
    for value in values(from)? {
        if is_envelope(&value) {
            media.push(value);
            continue;
        }
        let read = if is_outcome(&value) {
            OutcomeEvent::from_value(value).map(|outcome| outcomes.push(outcome))
        } else {
            JudgedEvent::from_value(value).map(|line| judged.push(line))
        };
        if let Err(why) = read {
            taken.refused.push(format!("{why:#}"));
        }
    }
    for line in judged_in_media(&media) {
        match line {
            Ok(line) => judged.push(line),
            Err(why) => taken.refused.push(format!("{why:#}")),
        }
    }
    let mut done = record_judged(events, &judged, now)?;
    for outcome in &outcomes {
        // One report that contradicts the journal keeps none of the others out.
        match record_outcome(events, outcome, now) {
            Ok(recorded) => done.push(recorded),
            Err(why) => taken.refused.push(format!("{why:#}")),
        }
    }
    taken.recorded = done.iter().filter(|d| **d == Recorded::Appended).count();
    taken.already = done.len() - taken.recorded;
    Ok(taken)
}

/// A report of the factory. It need not carry `event`, so the two things only it can say count
/// too.
fn is_outcome(value: &Value) -> bool {
    match value.get("event") {
        Some(event) => event == OUTCOME_EVENT,
        None => ["landed_commit", "not_landed_reason"]
            .iter()
            .any(|field| value.get(field).is_some()),
    }
}

/// The text of a file, or of standard input for `None` and `-`.
pub fn read_text(from: Option<&Path>) -> Result<String> {
    match from {
        Some(path) if path != Path::new("-") => {
            std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))
        }
        _ => {
            let mut text = String::new();
            stdin()
                .read_to_string(&mut text)
                .context("cannot read standard input")?;
            Ok(text)
        }
    }
}

/// Every JSON value in a file, in the `.json` files of a folder, or on standard input.
fn values(from: Option<&Path>) -> Result<Vec<Value>> {
    let mut files: Vec<PathBuf> = Vec::new();
    match from {
        Some(dir) if dir.is_dir() => {
            for entry in
                std::fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))?
            {
                let path = entry?.path();
                if path.extension().is_some_and(|ext| ext == "json") {
                    files.push(path);
                }
            }
            // Named by time in an outbox, so this is the order they were written in.
            files.sort();
        }
        _ => files.push(from.unwrap_or(Path::new("-")).to_owned()),
    }
    let mut out = Vec::new();
    for file in files {
        for value in serde_json::Deserializer::from_str(&read_text(Some(&file))?).into_iter() {
            match value.with_context(|| format!("{} is not JSON", file.display()))? {
                Value::Array(list) => out.extend(list),
                value => out.push(value),
            }
        }
    }
    Ok(out)
}
