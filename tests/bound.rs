//! Verdicts bound to the commits they reviewed, beside older records that are not.

use caie::{
    Event, Recorded, VerdictEvent, append_verdict, load_bound_verdicts, load_events, load_verdicts,
};

const BASE: &str = "1111111111111111111111111111111111111111";
const TIP: &str = "2222222222222222222222222222222222222222";

fn bound(order: &str, verdict: &str, ts: u64) -> VerdictEvent {
    VerdictEvent {
        order_id: Some(order.into()),
        slice_id: Some(format!("{order}-s1")),
        base: Some(BASE.into()),
        tip: Some(TIP.into()),
        maker: Some("maker-b".into()),
        session_id: Some("session-7".into()),
        request_id: Some("req-1".into()),
        ..VerdictEvent::new(verdict, "rev-a@git.example.org", ts).unwrap()
    }
}

#[test]
fn old_records_stay_readable_and_are_left_out_of_bound_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    std::fs::write(
        &path,
        "{\"order_id\":\"o-old\",\"verdict\":\"LAND\",\"by\":\"rev-a\",\"ts\":1}\n",
    )
    .unwrap();
    append_verdict(&path, &bound("o-new", "FIX", 2)).unwrap();

    let all = load_verdicts(&path).unwrap();
    assert_eq!(all.len(), 2);
    assert!(!all[0].is_bound());
    assert_eq!(
        load_bound_verdicts(&path).unwrap(),
        vec![bound("o-new", "FIX", 2)]
    );
}

/// One change per way of not being bound.
fn unbindings() -> Vec<VerdictEvent> {
    let with = |change: fn(&mut VerdictEvent)| {
        let mut event = bound("o-1", "LAND", 1);
        change(&mut event);
        event
    };
    vec![
        with(|e| e.base = None),
        with(|e| e.tip = None),
        with(|e| e.maker = None),
        with(|e| e.session_id = None),
        with(|e| e.request_id = None),
        with(|e| e.tip = e.base.clone()),
        with(|e| e.tip = Some("2222222".into())),
        with(|e| e.tip = Some("main".into())),
        with(|e| e.tip = Some("A".repeat(40))),
        with(|e| e.maker = Some(" ".into())),
        with(|e| e.session_id = Some(String::new())),
        with(|e| e.request_id = Some(" req-1".into())),
        with(|e| e.request_id = Some("req-1 ".into())),
    ]
}

#[test]
fn a_new_verdict_with_only_some_of_the_binding_is_refused_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    for event in unbindings() {
        assert!(!event.is_bound(), "{event:?}");
        assert!(append_verdict(&path, &event).is_err(), "{event:?}");
    }
    assert!(!path.exists());
}

#[test]
fn old_lines_with_only_some_of_the_binding_are_read_as_unbound() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let lines: String = unbindings()
        .iter()
        .map(|event| serde_json::to_string(event).unwrap() + "\n")
        .collect();
    std::fs::write(&path, lines).unwrap();
    assert_eq!(load_verdicts(&path).unwrap().len(), unbindings().len());
    assert!(load_bound_verdicts(&path).unwrap().is_empty());
}

#[test]
fn unknown_fields_are_kept_and_an_unknown_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    std::fs::write(
        &path,
        "{\"order_id\":\"o-1\",\"verdict\":\"LAND\",\"ts\":1,\"bse\":\"x\",\"version\":1}\n",
    )
    .unwrap();
    let read = load_verdicts(&path).unwrap().remove(0);
    assert_eq!(read.extra["bse"], "x");
    let written = serde_json::to_value(&read).unwrap();
    assert_eq!(
        (&written["bse"], &written["version"]),
        (&"x".into(), &1.into())
    );

    std::fs::write(
        &path,
        "{\"order_id\":\"o-1\",\"verdict\":\"LAND\",\"ts\":1,\"version\":2}\n",
    )
    .unwrap();
    assert!(load_verdicts(&path).unwrap().is_empty());
    let read = load_events(&path).unwrap();
    assert!(
        matches!(&read[..], [Event::Broken(b)] if b.reason.contains("version 2")),
        "{read:?}"
    );
}

#[test]
fn sha256_commit_ids_are_exact_too() {
    let mut event = bound("o-1", "LAND", 1);
    event.base = Some("a".repeat(64));
    event.tip = Some("b".repeat(64));
    event.validate().unwrap();
}

#[test]
fn one_review_is_recorded_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let first = append_verdict(&path, &bound("o-1", "LAND", 1)).unwrap();
    let again = append_verdict(&path, &bound("o-1", "LAND", 9)).unwrap();
    assert_eq!(
        (first, again),
        (Recorded::Appended, Recorded::AlreadyRecorded)
    );

    let refused = append_verdict(&path, &bound("o-1", "FIX", 10))
        .unwrap_err()
        .to_string();
    assert!(refused.contains("already recorded as LAND"), "{refused}");
    assert_eq!(load_verdicts(&path).unwrap().len(), 1);

    let mut second_reviewer = bound("o-1", "FIX", 11);
    second_reviewer.session_id = Some("session-8".into());
    assert_eq!(
        append_verdict(&path, &second_reviewer).unwrap(),
        Recorded::Appended
    );
    assert_eq!(load_verdicts(&path).unwrap().len(), 2);
}

#[test]
fn a_request_stays_with_its_order_and_slice() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let mut first = bound("o-1", "LAND", 1);
    first.slice_id = Some("sl-1".into());
    append_verdict(&path, &first).unwrap();

    let mut other_order = first.clone();
    other_order.order_id = Some("o-2".into());
    let mut other_slice = first.clone();
    other_slice.slice_id = Some("sl-2".into());
    for again in [other_order, other_slice] {
        let refused = append_verdict(&path, &again).unwrap_err().to_string();
        assert!(refused.contains("another order or slice"), "{refused}");
    }
    assert_eq!(load_verdicts(&path).unwrap().len(), 1);
}

#[test]
fn verdicts_without_a_request_append_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let event = VerdictEvent::new("LAND", "rev-a@git.example.org", 1).unwrap();
    append_verdict(&path, &event).unwrap();
    append_verdict(&path, &event).unwrap();
    assert_eq!(load_verdicts(&path).unwrap().len(), 2);
}

#[test]
fn writers_racing_on_one_review_record_it_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let writers: Vec<_> = (0..8)
        .map(|now| {
            let path = path.clone();
            std::thread::spawn(move || append_verdict(&path, &bound("o-1", "LAND", now)).unwrap())
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    assert_eq!(load_verdicts(&path).unwrap().len(), 1);
}

#[test]
fn a_job_verdict_names_order_slice_and_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let ids_only = VerdictEvent {
        order_id: Some("o-1".into()),
        slice_id: Some("sl-1".into()),
        request_id: Some("req-1".into()),
        ..VerdictEvent::new("LAND", "rev-a@git.example.org", 1).unwrap()
    };
    let with = |of: &VerdictEvent, change: fn(&mut VerdictEvent)| {
        let mut event = of.clone();
        change(&mut event);
        event
    };
    // A review without slice or request would be missing from the count of its slice.
    for refused in [
        with(&ids_only, |e| e.slice_id = None),
        with(&ids_only, |e| e.request_id = None),
        with(&bound("o-1", "LAND", 1), |e| e.slice_id = None),
        with(&ids_only, |e| e.order_id = None),
        with(&ids_only, |e| e.slice_id = Some(" ".into())),
    ] {
        assert!(append_verdict(&path, &refused).is_err(), "{refused:?}");
    }
    assert!(!path.exists());

    let outside = VerdictEvent::new("FIX", "rev-a@git.example.org", 2).unwrap();
    append_verdict(&path, &outside).unwrap();
    append_verdict(&path, &ids_only).unwrap();
    assert!(!ids_only.is_bound() && !outside.is_bound());
    assert_eq!(load_verdicts(&path).unwrap(), [outside, ids_only]);
}

#[test]
fn a_recorded_review_keeps_its_maker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    append_verdict(&path, &bound("o-1", "LAND", 1)).unwrap();
    let mut other = bound("o-1", "LAND", 2);
    other.maker = Some("maker-c".into());
    let refused = append_verdict(&path, &other).unwrap_err().to_string();
    assert!(refused.contains("another maker"), "{refused}");
    assert_eq!(load_verdicts(&path).unwrap().len(), 1);
}

/// Without a session two reviews of one attempt cannot be told apart, so neither is taken for
/// a repeat of the other.
#[test]
fn unbound_job_verdicts_are_all_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let (one, two) = ("rev-a@git.example.org", "rev-b@git.example.org");
    for (by, verdict) in [(one, "LAND"), (two, "LAND"), (two, "FIX")] {
        let event = VerdictEvent {
            order_id: Some("o-1".into()),
            slice_id: Some("sl-1".into()),
            request_id: Some("req-1".into()),
            ..VerdictEvent::new(verdict, by, 1).unwrap()
        };
        assert_eq!(append_verdict(&path, &event).unwrap(), Recorded::Appended);
    }
    assert_eq!(load_verdicts(&path).unwrap().len(), 3);
}
