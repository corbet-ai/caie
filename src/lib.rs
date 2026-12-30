//! `caie`: the events of one journal. Reviewer verdicts (`LAND`/`FIX`) per order, joined by
//! `cai result report`, the final outcome of each attempt as the factory reports it, and what quality
//! gates say about pieces of any kind.
//!
//! Writers and readers of one journal meet at `<journal>.lock`, so several processes may share it.
//!
//! No line fails a whole read: one from before the three ids (order, slice, request) comes back
//! as old form, one that cannot be read as [`Event::Broken`] with its number and the reason.
//!
//! A last line without a newline that is not a whole JSON value was never acknowledged (the
//! writer died mid-line, or has not finished). Readers ignore it, the next writer moves it to
//! `<journal>.torn`, and both say so on standard error. An append that fails leaves the journal
//! as it was.

use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

mod intake;
mod judged;
mod media;
mod outcome;

pub use intake::{Taken, read_text, take};
pub use judged::{
    Cause, CheckResult, Gate, GateCheck, JUDGED_VERSION, Judge, JudgeKind, JudgeModel, JudgedEvent,
    Judgement, MadeBy, Part, Piece, Reason, counting_judged,
};
pub use media::{is_envelope, judged_in_media};
pub use outcome::{Check, OUTCOME_VERSION, OldOutcome, OutcomeEvent, Review};

/// A reviewer verdict: `LAND` (accepted) or `FIX` (needs another round).
///
/// A verdict of a job names `order_id`, `slice_id` and `request_id` (the attempt reviewed); a
/// review outside a job names no order.
///
/// A verdict is *bound* when it has all of `base`, `tip`, `maker`, `session_id` and
/// `request_id`, and `base` differs from `tip`. A new verdict with any of the first four
/// carries all five; an older line with only some of them stays readable and is not bound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerdictEvent {
    /// What was asked for; absent for a review outside a job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_id: Option<String>,
    /// The piece of the order that lands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slice_id: Option<String>,
    pub verdict: String,
    /// Who reviewed, as `<login>@<forge host>` ([`check_by`]); older lines may hold anything or
    /// nothing.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    pub ts: u64,
    /// Full id of the commit the reviewed change starts from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Full id of the reviewed commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip: Option<String>,
    /// Maker of the model that reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
    /// Session that reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The request (one attempt at the slice) this review belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Fields this version does not know, kept as read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl VerdictEvent {
    /// A review outside a job, stamped `ts`. A job's verdict sets `order_id`, `slice_id` and
    /// `request_id` on it.
    pub fn new(verdict: &str, by: &str, ts: u64) -> Result<Self> {
        let event = Self {
            order_id: None,
            slice_id: None,
            verdict: verdict.to_owned(),
            by: by.to_owned(),
            ts,
            base: None,
            tip: None,
            maker: None,
            session_id: None,
            request_id: None,
            extra: Map::new(),
        };
        event.validate()?;
        Ok(event)
    }

    /// Whether the verdict can be held to one change and one attempt.
    pub fn is_bound(&self) -> bool {
        let commits = match (&self.base, &self.tip) {
            (Some(base), Some(tip)) => base != tip && is_commit_id(base) && is_commit_id(tip),
            _ => false,
        };
        commits
            && [&self.maker, &self.session_id]
                .iter()
                .all(|field| field.as_ref().is_some_and(|v| !v.trim().is_empty()))
            && self.request_id.as_deref().is_some_and(is_request_id)
    }

    /// The rules a new verdict meets before it is written.
    pub fn validate(&self) -> Result<()> {
        self.check_readable()?;
        check_by(&self.by)?;
        // A flattened extra key with a known name (or `event`) overwrites it on read-back.
        check_extra(
            &self.extra,
            &[
                "event",
                "order_id",
                "slice_id",
                "verdict",
                "by",
                "ts",
                "base",
                "tip",
                "maker",
                "session_id",
                "request_id",
            ],
            "verdict",
        )?;
        match (&self.order_id, &self.slice_id, &self.request_id) {
            (Some(_), Some(_), Some(_)) | (None, None, _) => {}
            (Some(_), _, _) => bail!(
                "a verdict with an order_id needs slice_id and request_id: rounds are counted \
                 per slice"
            ),
            (None, Some(_), _) => bail!("a slice_id comes with its order_id"),
        }
        if self.slice_id.as_ref().is_some_and(|v| v.trim().is_empty()) {
            bail!("verdict slice_id must not be empty");
        }
        if let Some(request) = &self.request_id {
            check_request_id(request)?;
        }
        let binding = [
            ("base", &self.base),
            ("tip", &self.tip),
            ("maker", &self.maker),
            ("session_id", &self.session_id),
        ];
        if binding.iter().all(|(_, value)| value.is_none()) {
            return Ok(());
        }
        let mut missing: Vec<&str> = binding
            .iter()
            .filter(|(_, value)| value.is_none())
            .map(|(field, _)| *field)
            .collect();
        if self.request_id.is_none() {
            missing.push("request_id");
        }
        if !missing.is_empty() {
            bail!(
                "half-bound verdict: base, tip, maker and session_id come together and with \
                 request_id; missing {}",
                missing.join(", ")
            );
        }
        for (field, value) in binding {
            let value = value.as_deref().unwrap_or_default();
            match field {
                "base" | "tip" => check_commit_id(field, value)?,
                _ if value.trim().is_empty() => bail!("verdict {field} must not be empty"),
                _ => {}
            }
        }
        if self.base == self.tip {
            bail!("base and tip of a reviewed change differ");
        }
        Ok(())
    }

    /// The rules every line meets, however old.
    fn check_readable(&self) -> Result<()> {
        if self.order_id.as_ref().is_some_and(|v| v.trim().is_empty()) {
            bail!("verdict order id must not be empty");
        }
        if let Some(version) = self.extra.get("version")
            && version.as_u64() != Some(1)
        {
            bail!("unknown verdict version {version}");
        }
        check_verdict(&self.verdict)
    }
}

/// Refuse any spelling of a person or program but `<login>@<forge host>` in lower case, as in
/// `ada@git.example.org`; a bot's login ends in `[bot]`, as the forge names it. A program
/// without a login of its own is written as the login it runs for. This is for what is about to
/// be written: older lines keep what they say.
pub fn check_by(by: &str) -> Result<()> {
    // Letters and digits at both ends, `also` between them.
    let part = |text: &str, also: &[u8]| {
        let plain = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
        let bytes = text.as_bytes();
        bytes.first().is_some_and(plain)
            && bytes.last().is_some_and(plain)
            && bytes.iter().all(|byte| plain(byte) || also.contains(byte))
    };
    let spelt = by.split_once('@').is_some_and(|(login, host)| {
        part(login.strip_suffix("[bot]").unwrap_or(login), b"-_.")
            && host.contains('.')
            && host.split('.').all(|label| part(label, b"-"))
    });
    if !spelt {
        bail!(
            "by must be <login>@<forge host> in lower case, as in ada@git.example.org, got {by:?}"
        );
    }
    Ok(())
}

pub(crate) fn check_extra(
    extra: &Map<String, Value>,
    forbidden: &[&str],
    kind: &str,
) -> Result<()> {
    if let Some(field) = forbidden.iter().find(|field| extra.contains_key(**field)) {
        bail!("{kind} extra must not hold field {field:?}");
    }
    Ok(())
}

fn check_verdict(verdict: &str) -> Result<()> {
    if verdict != "LAND" && verdict != "FIX" {
        bail!("verdict must be LAND or FIX, got {verdict:?}");
    }
    Ok(())
}

/// Only a full object id names one exact commit: no abbreviation, no ref name.
fn is_commit_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64)
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn check_commit_id(field: &str, id: &str) -> Result<()> {
    if !is_commit_id(id) {
        bail!("{field} must be a full commit id (40 or 64 lowercase hex digits), got {id:?}");
    }
    Ok(())
}

/// A request id is matched byte for byte, so none may differ from another by outer space.
fn is_request_id(id: &str) -> bool {
    !id.is_empty() && id.trim() == id
}

fn check_request_id(id: &str) -> Result<()> {
    if !is_request_id(id) {
        bail!("request_id must not be empty or have leading or trailing space, got {id:?}");
    }
    Ok(())
}

/// Append one verdict event as a JSON line (under the journal's exclusive lock, fsynced,
/// creating parent directories).
///
/// A bound verdict is recorded once: the same request, session, commits and verdict again (at
/// any `ts`) writes nothing, the other verdict for them is refused. Another session is a
/// second review and is kept. Unbound verdicts are all appended.
pub fn append_verdict(path: &Path, event: &VerdictEvent) -> Result<Recorded> {
    event.validate()?;
    let line = serde_json::to_string(event)?;
    let path = &resolve(path);
    let _lock = lock_exclusive(path)?;
    // A new verdict with a session is a bound one; without it nothing tells two reviews apart.
    if let (Some(request), Some(_)) = (&event.request_id, &event.session_id) {
        let mut recorded = false;
        let (events, _) = read_events(path)?;
        for known in events.iter().filter_map(Event::verdict) {
            if known.request_id != event.request_id
                || known.session_id != event.session_id
                || known.base != event.base
                || known.tip != event.tip
            {
                continue;
            }
            if known.verdict != event.verdict {
                bail!(
                    "this review of request {request:?} is already recorded as {} in {}",
                    known.verdict,
                    path.display()
                );
            }
            // A line from before slice_id has none to compare.
            if known.order_id != event.order_id
                || (known.slice_id.is_some() && known.slice_id != event.slice_id)
            {
                bail!(
                    "this review of request {request:?} is already recorded for another order or slice in {}",
                    path.display()
                );
            }
            if known.maker != event.maker {
                bail!(
                    "this review of request {request:?} is already recorded for another maker in {}",
                    path.display()
                );
            }
            // A line from before `by` had one spelling names nobody to compare with.
            if known.by != event.by && check_by(&known.by).is_ok() {
                bail!(
                    "this review of request {request:?} is already recorded by {} in {}",
                    known.by,
                    path.display()
                );
            }
            recorded = true;
        }
        if recorded {
            return Ok(Recorded::AlreadyRecorded);
        }
    }
    append_line(path, &line)?;
    Ok(Recorded::Appended)
}

/// One line of the journal as it reads.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Verdict(VerdictEvent),
    Outcome(OutcomeEvent),
    /// What a quality gate says about one piece.
    Judged(Box<JudgedEvent>),
    /// A verdict from before the three ids: it names an order without slice or request.
    OldVerdict(VerdictEvent),
    /// An outcome from before the three ids.
    OldOutcome(OldOutcome),
    /// A line this version cannot read.
    Broken(BrokenLine),
}

impl Event {
    /// The verdict of the line, old form or not.
    pub fn verdict(&self) -> Option<&VerdictEvent> {
        match self {
            Self::Verdict(verdict) | Self::OldVerdict(verdict) => Some(verdict),
            _ => None,
        }
    }
}

/// Where a journal holds a line that cannot be read, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenLine {
    /// Counted from 1.
    pub line: usize,
    pub reason: String,
}

/// Whether [`append_verdict`], [`record_outcome`] or [`record_judged`] wrote a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recorded {
    Appended,
    AlreadyRecorded,
}

/// Record the factory's outcome of an attempt.
///
/// A landing is a fact read back from main: it is recorded whatever the journal holds, and it
/// is never taken back, so a report that did not land is refused after one. A slice is given up
/// by sending its last outcome again with `slice_closed`; that and a landing are all that may
/// follow a report of a request, and the last one counts ([`counting_outcomes`]). A report
/// already there writes nothing.
/// The line carries `disagreement` when the verdicts on the request say so (see
/// [`mark_disagreements`]). `now` stamps a report that has no `ts`.
pub fn record_outcome(path: &Path, outcome: &OutcomeEvent, now: u64) -> Result<Recorded> {
    outcome.validate()?;
    let path = &resolve(path);
    let _lock = lock_exclusive(path)?;
    let (mut events, _) = read_events(path)?;
    let request = &outcome.request_id;
    let known: Vec<&OutcomeEvent> = events
        .iter()
        .filter_map(|event| match event {
            Event::Outcome(known) if known.request_id == *request => Some(known),
            _ => None,
        })
        .collect();
    if known.iter().any(|known| same_report(known, outcome)) {
        return Ok(Recorded::AlreadyRecorded);
    }
    if outcome.landed_commit.is_none() {
        if known.iter().any(|k| k.landed_commit.is_some()) {
            bail!(
                "request {request:?} landed according to {}: a recorded landing is never taken back",
                path.display()
            );
        }
        if !known.is_empty() && !outcome.closes_slice() {
            bail!(
                "request {request:?} already has another outcome in {}: after it only a landing or \
                 a report with slice_closed true follows",
                path.display()
            );
        }
    }
    if events.iter().filter_map(Event::verdict).any(|v| {
        v.request_id.as_ref() == Some(request)
            && (v
                .order_id
                .as_ref()
                .is_some_and(|id| *id != outcome.order_id)
                || v.slice_id
                    .as_ref()
                    .is_some_and(|id| *id != outcome.slice_id))
    }) {
        eprintln!(
            "warning: {}: the outcome of request {request:?} names another order or slice than \
             a verdict on it",
            path.display()
        );
    }
    events.push(Event::Outcome(OutcomeEvent {
        ts: outcome.ts.or(Some(now)),
        ..outcome.clone()
    }));
    mark_disagreements(&mut events);
    let line = serde_json::to_string(match events.last() {
        Some(Event::Outcome(stamped)) => stamped,
        _ => unreachable!("the outcome was pushed last"),
    })?;
    append_line(path, &line)?;
    Ok(Recorded::Appended)
}

/// Record what gates said, all of it or, when one line breaks a rule, nothing. `now` stamps a line
/// that has no `ts`.
///
/// A gate may judge a piece again: the later line counts and the earlier one stays readable
/// ([`counting_judged`]). A line that says what the last one about the same piece says already
/// writes nothing, so handing in the same report twice does no harm.
pub fn record_judged(path: &Path, lines: &[JudgedEvent], now: u64) -> Result<Vec<Recorded>> {
    for judged in lines {
        judged.validate()?;
    }
    let path = &resolve(path);
    let _lock = lock_exclusive(path)?;
    let (events, _) = read_events(path)?;
    let mut text = Vec::new();
    let mut recorded = Vec::with_capacity(lines.len());
    for new in judged::not_yet_said(&events, lines, now) {
        recorded.push(match new {
            Some(judged) => {
                text.push(serde_json::to_string(&judged)?);
                Recorded::Appended
            }
            None => Recorded::AlreadyRecorded,
        });
    }
    if !text.is_empty() {
        append_line(path, &text.join("\n"))?;
    }
    Ok(recorded)
}

/// Whether two reports say the same: what the journal adds is left aside, and so is how an
/// open or closed slice is spelt.
fn same_report(known: &OutcomeEvent, report: &OutcomeEvent) -> bool {
    let said = |outcome: &OutcomeEvent| OutcomeEvent {
        ts: None,
        disagreement: false,
        slice_closed: Some(outcome.closes_slice()),
        ..outcome.clone()
    };
    said(known) == said(report)
}

/// The outcome that counts for each request among `events`: its last landing, else its last
/// report.
pub fn counting_outcomes(events: &[Event]) -> BTreeMap<&str, &OutcomeEvent> {
    let mut counting: BTreeMap<&str, &OutcomeEvent> = BTreeMap::new();
    for event in events {
        let Event::Outcome(outcome) = event else {
            continue;
        };
        let taken_back = outcome.landed_commit.is_none()
            && counting
                .get(outcome.request_id.as_str())
                .is_some_and(|known| known.landed_commit.is_some());
        if !taken_back {
            counting.insert(&outcome.request_id, outcome);
        }
    }
    counting
}

/// Set `disagreement` on every outcome whose request has a `FIX` beside a `LAND` or a landing,
/// among all verdicts in `events` and all its reports, in whatever order they came.
/// A mark already there stays. [`load_events`] does this for one file; call it again after
/// joining the events of two.
pub fn mark_disagreements(events: &mut [Event]) {
    let mut said: HashMap<String, (bool, bool)> = HashMap::new();
    for verdict in events.iter().filter_map(Event::verdict) {
        if let Some(request) = &verdict.request_id {
            let (fix, land) = said.entry(request.clone()).or_default();
            *fix |= verdict.verdict == "FIX";
            *land |= verdict.verdict == "LAND";
        }
    }
    for event in events.iter() {
        if let Event::Outcome(outcome) = event {
            let (fix, land) = said.entry(outcome.request_id.clone()).or_default();
            let word = outcome
                .review
                .as_ref()
                .map(|review| review.verdict.as_str());
            *fix |= word == Some("FIX");
            *land |= word == Some("LAND") || outcome.landed_commit.is_some();
        }
    }
    for event in events {
        if let Event::Outcome(outcome) = event {
            let (fix, land) = said.get(&outcome.request_id).copied().unwrap_or_default();
            outcome.disagreement |= fix && land;
        }
    }
}

/// Load every event from `path`, in file order (empty when the file does not exist).
pub fn load_events(path: &Path) -> Result<Vec<Event>> {
    let path = &resolve(path);
    let (mut events, unfinished) = under_shared_lock(path, || read_events(path))?;
    mark_disagreements(&mut events);
    if unfinished > 0 {
        eprintln!(
            "warning: {}: {unfinished} bytes of an unfinished last line ignored",
            path.display()
        );
    }
    Ok(events)
}

/// Load all verdicts from `path`, old form too, in file order. A broken line is named on
/// standard error; [`load_events`] hands it to the caller.
pub fn load_verdicts(path: &Path) -> Result<Vec<VerdictEvent>> {
    let mut verdicts = Vec::new();
    for event in load_events(path)? {
        match event {
            Event::Verdict(verdict) | Event::OldVerdict(verdict) => verdicts.push(verdict),
            Event::Broken(broken) => warn_broken(path, &broken),
            Event::Outcome(_) | Event::OldOutcome(_) | Event::Judged(_) => {}
        }
    }
    Ok(verdicts)
}

/// Load the recorded outcomes from `path`, in file order. Broken lines and outcomes of the old
/// form are named on standard error; [`load_events`] hands them to the caller.
pub fn load_outcomes(path: &Path) -> Result<Vec<OutcomeEvent>> {
    let mut outcomes = Vec::new();
    for event in load_events(path)? {
        match event {
            Event::Outcome(outcome) => outcomes.push(outcome),
            Event::Broken(broken) => warn_broken(path, &broken),
            Event::OldOutcome(old) => eprintln!(
                "warning: {}: an outcome from before the three ids is left out (request {:?})",
                path.display(),
                old.request_id.unwrap_or_default()
            ),
            Event::Verdict(_) | Event::OldVerdict(_) | Event::Judged(_) => {}
        }
    }
    Ok(outcomes)
}

fn warn_broken(path: &Path, broken: &BrokenLine) {
    eprintln!(
        "warning: {}: line {} is not read: {}",
        path.display(),
        broken.line,
        broken.reason
    );
}

/// The events and the length of an unfinished last line, which is not among them. The caller
/// holds the lock.
fn read_events(path: &Path) -> Result<(Vec<Event>, usize)> {
    let bytes = read_journal(path)?;
    let (_, tail) = split_tail(&bytes);
    let unfinished = if is_torn(tail) { tail.len() } else { 0 };
    let mut out = Vec::new();
    let finished = &bytes[..bytes.len() - unfinished];
    for (idx, line) in finished.split(|&byte| byte == b'\n').enumerate() {
        if line.trim_ascii().is_empty() {
            continue;
        }
        out.push(parse_bytes(line).unwrap_or_else(|err| {
            Event::Broken(BrokenLine {
                line: idx + 1,
                reason: format!("{err:#}"),
            })
        }));
    }
    Ok((out, unfinished))
}

/// The journal split after its last newline: whole lines, and an unterminated tail.
fn split_tail(bytes: &[u8]) -> (&[u8], &[u8]) {
    let end = bytes
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |at| at + 1);
    bytes.split_at(end)
}

/// Whether an unterminated tail is a write that never finished: not a whole JSON value
/// (possibly cut inside a character). Nobody was told it was written.
fn is_torn(tail: &[u8]) -> bool {
    !tail.trim_ascii().is_empty() && serde_json::from_slice::<IgnoredAny>(tail).is_err()
}

fn parse_bytes(line: &[u8]) -> Result<Event> {
    let line = std::str::from_utf8(line).context("malformed JSON line")?;
    parse_line(line.trim())
}

fn parse_line(line: &str) -> Result<Event> {
    let value: Value = serde_json::from_str(line).context("malformed JSON line")?;
    match value.get("event") {
        None => {
            let verdict: VerdictEvent =
                serde_json::from_value(value).context("malformed verdict line")?;
            verdict.check_readable()?;
            let ids_missing = verdict.slice_id.is_none() || verdict.request_id.is_none();
            Ok(if verdict.order_id.is_some() && ids_missing {
                Event::OldVerdict(verdict)
            } else {
                Event::Verdict(verdict)
            })
        }
        Some(kind) if kind == outcome::OUTCOME_EVENT => outcome::read_line(value),
        Some(kind) if kind == judged::JUDGED_EVENT => {
            Ok(Event::Judged(Box::new(JudgedEvent::from_value(value)?)))
        }
        Some(kind) => bail!("unknown event kind {kind}"),
    }
}

/// Load only the verdicts bound to a commit, in file order.
pub fn load_bound_verdicts(path: &Path) -> Result<Vec<VerdictEvent>> {
    let mut verdicts = load_verdicts(path)?;
    verdicts.retain(VerdictEvent::is_bound);
    Ok(verdicts)
}

/// The file the journal path leads to, so that every name of one journal meets on one lock.
/// A journal that does not exist yet is followed through a dangling symlink and placed in its
/// resolved directory.
fn resolve(path: &Path) -> PathBuf {
    if let Ok(real) = std::fs::canonicalize(path) {
        return real;
    }
    let mut path = path.to_path_buf();
    // As many links as the kernel follows; a loop fails at open.
    for _ in 0..40 {
        let Ok(target) = std::fs::read_link(&path) else {
            break;
        };
        // An absolute target replaces the whole path.
        path = path.parent().unwrap_or(Path::new("")).join(target);
    }
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return path;
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    match std::fs::canonicalize(dir) {
        Ok(dir) => dir.join(name),
        Err(_) => path,
    }
}

/// The file `<journal><suffix>` beside the journal.
fn beside(journal: &Path, suffix: &str) -> PathBuf {
    let mut name = journal.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Take the journal's exclusive lock; dropping the returned file releases it.
fn lock_exclusive(journal: &Path) -> Result<File> {
    if let Some(parent) = journal.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    let path = beside(journal, ".lock");
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    file.lock()
        .with_context(|| format!("cannot lock {}", path.display()))?;
    Ok(file)
}

/// Take the journal's shared lock. A journal no writer has locked yet is read as it is:
/// reading creates no file.
fn lock_shared(journal: &Path) -> Result<Option<File>> {
    let path = beside(journal, ".lock");
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).with_context(|| format!("cannot open {}", path.display())),
    };
    file.lock_shared()
        .with_context(|| format!("cannot lock {}", path.display()))?;
    Ok(Some(file))
}

/// Run `read` while no writer of `journal` is at work. A first writer may make the lock
/// file while an unlocked read is under way: then it is read again, under the lock.
fn under_shared_lock<T>(journal: &Path, mut read: impl FnMut() -> Result<T>) -> Result<T> {
    let held = lock_shared(journal)?;
    let got = read()?;
    if held.is_none()
        && let Some(_held) = lock_shared(journal)?
    {
        return read();
    }
    Ok(got)
}

/// The journal's bytes, empty when it does not exist. The caller holds the lock.
fn read_journal(path: &Path) -> Result<Vec<u8>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// Cut the unfinished last line off the journal, `keep` bytes long without it, and keep its
/// bytes in `<journal>.torn`.
fn set_aside(path: &Path, journal: &File, keep: u64, unfinished: &[u8]) -> Result<()> {
    let aside = beside(path, ".torn");
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(&aside)
        .and_then(|mut file| {
            file.write_all(unfinished)?;
            file.write_all(b"\n")?;
            file.sync_all()
        })
        .with_context(|| format!("cannot write {}", aside.display()))?;
    journal
        .set_len(keep)
        .and_then(|()| journal.sync_all())
        .with_context(|| format!("cannot cut {}", path.display()))?;
    eprintln!(
        "warning: {}: {} bytes of an unfinished last line moved to {}",
        path.display(),
        unfinished.len(),
        aside.display()
    );
    Ok(())
}

/// Append one line (or several, joined by newlines) and fsync; on failure the journal keeps its old length. The caller holds
/// the exclusive lock.
///
/// An unterminated last line is settled first: a torn write is set aside, a whole value is
/// completed with its newline, whether or not this crate can read it.
fn append_line(path: &Path, line: &str) -> Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .with_context(|| format!("cannot read {}", path.display()))?;
    let (whole, tail) = split_tail(&bytes);
    let mut len = bytes.len() as u64;
    let mut out = Vec::with_capacity(line.len() + 2);
    if is_torn(tail) {
        len = whole.len() as u64;
        set_aside(path, &file, len, tail)?;
    } else if !tail.is_empty() {
        out.push(b'\n');
    }
    out.extend_from_slice(line.as_bytes());
    out.push(b'\n');
    let written = file.write_all(&out).and_then(|()| file.sync_all());
    if written.is_err() {
        // If this fails too, the next writer finds an unfinished line and sets it aside.
        let _ = file.set_len(len);
    }
    written.with_context(|| format!("cannot write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_the_first_writer_overtook_is_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        let mut reads = 0;
        let got = under_shared_lock(&path, || {
            reads += 1;
            if reads == 1 {
                // the first writer arrives during the read
                drop(lock_exclusive(&path)?);
            } else if reads == 2 {
                assert!(
                    OpenOptions::new()
                        .append(true)
                        .open(beside(&path, ".lock"))
                        .unwrap()
                        .try_lock()
                        .is_err()
                );
            }
            Ok(reads)
        });
        assert_eq!(got.unwrap(), 2);
        // With the lock file there, or no writer at all, once is enough.
        let mut reads = 0;
        assert_eq!(
            under_shared_lock(&path, || {
                reads += 1;
                Ok(7)
            })
            .unwrap(),
            7
        );
        assert_eq!(reads, 1);
        let mut reads = 0;
        under_shared_lock(&dir.path().join("other.jsonl"), || {
            reads += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(reads, 1);
    }

    #[test]
    fn a_verdict_that_would_read_as_another_kind_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        let mut verdict = VerdictEvent::new("LAND", "a@git.example.org", 1).unwrap();
        verdict.extra.insert("note".into(), "kept".into());
        verdict.extra.insert("version".into(), 1.into());
        append_verdict(&path, &verdict).unwrap();
        verdict.extra.insert("event".into(), "verdict".into());
        assert!(append_verdict(&path, &verdict).is_err());
        assert_eq!(load_events(&path).unwrap().len(), 1);
    }

    #[test]
    fn extra_cannot_shadow_known_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        let mut verdict = VerdictEvent::new("LAND", "a@git.example.org", 1).unwrap();
        verdict.extra.insert("verdict".into(), "FIX".into());
        assert!(append_verdict(&path, &verdict).is_err());
        assert!(load_events(&path).unwrap().is_empty());

        let id = "1".repeat(40);
        let report = format!(
            r#"{{"version":1,"order_id":"o","slice_id":"s","request_id":"r","landed_commit":"{id}","review":{{"verdict":"LAND","base":"{id}","tip":"{id}","note":"kept"}},"note":"kept"}}"#
        );
        let mut outcome = OutcomeEvent::from_report(&report).unwrap();
        outcome.extra.insert("event".into(), "verdict".into());
        assert!(record_outcome(&path, &outcome, 1).is_err());
        outcome.extra.remove("event");
        outcome
            .extra
            .insert("landed_commit".into(), id.clone().into());
        assert!(record_outcome(&path, &outcome, 1).is_err());
        outcome.extra.remove("landed_commit");
        outcome
            .review
            .as_mut()
            .unwrap()
            .extra
            .insert("verdict".into(), "FIX".into());
        assert!(record_outcome(&path, &outcome, 1).is_err());
        assert!(load_events(&path).unwrap().is_empty());

        outcome.review.as_mut().unwrap().extra.remove("verdict");
        record_outcome(&path, &outcome, 1).unwrap();
        assert_eq!(load_events(&path).unwrap().len(), 1);
    }

    #[test]
    fn a_fix_of_one_report_and_the_landing_of_another_disagree() {
        let report = |extra: &str| {
            let text = format!(
                r#"{{"version":1,"order_id":"o","slice_id":"s","request_id":"r",{extra}}}"#
            );
            Event::Outcome(OutcomeEvent::from_report(&text).unwrap())
        };
        let id = "1".repeat(40);
        let landed = format!(r#""landed_commit":"{id}""#);
        let refused = |word: &str| {
            format!(
                r#""not_landed_reason":"x","review":{{"verdict":"{word}","base":"{id}","tip":"{id}"}}"#
            )
        };
        for (word, disagreed) in [("FIX", true), ("LAND", false)] {
            let mut events = [report(&refused(word)), report(&landed)];
            mark_disagreements(&mut events);
            for event in &events {
                let Event::Outcome(outcome) = event else {
                    unreachable!()
                };
                assert_eq!(outcome.disagreement, disagreed, "{word}");
            }
        }
    }

    #[test]
    fn append_and_load_roundtrip_and_bad_verdict_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        append_verdict(
            &path,
            &VerdictEvent::new("LAND", "rev-a@git.example.org", 100).unwrap(),
        )
        .unwrap();
        append_verdict(
            &path,
            &VerdictEvent::new("FIX", "rev-b@git.example.org", 110).unwrap(),
        )
        .unwrap();
        let rows = load_verdicts(&path).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].verdict, "LAND");
        assert!(VerdictEvent::new("MAYBE", "x@git.example.org", 1).is_err());
        assert!(
            load_verdicts(&dir.path().join("missing.jsonl"))
                .unwrap()
                .is_empty()
        );
    }
}
