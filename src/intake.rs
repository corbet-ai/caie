//! Taking in what the gates of other programs wrote down: files, folders, standard input.

use std::io::{Read, stdin};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

use crate::{JudgedEvent, Recorded, is_envelope, judged_in_media, record_judged};

/// What [`take_judged`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken {
    pub recorded: usize,
    /// Lines that say what the journal says already.
    pub already: usize,
    /// Why each of the others is not recorded. They block none of the good ones.
    pub refused: Vec<String>,
}

/// Record in the journal `events` every judged line at `from`: a file that holds one JSON value,
/// a list of them or one after the other, a folder of `.json` files, or standard input (`None`
/// or `-`). Events of the media family count as well ([`judged_in_media`]). `now` stamps a line
/// that has no `ts`.
pub fn take_judged(events: &Path, from: Option<&Path>, now: u64) -> Result<Taken> {
    let (theirs, ours): (Vec<Value>, Vec<Value>) = values(from)?.into_iter().partition(is_envelope);
    let mut taken = Taken::default();
    let mut lines = Vec::new();
    let read = ours.into_iter().map(JudgedEvent::from_value);
    for judged in read.chain(judged_in_media(&theirs)) {
        match judged {
            Ok(judged) => lines.push(judged),
            Err(why) => taken.refused.push(format!("{why:#}")),
        }
    }
    let done = record_judged(events, &lines, now)?;
    taken.recorded = done.iter().filter(|d| **d == Recorded::Appended).count();
    taken.already = done.len() - taken.recorded;
    Ok(taken)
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
