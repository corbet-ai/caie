//! The schemas, the examples and the reader say the same thing.

use std::path::{Path, PathBuf};

use caie::load_verdicts;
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
fn invalid_verdict_fails_schema_and_reader() {
    let dir = tempfile::tempdir().unwrap();
    let text = file("examples/verdict-event.invalid.json");
    let example: Value = serde_json::from_str(&text).unwrap();
    assert!(!schema("verdict-event.schema.json").is_valid(&example));
    assert!(load_verdicts(&journal(dir.path(), &text)).is_err());
}
