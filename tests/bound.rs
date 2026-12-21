//! Verdicts bound to the commits they reviewed, beside older records that are not.

use caie::{Recorded, VerdictEvent, append_verdict, load_bound_verdicts, load_verdicts};

const BASE: &str = "1111111111111111111111111111111111111111";
const TIP: &str = "2222222222222222222222222222222222222222";

fn bound(order: &str, verdict: &str, ts: u64) -> VerdictEvent {
    VerdictEvent {
        base: Some(BASE.into()),
        tip: Some(TIP.into()),
        maker: Some("maker-b".into()),
        session_id: Some("session-7".into()),
        request_id: Some("req-1".into()),
        ..VerdictEvent::new(order, verdict, "rev-a", ts).unwrap()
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

#[test]
fn half_bound_and_inexact_commits_are_refused_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let mut cases = Vec::new();
    let mut event = bound("o-1", "LAND", 1);
    event.tip = None;
    cases.push(event);
    let mut event = bound("o-1", "LAND", 1);
    event.base = None;
    cases.push(event);
    for inexact in ["", "2222222", "main", &TIP.replace('2', "A")] {
        let mut event = bound("o-1", "LAND", 1);
        event.tip = Some(inexact.into());
        cases.push(event);
    }
    let mut event = bound("o-1", "LAND", 1);
    event.session_id = Some(String::new());
    cases.push(event);

    for case in cases {
        assert!(append_verdict(&path, &case).is_err(), "{case:?}");
    }
    assert!(!path.exists());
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
fn verdicts_without_a_request_append_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let event = VerdictEvent::new("o-1", "LAND", "rev-a", 1).unwrap();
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
