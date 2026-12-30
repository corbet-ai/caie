//! No line fails a whole read: old lines come back as old form, broken ones with their number.

use std::path::{Path, PathBuf};

use caie::{
    BrokenLine, Event, OutcomeEvent, Recorded, VerdictEvent, append_verdict, load_bound_verdicts,
    load_events, load_outcomes, load_verdicts, record_outcome,
};

const BASE: &str = "1111111111111111111111111111111111111111";
const TIP: &str = "2222222222222222222222222222222222222222";

/// One line of every kind a journal may hold.
fn mixed() -> Vec<String> {
    vec![
        r#"{"order_id":"o-1","verdict":"LAND","ts":1}"#.to_owned(),
        r#"{"order_id":"o-1","slice_id":"sl-1","request_id":"req-1","verdict":"FIX","ts":2}"#
            .to_owned(),
        r#"{"event":"outcome","version":1,"request_id":"req-0","not_landed_reason":"red","ts":3}"#
            .to_owned(),
        "not json".to_owned(),
        r#"{"event":"rumour"}"#.to_owned(),
        r#"{"order_id":"o-1","verdict":"MAYBE","ts":4}"#.to_owned(),
        r#"{"event":"outcome","version":1,"request_id":"req-0","ts":5}"#.to_owned(),
        r#"{"event":"outcome","version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-2","not_landed_reason":"x","ts":6}"#
            .to_owned(),
        format!(
            r#"{{"order_id":"o-2","verdict":"LAND","ts":7,"base":"{BASE}","tip":"{TIP}","maker":"m","session_id":"s","request_id":"req-3"}}"#
        ),
        r#"{"verdict":"LAND","ts":8}"#.to_owned(),
    ]
}

fn journal(dir: &Path) -> PathBuf {
    let path = dir.join("events.jsonl");
    std::fs::write(&path, mixed().join("\n") + "\n").unwrap();
    path
}

fn kind(event: &Event) -> &'static str {
    match event {
        Event::Verdict(_) => "verdict",
        Event::Outcome(_) => "outcome",
        Event::OldVerdict(_) => "old verdict",
        Event::OldOutcome(_) => "old outcome",
        Event::Judged(_) => "judged",
        Event::Broken(_) => "broken",
    }
}

#[test]
fn every_line_comes_back_as_what_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let events = load_events(&journal(dir.path())).unwrap();
    let kinds: Vec<&str> = events.iter().map(kind).collect();
    assert_eq!(
        kinds,
        [
            "old verdict",
            "verdict",
            "old outcome",
            "broken",
            "broken",
            "broken",
            "broken",
            "outcome",
            "old verdict",
            "verdict",
        ]
    );
    let Event::OldOutcome(old) = &events[2] else {
        unreachable!();
    };
    assert_eq!(old.request_id.as_deref(), Some("req-0"));
    assert_eq!((old.order_id.as_ref(), old.slice_id.as_ref()), (None, None));
    assert_eq!(old.not_landed_reason.as_deref(), Some("red"));
    assert_eq!(old.fields["ts"], 3);

    let broken: Vec<&BrokenLine> = events
        .iter()
        .filter_map(|event| match event {
            Event::Broken(broken) => Some(broken),
            _ => None,
        })
        .collect();
    let lines: Vec<usize> = broken.iter().map(|line| line.line).collect();
    assert_eq!(lines, [4, 5, 6, 7]);
    assert!(broken[1].reason.contains("rumour"), "{broken:?}");
    assert!(broken[2].reason.contains("MAYBE"), "{broken:?}");
}

#[test]
fn the_narrower_readers_read_past_what_they_leave_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = journal(dir.path());
    assert_eq!(load_verdicts(&path).unwrap().len(), 4);
    assert_eq!(load_outcomes(&path).unwrap().len(), 1);
    // A line from before slice_id that has the five fields is bound.
    let bound = load_bound_verdicts(&path).unwrap();
    assert_eq!(bound.len(), 1);
    assert_eq!(bound[0].order_id.as_deref(), Some("o-2"));
}

#[test]
fn broken_lines_block_no_writer() {
    let dir = tempfile::tempdir().unwrap();
    let path = journal(dir.path());
    let verdict = VerdictEvent {
        order_id: Some("o-3".into()),
        slice_id: Some("sl-3".into()),
        request_id: Some("req-4".into()),
        ..VerdictEvent::new("LAND", "rev-a@git.example.org", 9).unwrap()
    };
    assert_eq!(append_verdict(&path, &verdict).unwrap(), Recorded::Appended);
    let report = OutcomeEvent::from_report(
        r#"{"version":1,"order_id":"o-3","slice_id":"sl-3","request_id":"req-4","landed_commit":"3333333333333333333333333333333333333333"}"#,
    )
    .unwrap();
    assert_eq!(
        record_outcome(&path, &report, 10).unwrap(),
        Recorded::Appended
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with(&mixed().join("\n")), "old lines are kept");
}
