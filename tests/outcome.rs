//! Outcomes are recorded from the factory's report, once per request, beside the verdicts.

use std::thread;

use caie::{
    Event, OutcomeEvent, Recorded, VerdictEvent, append_verdict, counting_outcomes, load_events,
    load_outcomes, load_verdicts, mark_disagreements, record_outcome,
};

const REPORT: &str = r#"{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-1","not_landed_reason":"red check"}"#;

fn report(text: &str) -> OutcomeEvent {
    OutcomeEvent::from_report(text).unwrap()
}

#[test]
fn a_verdict_is_no_outcome_and_both_share_a_journal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    append_verdict(
        &path,
        &VerdictEvent::new("LAND", "rev-a@git.example.org", 1).unwrap(),
    )
    .unwrap();
    assert!(load_outcomes(&path).unwrap().is_empty());

    record_outcome(&path, &report(REPORT), 2).unwrap();
    append_verdict(
        &path,
        &VerdictEvent::new("FIX", "rev-a@git.example.org", 3).unwrap(),
    )
    .unwrap();

    assert_eq!(load_verdicts(&path).unwrap().len(), 2);
    assert_eq!(load_outcomes(&path).unwrap()[0].ts, Some(2));
    let events = load_events(&path).unwrap();
    assert!(matches!(
        events[..],
        [Event::Verdict(_), Event::Outcome(_), Event::Verdict(_)]
    ));
}

#[test]
fn the_same_report_is_recorded_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let first = record_outcome(&path, &report(REPORT), 10).unwrap();
    let again = record_outcome(&path, &report(REPORT), 20).unwrap();
    assert_eq!(
        (first, again),
        (Recorded::Appended, Recorded::AlreadyRecorded)
    );
    assert_eq!(load_outcomes(&path).unwrap()[0].ts, Some(10));
}

/// A report that did not land, with `slice_closed` as given.
fn open(request: &str, closed: &str) -> OutcomeEvent {
    report(&format!(
        r#"{{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"{request}","not_landed_reason":"red check"{closed}}}"#
    ))
}

const CLOSED: &str = r#","slice_closed":true"#;

#[test]
fn a_slice_is_given_up_by_sending_the_last_outcome_again_closed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    record_outcome(&path, &open("req-1", ""), 1).unwrap();
    // Saying "open" in words is the same report.
    assert_eq!(
        record_outcome(&path, &open("req-1", r#","slice_closed":false"#), 2).unwrap(),
        Recorded::AlreadyRecorded
    );
    let mut given_up = open("req-1", CLOSED);
    given_up.not_landed_reason = Some("given up".into());
    for (at, recorded) in [(3, Recorded::Appended), (4, Recorded::AlreadyRecorded)] {
        assert_eq!(record_outcome(&path, &given_up, at).unwrap(), recorded);
    }
    // A late repeat of the first report does not reopen the slice.
    assert_eq!(
        record_outcome(&path, &open("req-1", ""), 5).unwrap(),
        Recorded::AlreadyRecorded
    );
    let events = load_events(&path).unwrap();
    let counting = counting_outcomes(&events);
    assert!(counting["req-1"].closes_slice());
    assert_eq!(counting.len(), 1);
    assert_eq!(load_outcomes(&path).unwrap().len(), 2);
}

#[test]
fn another_report_that_leaves_the_slice_open_stays_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    record_outcome(&path, &open("req-1", ""), 1).unwrap();
    let mut other = open("req-1", "");
    other.not_landed_reason = Some("abandoned".into());
    for after in ["the first report", "the closing report"] {
        let refused = record_outcome(&path, &other, 2).unwrap_err().to_string();
        assert!(refused.contains("slice_closed"), "after {after}: {refused}");
        record_outcome(&path, &open("req-1", CLOSED), 3).unwrap();
    }
}

#[test]
fn slice_closed_is_a_boolean() {
    for closed in [r#","slice_closed":"yes""#, r#","slice_closed":1"#] {
        let text = format!(
            r#"{{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-1","not_landed_reason":"x"{closed}}}"#
        );
        assert!(OutcomeEvent::from_report(&text).is_err(), "{text}");
    }
}

#[test]
fn a_recorded_landing_is_never_taken_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let landed = report(
        r#"{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-1","landed_commit":"3333333333333333333333333333333333333333"}"#,
    );
    assert!(landed.closes_slice());
    record_outcome(&path, &landed, 1).unwrap();
    let refused = record_outcome(&path, &open("req-1", CLOSED), 2)
        .unwrap_err()
        .to_string();
    assert!(refused.contains("never taken back"), "{refused}");

    // A line another writer put after it does not take it back either.
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(&(serde_json::to_string(&open("req-1", CLOSED)).unwrap() + "\n"));
    std::fs::write(&path, text).unwrap();
    let events = load_events(&path).unwrap();
    assert!(counting_outcomes(&events)["req-1"].landed_commit.is_some());
}

#[test]
fn a_landing_cannot_leave_its_slice_open() {
    let text = r#"{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-1","landed_commit":"3333333333333333333333333333333333333333","slice_closed":false}"#;
    let refused = OutcomeEvent::from_report(text).unwrap_err().to_string();
    assert!(refused.contains("slice_closed"), "{refused}");
}

#[test]
fn writers_racing_on_one_request_record_it_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let writers: Vec<_> = (0..8)
        .map(|now| {
            let path = path.clone();
            thread::spawn(move || record_outcome(&path, &report(REPORT), now).unwrap())
        })
        .collect();
    let appended = writers
        .into_iter()
        .map(|writer| writer.join().unwrap())
        .filter(|recorded| *recorded == Recorded::Appended)
        .count();
    assert_eq!(appended, 1);
    assert_eq!(load_outcomes(&path).unwrap().len(), 1);
}

#[test]
fn unknown_fields_are_kept_and_unknown_versions_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let extended = r#"{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-2","not_landed_reason":"abandoned","later":{"a":1},"review":{"verdict":"FIX","base":"1111111111111111111111111111111111111111","tip":"2222222222222222222222222222222222222222","by":"rev-a"}}"#;
    record_outcome(&path, &report(extended), 1).unwrap();
    let stored = &load_outcomes(&path).unwrap()[0];
    assert_eq!(stored.extra["later"]["a"], 1);
    assert_eq!(stored.review.as_ref().unwrap().extra["by"], "rev-a");

    for version in [r#""version":2,"#, r#""version":"1","#, ""] {
        let text = format!(
            r#"{{{version}"order_id":"o-1","slice_id":"sl-1","request_id":"req-3","not_landed_reason":"x"}}"#
        );
        let refused = OutcomeEvent::from_report(&text).unwrap_err().to_string();
        assert!(refused.contains("version"), "{refused}");
    }
}

#[test]
fn reports_that_do_not_say_how_the_attempt_ended_are_refused() {
    for rest in [
        "",
        r#","not_landed_reason":" ""#,
        r#","landed_commit":"333333""#,
        r#","not_landed_reason":"x","check":"yellow""#,
        r#","not_landed_reason":"x","event":"verdict""#,
        r#","not_landed_reason":"x","review":{"verdict":"LAND","base":"1111111111111111111111111111111111111111"}"#,
    ] {
        let text = format!(
            r#"{{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-4"{rest}}}"#
        );
        assert!(OutcomeEvent::from_report(&text).is_err(), "{text}");
    }
}

#[test]
fn an_unknown_event_kind_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    std::fs::write(
        &path,
        "{\"event\":\"rumour\",\"order_id\":\"o-1\",\"verdict\":\"LAND\",\"ts\":1}\n",
    )
    .unwrap();
    assert!(load_verdicts(&path).unwrap().is_empty());
    let read = load_events(&path).unwrap();
    assert!(
        matches!(&read[..], [Event::Broken(b)] if b.line == 1 && b.reason.contains("rumour")),
        "{read:?}"
    );
}

#[test]
fn a_landing_against_its_own_review_or_check_is_refused_and_takes_no_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let landed = r#""landed_commit":"3333333333333333333333333333333333333333""#;
    let review = |verdict: &str| {
        format!(
            r#""review":{{"verdict":"{verdict}","base":"1111111111111111111111111111111111111111","tip":"2222222222222222222222222222222222222222"}}"#
        )
    };
    let with = |parts: &[&str]| {
        format!(
            r#"{{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-1",{}}}"#,
            parts.join(",")
        )
    };
    for text in [
        with(&[landed, &review("FIX")]),
        with(&[landed, r#""check":"red""#]),
    ] {
        let refused = OutcomeEvent::from_report(&text).unwrap_err().to_string();
        assert!(refused.contains("contradicts"), "{refused}");
    }
    // What did not land may still have had a LAND or a green check.
    let not_landed = with(&[
        r#""not_landed_reason":"main moved""#,
        &review("LAND"),
        r#""check":"green""#,
    ]);
    record_outcome(&path, &report(&not_landed), 1).unwrap();
    assert_eq!(load_outcomes(&path).unwrap().len(), 1);
}

const BASE: &str = "1111111111111111111111111111111111111111";
const TIP: &str = "2222222222222222222222222222222222222222";

fn bound(request: &str, verdict: &str, session: &str, ts: u64) -> VerdictEvent {
    VerdictEvent {
        order_id: Some("o-1".into()),
        slice_id: Some("sl-1".into()),
        base: Some(BASE.into()),
        tip: Some(TIP.into()),
        maker: Some("maker-b".into()),
        session_id: Some(session.into()),
        request_id: Some(request.into()),
        ..VerdictEvent::new(verdict, "rev-a@git.example.org", ts).unwrap()
    }
}

fn reviewed(end: &str, verdict: &str) -> OutcomeEvent {
    report(&format!(
        r#"{{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-1",{end},"review":{{"verdict":"{verdict}","base":"{BASE}","tip":"{TIP}"}}}}"#
    ))
}

const LANDED: &str = r#""landed_commit":"3333333333333333333333333333333333333333""#;
const NOT_LANDED: &str = r#""not_landed_reason":"red check""#;

/// The verdicts of request `req-1` in the order given, then the report.
fn recorded(verdicts: &[&str], outcome: &OutcomeEvent) -> OutcomeEvent {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    for (at, verdict) in verdicts.iter().enumerate() {
        let session = format!("s-{at}");
        append_verdict(&path, &bound("req-1", verdict, &session, at as u64)).unwrap();
    }
    assert_eq!(
        record_outcome(&path, outcome, 9).unwrap(),
        Recorded::Appended
    );
    let line = std::fs::read_to_string(&path).unwrap();
    let written: OutcomeEvent = serde_json::from_str(line.lines().last().unwrap()).unwrap();
    let read = load_outcomes(&path).unwrap().remove(0);
    assert_eq!(read, written, "a reader of the raw line sees the mark too");
    read
}

#[test]
fn a_landing_is_recorded_whatever_the_verdicts_say_and_marked() {
    for verdicts in [&["LAND", "FIX"][..], &["FIX", "LAND"], &["FIX"]] {
        let outcome = recorded(verdicts, &reviewed(LANDED, "LAND"));
        assert!(outcome.disagreement, "{verdicts:?}");
    }
    // A report that did not land is marked when LAND and FIX stand on the request.
    assert!(recorded(&["LAND"], &reviewed(NOT_LANDED, "FIX")).disagreement);
}

#[test]
fn verdicts_that_agree_leave_no_mark() {
    assert!(!recorded(&["LAND", "LAND"], &reviewed(LANDED, "LAND")).disagreement);
    assert!(!recorded(&["FIX"], &reviewed(NOT_LANDED, "FIX")).disagreement);
    assert!(!recorded(&["LAND"], &reviewed(NOT_LANDED, "LAND")).disagreement);
    assert!(!recorded(&[], &reviewed(LANDED, "LAND")).disagreement);
}

#[test]
fn a_verdict_that_arrives_after_the_outcome_marks_it_too() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    append_verdict(&path, &bound("req-2", "FIX", "s-1", 1)).unwrap();
    record_outcome(&path, &reviewed(LANDED, "LAND"), 2).unwrap();
    assert!(
        !load_outcomes(&path).unwrap()[0].disagreement,
        "another request"
    );

    append_verdict(&path, &bound("req-1", "FIX", "s-1", 3)).unwrap();
    assert!(load_outcomes(&path).unwrap()[0].disagreement);
    // The same report again is still the same report.
    assert_eq!(
        record_outcome(&path, &reviewed(LANDED, "LAND"), 4).unwrap(),
        Recorded::AlreadyRecorded
    );
}

#[test]
fn outcomes_kept_apart_from_their_verdicts_are_marked_after_joining() {
    let dir = tempfile::tempdir().unwrap();
    let (events, outcomes) = (dir.path().join("e.jsonl"), dir.path().join("o.jsonl"));
    append_verdict(&events, &bound("req-1", "FIX", "s-1", 1)).unwrap();
    record_outcome(&outcomes, &reviewed(LANDED, "LAND"), 2).unwrap();

    let mut joined = load_events(&events).unwrap();
    joined.extend(load_events(&outcomes).unwrap());
    mark_disagreements(&mut joined);
    assert!(matches!(&joined[1], Event::Outcome(o) if o.disagreement));
}

#[test]
fn a_landing_after_a_report_that_did_not_land_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    record_outcome(&path, &reviewed(NOT_LANDED, "LAND"), 1).unwrap();
    let landed = reviewed(LANDED, "LAND");
    assert_eq!(
        record_outcome(&path, &landed, 2).unwrap(),
        Recorded::Appended
    );
    assert_eq!(
        record_outcome(&path, &landed, 3).unwrap(),
        Recorded::AlreadyRecorded
    );
    assert_eq!(load_outcomes(&path).unwrap().len(), 2);
}

#[test]
fn an_outcome_that_names_another_order_or_slice_than_a_verdict_is_still_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    append_verdict(&path, &bound("req-1", "LAND", "s-1", 1)).unwrap();
    let mut other = reviewed(LANDED, "LAND");
    other.slice_id = "sl-9".into();
    record_outcome(&path, &other, 2).unwrap();
    assert_eq!(load_outcomes(&path).unwrap()[0].slice_id, "sl-9");
}

#[test]
fn an_outcome_names_order_slice_and_request() {
    let full = [
        ("order_id", r#""order_id":"o-1""#),
        ("slice_id", r#""slice_id":"sl-1""#),
        ("request_id", r#""request_id":"req-1""#),
    ];
    for (missing, _) in full {
        let ids: Vec<&str> = full
            .iter()
            .filter(|(name, _)| *name != missing)
            .map(|(_, part)| *part)
            .collect();
        let text = format!(
            r#"{{"version":1,{},"not_landed_reason":"x"}}"#,
            ids.join(",")
        );
        let refused = format!("{:#}", OutcomeEvent::from_report(&text).unwrap_err());
        assert!(refused.contains(missing), "{refused}");
    }
}
