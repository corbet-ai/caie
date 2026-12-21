//! Verdicts bound to the commits they reviewed, beside older records that are not.

use caie::{VerdictEvent, append_verdict, load_bound_verdicts, load_verdicts};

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
