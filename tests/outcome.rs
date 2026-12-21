//! Outcomes are recorded from the factory's report, once per request, beside the verdicts.

use std::thread;

use caie::{
    Event, OutcomeEvent, Recorded, VerdictEvent, append_verdict, load_events, load_outcomes,
    load_verdicts, record_outcome,
};

const REPORT: &str = r#"{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-1","not_landed_reason":"red check"}"#;

fn report(text: &str) -> OutcomeEvent {
    OutcomeEvent::from_report(text).unwrap()
}

#[test]
fn a_verdict_is_no_outcome_and_both_share_a_journal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    append_verdict(&path, &VerdictEvent::new("LAND", "rev-a", 1).unwrap()).unwrap();
    assert!(load_outcomes(&path).unwrap().is_empty());

    record_outcome(&path, &report(REPORT), 2).unwrap();
    append_verdict(&path, &VerdictEvent::new("FIX", "rev-a", 3).unwrap()).unwrap();

    assert_eq!(load_verdicts(&path).unwrap().len(), 2);
    assert_eq!(load_outcomes(&path).unwrap()[0].ts, Some(2));
    let events = load_events(&path).unwrap();
    assert!(matches!(
        events[..],
        [Event::Verdict(_), Event::Outcome(_), Event::Verdict(_)]
    ));
}

#[test]
fn one_outcome_per_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let first = record_outcome(&path, &report(REPORT), 10).unwrap();
    let again = record_outcome(&path, &report(REPORT), 20).unwrap();
    assert_eq!(
        (first, again),
        (Recorded::Appended, Recorded::AlreadyRecorded)
    );

    let other = report(
        r#"{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-1","landed_commit":"3333333333333333333333333333333333333333"}"#,
    );
    let refused = record_outcome(&path, &other, 30).unwrap_err().to_string();
    assert!(refused.contains("req-1"), "{refused}");
    assert_eq!(load_outcomes(&path).unwrap().len(), 1);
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
fn an_unknown_event_kind_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    std::fs::write(
        &path,
        "{\"event\":\"rumour\",\"order_id\":\"o-1\",\"verdict\":\"LAND\",\"ts\":1}\n",
    )
    .unwrap();
    let refused = format!("{:#}", load_verdicts(&path).unwrap_err());
    assert!(
        refused.contains("events.jsonl:1") && refused.contains("rumour"),
        "{refused}"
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
        ..VerdictEvent::new(verdict, "rev-a", ts).unwrap()
    }
}

fn reviewed(end: &str, verdict: &str) -> OutcomeEvent {
    report(&format!(
        r#"{{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-1",{end},"review":{{"verdict":"{verdict}","base":"{BASE}","tip":"{TIP}"}}}}"#
    ))
}

const LANDED: &str = r#""landed_commit":"3333333333333333333333333333333333333333""#;
const NOT_LANDED: &str = r#""not_landed_reason":"red check""#;

#[test]
fn an_outcome_against_the_recorded_verdict_is_refused_with_the_reason() {
    for (recorded, outcome, reason) in [
        ("FIX", reviewed(LANDED, "LAND"), "it says landed"),
        ("LAND", reviewed(NOT_LANDED, "FIX"), "its review says FIX"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        append_verdict(&path, &bound("req-1", recorded, "s-1", 1)).unwrap();
        let refused = record_outcome(&path, &outcome, 2).unwrap_err().to_string();
        assert!(refused.contains(reason), "{refused}");
        assert!(load_outcomes(&path).unwrap().is_empty());
        // The request's place is still free for the report that agrees.
        record_outcome(&path, &reviewed(NOT_LANDED, recorded), 3).unwrap();
    }
}

#[test]
fn the_latest_bound_verdict_of_the_same_request_is_the_one_that_counts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    append_verdict(&path, &bound("req-1", "FIX", "s-1", 1)).unwrap();
    append_verdict(&path, &bound("req-1", "LAND", "s-2", 2)).unwrap();
    append_verdict(&path, &bound("req-2", "FIX", "s-1", 3)).unwrap();
    record_outcome(&path, &reviewed(LANDED, "LAND"), 4).unwrap();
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

#[test]
fn an_outcome_that_names_another_slice_or_order_than_the_verdict_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let mut verdict = bound("req-1", "LAND", "s-1", 1);
    verdict.slice_id = Some("sl-1".into());
    append_verdict(&path, &verdict).unwrap();
    for (field, value) in [("slice", "sl-9"), ("order", "o-9")] {
        let mut other = reviewed(LANDED, "LAND");
        match field {
            "slice" => other.slice_id = value.into(),
            _ => other.order_id = value.into(),
        }
        let refused = record_outcome(&path, &other, 2).unwrap_err().to_string();
        assert!(refused.contains(value), "{refused}");
    }
    record_outcome(&path, &reviewed(LANDED, "LAND"), 3).unwrap();
}
