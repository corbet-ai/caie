//! `caie`: write and read an events journal.

use std::io::{Read, Write, stdin, stdout};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use caie::{
    Event, OutcomeEvent, Recorded, VerdictEvent, append_verdict, load_events, record_outcome,
};
use clap::{Parser, Subcommand};
use serde_json::Value;

/// Reviewer verdicts and attempt outcomes of one events journal.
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
        /// Reviewer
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
            let again = match append_verdict(&events, &event)? {
                Recorded::Appended => "",
                Recorded::AlreadyRecorded => " already recorded",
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
        Command::List {
            events,
            json,
            bound,
        } => {
            let mut listed = load_events(&events)?;
            if bound {
                listed.retain(|event| matches!(event, Event::Verdict(v) if v.is_bound()));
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

fn commits(verdict: &VerdictEvent) -> String {
    match (&verdict.base, &verdict.tip) {
        (Some(base), Some(tip)) if verdict.is_bound() => format!("{base}..{tip}"),
        _ => "not bound to a commit".to_owned(),
    }
}

fn row(event: &Event) -> Result<Value> {
    Ok(match event {
        Event::Verdict(verdict) => {
            let mut row = serde_json::to_value(verdict)?;
            row["bound"] = verdict.is_bound().into();
            row
        }
        Event::Outcome(outcome) => serde_json::to_value(outcome)?,
    })
}

/// One tab-separated line per event; control characters in a value cannot break it.
fn line(event: &Event) -> String {
    let cells = match event {
        Event::Verdict(v) => vec![
            "verdict".to_owned(),
            v.ts.to_string(),
            v.order_id.clone().unwrap_or_else(|| "-".to_owned()),
            v.slice_id.clone().unwrap_or_else(|| "-".to_owned()),
            v.verdict.clone(),
            v.by.clone(),
            commits(v),
        ],
        Event::Outcome(o) => {
            let mut cells = vec![
                "outcome".to_owned(),
                o.ts.map(|ts| ts.to_string()).unwrap_or_default(),
                o.order_id.clone(),
                o.slice_id.clone(),
                o.request_id.clone(),
                match (&o.landed_commit, &o.not_landed_reason) {
                    (Some(commit), _) => format!("landed {commit}"),
                    (None, reason) => {
                        format!("never landed: {}", reason.as_deref().unwrap_or(""))
                    }
                },
            ];
            if o.disagreement {
                cells.push("verdicts disagree".to_owned());
            }
            cells
        }
    };
    cells
        .iter()
        .map(|cell| cell.replace(char::is_control, " "))
        .collect::<Vec<_>>()
        .join("\t")
}
