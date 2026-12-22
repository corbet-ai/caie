//! An unterminated last line: cut when it was never finished, kept when it is a whole record,
//! an error when it is whole and refused.

use std::path::{Path, PathBuf};

use caie::{
    Event, OutcomeEvent, VerdictEvent, append_verdict, load_events, load_verdicts, record_outcome,
};

const GOOD: &str = "{\"order_id\":\"o-0\",\"verdict\":\"LAND\",\"ts\":1}\n";

fn journal(dir: &Path, bytes: &[u8]) -> PathBuf {
    let path = dir.join("events.jsonl");
    std::fs::write(&path, bytes).unwrap();
    path
}

fn next() -> VerdictEvent {
    VerdictEvent {
        order_id: Some("o-2".into()),
        slice_id: Some("sl-2".into()),
        request_id: Some("r-2".into()),
        ..VerdictEvent::new("FIX", "rev-a@git.example.org", 2).unwrap()
    }
}

fn outcome() -> OutcomeEvent {
    OutcomeEvent::from_report(r#"{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"r-1","not_landed_reason":"x"}"#)
        .unwrap()
}

fn orders(path: &Path) -> Vec<String> {
    load_verdicts(path)
        .unwrap()
        .into_iter()
        .filter_map(|verdict| verdict.order_id)
        .collect()
}

#[test]
fn an_unfinished_line_is_skipped_by_readers_and_cut_by_the_next_writer() {
    let cut_inside_a_character = [br#"{"order_id":"o-1","by":""#.as_slice(), &[0xc3]].concat();
    for tail in [
        br#"{"order_id":"o-1","verd"#.as_slice(),
        cut_inside_a_character.as_slice(),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let bytes = [GOOD.as_bytes(), tail].concat();
        let path = journal(dir.path(), &bytes);

        assert_eq!(orders(&path), ["o-0"]);
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "a reader wrote");

        append_verdict(&path, &next()).unwrap();
        assert_eq!(orders(&path), ["o-0", "o-2"]);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with(GOOD) && text.lines().count() == 2,
            "{text:?}"
        );
        let aside = std::fs::read(dir.path().join("events.jsonl.torn")).unwrap();
        assert_eq!(aside, [tail, b"\n"].concat(), "the cut bytes are kept");
    }
}

#[test]
fn a_blank_unterminated_line_is_completed_not_set_aside() {
    let dir = tempfile::tempdir().unwrap();
    let path = journal(dir.path(), [GOOD, "   "].concat().as_bytes());
    assert_eq!(orders(&path), ["o-0"]);
    append_verdict(&path, &next()).unwrap();
    assert_eq!(orders(&path), ["o-0", "o-2"]);
    assert!(!dir.path().join("events.jsonl.torn").exists());
}

#[test]
fn an_outcome_is_recorded_after_an_unfinished_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = journal(dir.path(), br#"{"order_id":"o-1","verd"#);
    record_outcome(&path, &outcome(), 3).unwrap();
    assert_eq!(load_events(&path).unwrap().len(), 1);
}

#[test]
fn a_whole_record_without_its_newline_is_kept_and_completed() {
    let dir = tempfile::tempdir().unwrap();
    let path = journal(dir.path(), GOOD.trim_end().as_bytes());
    assert_eq!(orders(&path), ["o-0"]);
    append_verdict(&path, &next()).unwrap();
    assert_eq!(orders(&path), ["o-0", "o-2"]);
    assert!(std::fs::read_to_string(&path).unwrap().starts_with(GOOD));
}

#[test]
fn a_whole_line_that_is_refused_is_never_cut() {
    for tail in [
        r#"{"event":"rumour"}"#,
        r#"{"event":"outcome","version":2,"request_id":"r","not_landed_reason":"x"}"#,
        r#"{"order_id":"o-1","verdict":"MAYBE","ts":1}"#,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let bytes = [GOOD, tail].concat();
        let path = journal(dir.path(), bytes.as_bytes());
        let read = load_events(&path).unwrap();
        assert!(
            matches!(&read[1], Event::Broken(b) if b.line == 2),
            "{tail}"
        );

        append_verdict(&path, &next()).unwrap();
        record_outcome(&path, &outcome(), 3).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(&(bytes + "\n")), "{text:?}");
        assert!(!dir.path().join("events.jsonl.torn").exists(), "{tail}");
    }
}

#[test]
fn a_broken_line_that_ends_in_a_newline_is_named_not_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = [GOOD, "{\"order_id\":\n"].concat();
    let path = journal(dir.path(), bytes.as_bytes());
    let read = load_events(&path).unwrap();
    assert!(
        matches!(&read[1], Event::Broken(b) if b.line == 2),
        "{read:?}"
    );
    assert_eq!(read.len(), 2);
}
