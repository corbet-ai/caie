//! The schemas, the examples and the reader say the same thing.

use std::path::{Path, PathBuf};

use caie::{
    Event, OutcomeEvent, VerdictEvent, append_verdict, load_events, load_outcomes, load_verdicts,
    record_outcome,
};
use serde_json::Value;

fn file(relative: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::read_to_string(path).unwrap()
}

fn schema(name: &str) -> jsonschema::Validator {
    let schema: Value = serde_json::from_str(&file(&format!("schemas/{name}"))).unwrap();
    jsonschema::validator_for(&schema).unwrap()
}

fn journal(dir: &Path, line: &str) -> PathBuf {
    let path = dir.join("events.jsonl");
    std::fs::write(&path, format!("{}\n", line.trim())).unwrap();
    path
}

#[test]
fn valid_verdicts_pass_schema_and_reader_unchanged() {
    let schema = schema("verdict-event.schema.json");
    for (name, bound) in [
        ("examples/verdict-event.valid.json", true),
        ("examples/verdict-event.unbound.valid.json", false),
        ("examples/verdict-event.outside-job.valid.json", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let text = file(name);
        let example: Value = serde_json::from_str(&text).unwrap();
        assert!(schema.is_valid(&example), "{name}");
        let read = load_verdicts(&journal(dir.path(), &text)).unwrap();
        assert_eq!(serde_json::to_value(&read[0]).unwrap(), example, "{name}");
        assert_eq!(read[0].is_bound(), bound, "{name}");
    }
}

#[test]
fn a_half_bound_verdict_is_refused_when_new_and_unbound_when_old() {
    let dir = tempfile::tempdir().unwrap();
    let text = file("examples/verdict-event.invalid.json");
    let example: Value = serde_json::from_str(&text).unwrap();
    assert!(!schema("verdict-event.schema.json").is_valid(&example));
    let new: VerdictEvent = serde_json::from_str(&text).unwrap();
    assert!(append_verdict(&dir.path().join("new.jsonl"), &new).is_err());
    let old = load_verdicts(&journal(dir.path(), &text)).unwrap();
    assert!(!old[0].is_bound());
}

#[test]
fn another_spelling_of_by_fails_schema_and_writer_and_stays_readable() {
    let dir = tempfile::tempdir().unwrap();
    let text = file("examples/verdict-event.by.invalid.json");
    let example: Value = serde_json::from_str(&text).unwrap();
    assert!(!schema("verdict-event.schema.json").is_valid(&example));
    let new: VerdictEvent = serde_json::from_str(&text).unwrap();
    assert!(append_verdict(&dir.path().join("new.jsonl"), &new).is_err());
    let old = load_verdicts(&journal(dir.path(), &text)).unwrap();
    assert_eq!(old[0].by, "reviewer-a");
}

#[test]
fn a_job_verdict_without_its_slice_fails_schema_and_writer() {
    let dir = tempfile::tempdir().unwrap();
    let text = file("examples/verdict-event.no-slice.invalid.json");
    let example: Value = serde_json::from_str(&text).unwrap();
    assert!(!schema("verdict-event.schema.json").is_valid(&example));
    let new: VerdictEvent = serde_json::from_str(&text).unwrap();
    assert!(append_verdict(&dir.path().join("new.jsonl"), &new).is_err());
}

#[test]
fn the_schemas_refuse_a_request_id_with_outer_space() {
    for (schema_name, example) in [
        (
            "verdict-event.schema.json",
            "examples/verdict-event.valid.json",
        ),
        (
            "outcome-event.schema.json",
            "examples/outcome-event.valid.json",
        ),
    ] {
        let schema = schema(schema_name);
        for request in [" req-100", "req-100 "] {
            let mut value: Value = serde_json::from_str(&file(example)).unwrap();
            value["request_id"] = request.into();
            assert!(!schema.is_valid(&value), "{schema_name} {request:?}");
        }
    }
}

#[test]
fn valid_outcomes_pass_schema_and_reader_unchanged() {
    let schema = schema("outcome-event.schema.json");
    for name in [
        "examples/outcome-event.valid.json",
        "examples/outcome-event.never-landed.valid.json",
        "examples/outcome-event.disagreement.valid.json",
        "examples/outcome-event.given-up.valid.json",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let text = file(name);
        let example: Value = serde_json::from_str(&text).unwrap();
        assert!(schema.is_valid(&example), "{name}");
        let read = load_outcomes(&journal(dir.path(), &text)).unwrap();
        assert_eq!(serde_json::to_value(&read[0]).unwrap(), example, "{name}");
    }
}

#[test]
fn recording_the_example_report_gives_the_example_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let report = file("examples/outcome-report.valid.json");
    assert!(schema("outcome-event.schema.json").is_valid(&serde_json::from_str(&report).unwrap()));
    record_outcome(
        &path,
        &OutcomeEvent::from_report(&report).unwrap(),
        1797883300,
    )
    .unwrap();
    let line: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let expected: Value = serde_json::from_str(&file("examples/outcome-event.valid.json")).unwrap();
    assert_eq!(line, expected);
}

#[test]
fn invalid_outcomes_fail_schema_and_reader() {
    let schema = schema("outcome-event.schema.json");
    for name in [
        "examples/outcome-event.invalid.json",
        "examples/outcome-event.landed-fix.invalid.json",
        "examples/outcome-event.landed-red.invalid.json",
        "examples/outcome-event.landed-open.invalid.json",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let text = file(name);
        let example: Value = serde_json::from_str(&text).unwrap();
        assert!(!schema.is_valid(&example), "{name}");
        let read = load_events(&journal(dir.path(), &text)).unwrap();
        assert!(matches!(&read[..], [Event::Broken(_)]), "{name}: {read:?}");
    }
}

#[test]
fn verdict_schema_forbids_event_field() {
    let schema = schema("verdict-event.schema.json");
    let valid: Value = serde_json::from_str(&file("examples/verdict-event.valid.json")).unwrap();
    for bad in [Value::from("verdict"), Value::Null] {
        let mut value = valid.clone();
        value["event"] = bad;
        assert!(!schema.is_valid(&value), "{value}");
    }
    let mut kept = valid;
    kept["note"] = "kept".into();
    assert!(schema.is_valid(&kept));
}
