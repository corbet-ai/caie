//! `caie`: write and read an events journal.

use std::io::{Read, Write, stdin, stdout};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use caie::{
    Cause, Event, JudgedEvent, Judgement, OutcomeEvent, Recorded, VerdictEvent, append_verdict,
    is_envelope, judged_in_media, load_events, record_judged, record_outcome,
};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};

/// Reviewer verdicts, attempt outcomes and the judgements of quality gates, in one journal.
#[derive(Parser)]
#[command(name = "caie", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Append a reviewer verdict: `ORDER_ID VERDICT` in a job, `VERDICT` alone outside one
    #[command(
        override_usage = "caie verdict [ORDER_ID] VERDICT --by <BY> --events <FILE> [OPTIONS]"
    )]
    Verdict {
        /// The order reviewed, then LAND or FIX; a job also gives --slice-id and --request-id
        #[arg(required = true, num_args = 1..=2, value_name = "[ORDER_ID] VERDICT")]
        what: Vec<String>,
        /// Reviewer, as <login>@<forge host> in lower case
        #[arg(long)]
        by: String,
        /// Piece of the order that was reviewed
        #[arg(long)]
        slice_id: Option<String>,
        #[arg(long, value_name = "FILE")]
        events: PathBuf,
        /// Full id of the commit the reviewed change starts from; --base, --tip, --maker and
        /// --session-id come together and with --request-id
        #[arg(long)]
        base: Option<String>,
        /// Full id of the reviewed commit
        #[arg(long)]
        tip: Option<String>,
        /// Maker of the model that reviewed
        #[arg(long)]
        maker: Option<String>,
        /// Session that reviewed
        #[arg(long)]
        session_id: Option<String>,
        /// Request of the attempt reviewed
        #[arg(long)]
        request_id: Option<String>,
    },
    /// Record the factory's final outcome of an attempt from its JSON report
    Outcome {
        #[arg(long, value_name = "FILE")]
        events: PathBuf,
        /// The report; standard input when absent or "-"
        #[arg(long, value_name = "FILE")]
        from: Option<PathBuf>,
    },
    /// Record what quality gates say about pieces of work
    ///
    /// A gate writes one JSON object per piece (schemas/judged-event.schema.json). Events of the
    /// media family (cgs.round.judged and the two around it) are taken as they are. What is
    /// already recorded writes nothing.
    Judged {
        #[arg(long, value_name = "FILE")]
        events: PathBuf,
        /// A file with one or more JSON values, or a folder of .json files; standard input when
        /// absent or "-"
        #[arg(long, value_name = "PATH")]
        from: Option<PathBuf>,
    },
    /// List the events of a journal
    List {
        #[arg(long, value_name = "FILE")]
        events: PathBuf,
        /// A JSON array; each verdict also says whether it is bound
        #[arg(long)]
        json: bool,
        /// Only verdicts bound to a commit
        #[arg(long)]
        bound: bool,
    },
}

fn main() -> Result<()> {
    let out = &mut stdout().lock();
    match Cli::parse().command {
        Command::Verdict {
            what,
            by,
            slice_id,
            events,
            base,
            tip,
            maker,
            session_id,
            request_id,
        } => {
            let (order_id, verdict) = match what.as_slice() {
                [verdict] => (None, verdict),
                [order, verdict] => (Some(order), verdict),
                _ => bail!("a verdict takes an order and LAND or FIX"),
            };
            let event = VerdictEvent {
                order_id: order_id.cloned(),
                slice_id,
                base,
                tip,
                maker,
                session_id,
                request_id,
                ..VerdictEvent::new(verdict, &by, now()?)?
            };
            let (by, again) = match append_verdict(&events, &event)? {
                Recorded::Appended => (by, ""),
                // The name in the journal, which an older line may spell otherwise.
                Recorded::AlreadyRecorded => (
                    load_events(&events)?
                        .iter()
                        .filter_map(Event::verdict)
                        .find(|known| {
                            known.request_id == event.request_id
                                && known.session_id == event.session_id
                                && known.base == event.base
                                && known.tip == event.tip
                        })
                        .map_or(by, |known| known.by.clone()),
                    " already recorded",
                ),
            };
            let order = order_id.map(|id| format!(" for order {id}"));
            writeln!(
                out,
                "verdict {verdict}{} by {by} ({}){again}",
                order.unwrap_or_default(),
                commits(&event)
            )?;
        }
        Command::Outcome { events, from } => {
            let report = OutcomeEvent::from_report(&read_report(from.as_deref())?)?;
            let done = match record_outcome(&events, &report, now()?)? {
                Recorded::Appended => "recorded",
                Recorded::AlreadyRecorded => "already recorded",
            };
            writeln!(out, "outcome of request {} {done}", report.request_id)?;
        }
        Command::Judged { events, from } => {
            let mut lines = Vec::new();
            let mut unread = 0;
            let (theirs, ours): (Vec<Value>, Vec<Value>) =
                values(from.as_deref())?.into_iter().partition(is_envelope);
            let read = ours.into_iter().map(JudgedEvent::from_value);
            for judged in read.chain(judged_in_media(&theirs)) {
                match judged {
                    Ok(judged) => lines.push(judged),
                    Err(why) => {
                        unread += 1;
                        eprintln!("not recorded: {why:#}");
                    }
                }
            }
            let done = record_judged(&events, &lines, now()?)?;
            let new = done.iter().filter(|d| **d == Recorded::Appended).count();
            writeln!(
                out,
                "judged: {new} recorded, {} already recorded",
                done.len() - new
            )?;
            if unread > 0 {
                bail!("{unread} could not be read and are not recorded");
            }
        }
        Command::List {
            events,
            json,
            bound,
        } => {
            let mut listed = load_events(&events)?;
            if bound {
                listed.retain(|event| event.verdict().is_some_and(VerdictEvent::is_bound));
            }
            if json {
                let rows = listed.iter().map(row).collect::<Result<Vec<_>>>()?;
                writeln!(out, "{}", Value::Array(rows))?;
            } else {
                for event in &listed {
                    writeln!(out, "{}", line(event))?;
                }
            }
        }
    }
    Ok(())
}

fn now() -> Result<u64> {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("the clock is before 1970")?;
    Ok(since.as_secs())
}

fn read_report(from: Option<&Path>) -> Result<String> {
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

/// Every JSON value in a file, in the .json files of a folder, or on standard input. A file holds
/// one value, a list of them, or one after the other.
fn values(from: Option<&Path>) -> Result<Vec<Value>> {
    let mut files = Vec::new();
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
        for value in serde_json::Deserializer::from_str(&read_report(Some(&file))?).into_iter() {
            match value.with_context(|| format!("{} is not JSON", file.display()))? {
                Value::Array(list) => out.extend(list),
                value => out.push(value),
            }
        }
    }
    Ok(out)
}

fn commits(verdict: &VerdictEvent) -> String {
    match (&verdict.base, &verdict.tip) {
        (Some(base), Some(tip)) if verdict.is_bound() => format!("{base}..{tip}"),
        _ => "not bound to a commit".to_owned(),
    }
}

fn row(event: &Event) -> Result<Value> {
    Ok(match event {
        Event::Verdict(verdict) => verdict_row(verdict)?,
        Event::OldVerdict(verdict) => {
            let mut row = verdict_row(verdict)?;
            row["old_form"] = true.into();
            row
        }
        Event::Outcome(outcome) => serde_json::to_value(outcome)?,
        Event::Judged(judged) => serde_json::to_value(judged)?,
        Event::OldOutcome(old) => {
            let mut row = Value::Object(old.fields.clone());
            row["old_form"] = true.into();
            row
        }
        Event::Broken(broken) => json!({"broken_line": broken.line, "reason": broken.reason}),
    })
}

fn verdict_row(verdict: &VerdictEvent) -> Result<Value> {
    let mut row = serde_json::to_value(verdict)?;
    row["bound"] = verdict.is_bound().into();
    Ok(row)
}

/// One tab-separated line per event; control characters in a value cannot break it.
fn line(event: &Event) -> String {
    let cells = match event {
        Event::Verdict(v) => verdict_cells("verdict", v),
        Event::OldVerdict(v) => verdict_cells("old-verdict", v),
        Event::Outcome(o) => {
            let mut cells = vec![
                "outcome".to_owned(),
                o.ts.map(|ts| ts.to_string()).unwrap_or_default(),
                o.order_id.clone(),
                o.slice_id.clone(),
                o.request_id.clone(),
                end(o.landed_commit.as_deref(), o.not_landed_reason.as_deref()),
            ];
            if o.slice_closed == Some(true) && o.landed_commit.is_none() {
                cells.push("slice closed".to_owned());
            }
            if o.disagreement {
                cells.push("verdicts disagree".to_owned());
            }
            cells
        }
        Event::Judged(j) => {
            let mut cells = vec![
                "judged".to_owned(),
                j.ts.map(|ts| ts.to_string()).unwrap_or_default(),
                j.gate.name.clone(),
                format!("{}:{}", j.piece.place, j.piece.kind),
                id(j.piece.digest.as_deref().or(j.piece.id.as_deref())),
                id(j.request_id.as_deref()),
                match j.result {
                    Judgement::Passed => "passed",
                    Judgement::Failed => "failed",
                    Judgement::Void => "void",
                }
                .to_owned(),
            ];
            cells.extend(j.reasons.iter().map(|reason| {
                let cause = match reason.cause {
                    Cause::Model => "model",
                    Cause::Ours => "ours",
                    Cause::Stop => "stop",
                };
                format!("{} ({cause})", reason.code)
            }));
            cells
        }
        Event::OldOutcome(o) => vec![
            "old-outcome".to_owned(),
            o.fields.get("ts").map(Value::to_string).unwrap_or_default(),
            id(o.order_id.as_deref()),
            id(o.slice_id.as_deref()),
            id(o.request_id.as_deref()),
            end(o.landed_commit.as_deref(), o.not_landed_reason.as_deref()),
        ],
        Event::Broken(broken) => vec![
            "broken".to_owned(),
            format!("line {}", broken.line),
            broken.reason.clone(),
        ],
    };
    cells
        .iter()
        .map(|cell| cell.replace(char::is_control, " "))
        .collect::<Vec<_>>()
        .join("\t")
}

fn verdict_cells(kind: &str, v: &VerdictEvent) -> Vec<String> {
    vec![
        kind.to_owned(),
        v.ts.to_string(),
        id(v.order_id.as_deref()),
        id(v.slice_id.as_deref()),
        v.verdict.clone(),
        v.by.clone(),
        commits(v),
    ]
}

fn id(value: Option<&str>) -> String {
    value.unwrap_or("-").to_owned()
}

fn end(landed_commit: Option<&str>, not_landed_reason: Option<&str>) -> String {
    match landed_commit {
        Some(commit) => format!("landed {commit}"),
        None => format!("never landed: {}", not_landed_reason.unwrap_or("")),
    }
}
