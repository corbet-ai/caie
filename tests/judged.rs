//! What quality gates say: the schema, the examples, the reader and the writer agree.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use caie::{
    Event, JudgedEvent, Judgement, Recorded, counting_judged, judged_in_media, load_events,
    record_judged,
};
use serde_json::{Value, json};

fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(name)
}

fn value(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(example(name)).unwrap()).unwrap()
}

fn schema() -> jsonschema::Validator {
    jsonschema::validator_for(&value("schemas/judged-event.schema.json")).unwrap()
}

fn line(name: &str) -> JudgedEvent {
    JudgedEvent::from_value(value(&format!("examples/judged-event.{name}.json"))).unwrap()
}

fn media() -> Vec<Value> {
    std::fs::read_to_string(example("examples/media-events.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn results(path: &Path) -> Vec<Judgement> {
    counting_judged(&load_events(path).unwrap())
        .iter()
        .map(|judged| judged.result)
        .collect()
}

#[test]
fn valid_examples_pass_schema_and_reader_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let schema = schema();
    for name in ["valid", "passed.valid", "void.valid"] {
        let wanted = value(&format!("examples/judged-event.{name}.json"));
        assert!(schema.is_valid(&wanted), "{name}");
        let path = dir.path().join(name);
        std::fs::write(&path, format!("{wanted}\n")).unwrap();
        let events = load_events(&path).unwrap();
        let [Event::Judged(read)] = &events[..] else {
            panic!("{name}: {events:?}");
        };
        assert_eq!(serde_json::to_value(read).unwrap(), wanted, "{name}");
    }
}

#[test]
fn schema_and_reader_refuse_the_same_lines() {
    let schema = schema();
    for name in [
        "failed-ours",
        "passed-with-reason",
        "no-digest",
        "no-commit",
        "nobody",
    ] {
        let line = value(&format!("examples/judged-event.{name}.invalid.json"));
        assert!(!schema.is_valid(&line), "{name}");
        assert!(JudgedEvent::from_value(line).is_err(), "{name}");
    }
    // The same for small faults in a line that is otherwise right.
    let good = value("examples/judged-event.valid.json");
    type Fault = fn(&mut Value);
    let faults: [(&str, Fault); 11] = [
        ("version", |v| v["version"] = 2.into()),
        ("result", |v| v["result"] = "ok".into()),
        ("void without ours", |v| v["result"] = "void".into()),
        ("cause", |v| v["reasons"][0]["cause"] = "luck".into()),
        ("judge", |v| v["judge"] = "model".into()),
        ("half a judge", |v| v["judge"] = json!({"model": "m"})),
        ("check result", |v| v["checks"][0]["result"] = "void".into()),
        ("bare hash", |v| {
            v["piece"]["digest"] = "a".repeat(64).into()
        }),
        ("empty place", |v| v["piece"]["place"] = "".into()),
        ("spaced request", |v| v["request_id"] = " r".into()),
        ("short commit", |v| v["gate"]["commit"] = "2222222".into()),
    ];
    for (what, fault) in faults {
        let mut line = good.clone();
        fault(&mut line);
        assert!(!schema.is_valid(&line), "schema: {what}");
        assert!(JudgedEvent::from_value(line).is_err(), "reader: {what}");
    }
}

#[test]
fn unknown_fields_are_kept_and_never_stand_for_known_ones() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let mut wanted = value("examples/judged-event.valid.json");
    wanted["seconds"] = json!(1.5);
    wanted["checks"][0]["measured"] = "2.1:1".into();
    assert!(schema().is_valid(&wanted));
    let judged = JudgedEvent::from_value(wanted.clone()).unwrap();
    record_judged(&path, std::slice::from_ref(&judged), 1).unwrap();
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(written, wanted);
    for spoil in [
        (|j| j.extra.insert("result".into(), "passed".into())) as fn(&mut JudgedEvent) -> _,
        |j| j.checks[0].extra.insert("result".into(), "passed".into()),
        |j| j.piece.extra.insert("type".into(), "other".into()),
    ] {
        let mut judged = judged.clone();
        spoil(&mut judged);
        assert!(record_judged(&path, &[judged], 1).is_err());
    }
}

#[test]
fn the_last_line_about_a_piece_counts_and_a_repeat_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let failed = line("valid");
    let mut passed = JudgedEvent {
        result: Judgement::Passed,
        reasons: Vec::new(),
        ts: None,
        ..failed.clone()
    };
    let write = |lines: &[JudgedEvent]| record_judged(&path, lines, 77).unwrap();
    assert_eq!(write(std::slice::from_ref(&failed)), [Recorded::Appended]);
    // Another time of day is no other verdict.
    let later = JudgedEvent {
        ts: Some(5),
        ..failed.clone()
    };
    assert_eq!(write(&[later]), [Recorded::AlreadyRecorded]);
    assert_eq!(results(&path), [Judgement::Failed]);
    // The gate was wrong and says so; then it takes that back. Each time the last word counts.
    assert_eq!(write(&[passed.clone()]), [Recorded::Appended]);
    assert_eq!(results(&path), [Judgement::Passed]);
    let Some(Event::Judged(stamped)) = load_events(&path).unwrap().pop() else {
        panic!("no judged line");
    };
    assert_eq!(stamped.ts, Some(77));
    let taken_back = JudgedEvent {
        ts: Some(99),
        ..failed.clone()
    };
    assert_eq!(write(&[taken_back]), [Recorded::Appended]);
    assert_eq!(results(&path), [Judgement::Failed]);
    // Another target, another gate and another piece each stand for themselves.
    passed.target = Some("phone".into());
    let mut gate = passed.clone();
    gate.gate.name = "example-web/other".into();
    let lines = [passed.clone(), gate, line("passed.valid"), passed];
    assert_eq!(
        write(&lines),
        [
            Recorded::Appended,
            Recorded::Appended,
            Recorded::Appended,
            Recorded::AlreadyRecorded
        ]
    );
    assert_eq!(results(&path).len(), 4);
}

/// A gate keeps a journal of its own and hands all of it over whenever something is new.
#[test]
fn a_journal_handed_over_again_adds_nothing_and_an_old_part_of_it_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let at = |ts, result: Judgement, like: &str| JudgedEvent {
        ts: Some(ts),
        result,
        ..line(like)
    };
    let failed = at(1, Judgement::Failed, "valid");
    let mut passed = at(2, Judgement::Passed, "valid");
    passed.reasons.clear();
    let again = at(3, Judgement::Failed, "valid");
    let journal = [failed, passed.clone(), again];
    assert_eq!(
        record_judged(&path, &journal, 9).unwrap(),
        [Recorded::Appended; 3]
    );
    let known = [Recorded::AlreadyRecorded; 3];
    assert_eq!(record_judged(&path, &journal, 9).unwrap(), known);
    assert_eq!(record_judged(&path, &journal[..2], 9).unwrap(), known[..2]);
    assert_eq!(results(&path), [Judgement::Failed]);
    // Without a time it may be new, and then it is the last word.
    passed.ts = None;
    assert_eq!(
        record_judged(&path, &[passed], 9).unwrap(),
        [Recorded::Appended]
    );
    assert_eq!(results(&path), [Judgement::Passed]);
}

#[test]
fn one_bad_line_keeps_the_whole_report_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let mut bad = line("valid");
    bad.reasons.clear();
    assert!(record_judged(&path, &[line("passed.valid"), bad], 1).is_err());
    assert!(load_events(&path).unwrap().is_empty());
}

#[test]
fn media_events_are_read_as_they_are() {
    let mut events = media();
    // Delivered at least once: the same event again is the same round.
    events.push(events[1].clone());
    let lines: Vec<JudgedEvent> = judged_in_media(&events)
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    let schema = schema();
    for line in &lines {
        assert!(schema.is_valid(&serde_json::to_value(line).unwrap()));
        assert_eq!(line.gate.name, "/cgs/g");
        assert_eq!(
            (&*line.piece.place, &*line.piece.kind),
            ("cgs", "graphic.card/birthday")
        );
        assert_eq!(line.extra["order_id"], "order-1");
    }
    let [failed, passed] = &lines[..] else {
        panic!("{lines:?}");
    };
    assert_eq!(failed.result, Judgement::Failed);
    assert_eq!(failed.reasons[0].code, "text_wrong");
    assert_eq!(failed.request_id.as_deref(), Some("call.1"));
    // Nobody kept the bytes of a round that was turned down.
    assert_eq!(
        (&failed.piece.digest, failed.piece.id.as_deref()),
        (&None, Some("round-1"))
    );
    assert_eq!(passed.result, Judgement::Passed);
    assert_eq!(
        passed.piece.digest,
        Some(format!("sha256:{}", "d".repeat(64)))
    );
    assert_eq!(passed.ts, Some(1_799_053_203));

    // Only our own fault: the line says nothing about the maker.
    let mut events = media();
    events[1]["data"]["reasons"][0]["cause"] = "ours".into();
    // A round made by code asked nobody.
    events[1]["data"]["request"] = "round-1".into();
    let lines = judged_in_media(&events);
    let void = lines[0].as_ref().unwrap();
    assert_eq!((void.result, &void.request_id), (Judgement::Void, &None));

    // Without the event that accepted the order nobody knows what kind of piece it was.
    let lines = judged_in_media(&media()[1..]);
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(Result::is_err));
}

fn caie(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_caie"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn the_command_takes_reports_and_outboxes_and_names_what_it_leaves_out() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("events.jsonl");
    let journal = journal.to_str().unwrap();
    let record = |from: &Path| {
        let out = caie(&[
            "judged",
            "--events",
            journal,
            "--from",
            from.to_str().unwrap(),
        ]);
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    let report = example("examples/judged-event.valid.json");
    assert_eq!(
        record(&report).1,
        "judged: 1 recorded, 0 already recorded\n"
    );
    assert_eq!(
        record(&report).1,
        "judged: 0 recorded, 1 already recorded\n"
    );
    // An outbox holds one file per event, and things that are none.
    let outbox = dir.path().join("outbox");
    std::fs::create_dir(&outbox).unwrap();
    for (at, event) in media().iter().enumerate() {
        std::fs::write(outbox.join(format!("{at}.json")), event.to_string()).unwrap();
    }
    std::fs::write(outbox.join("notes.txt"), "not JSON").unwrap();
    assert_eq!(
        record(&outbox).1,
        "judged: 2 recorded, 0 already recorded\n"
    );
    assert_eq!(
        record(&outbox).1,
        "judged: 0 recorded, 2 already recorded\n"
    );
    // What is right is recorded, what is not is named, and the exit status says so.
    let mixed = dir.path().join("mixed.json");
    std::fs::write(
        &mixed,
        json!([
            value("examples/judged-event.passed.valid.json"),
            value("examples/judged-event.no-digest.invalid.json")
        ])
        .to_string(),
    )
    .unwrap();
    let (code, said, why) = record(&mixed);
    assert_eq!(
        (code, &*said),
        (1, "judged: 1 recorded, 0 already recorded\n")
    );
    assert!(
        why.contains("not recorded: piece digest is missing"),
        "{why}"
    );
    // Reports of the factory may stand among the lines. One that takes a landing back is named,
    // and keeps nothing else out.
    let landed = json!({"version": 1, "order_id": "o", "slice_id": "s", "request_id": "r-9",
        "landed_commit": "a".repeat(40)});
    let taken_back = json!({"version": 1, "order_id": "o", "slice_id": "s", "request_id": "r-9",
        "event": "outcome", "not_landed_reason": "red"});
    let gave_up = json!({"version": 1, "order_id": "o", "slice_id": "s", "request_id": "r-10",
        "not_landed_reason": "red"});
    std::fs::write(
        &mixed,
        json!([
            value("examples/judged-event.valid.json"),
            landed,
            taken_back,
            gave_up
        ])
        .to_string(),
    )
    .unwrap();
    let (code, said, why) = record(&mixed);
    assert_eq!(
        (code, &*said),
        (1, "judged: 2 recorded, 1 already recorded\n")
    );
    assert!(
        why.contains("a recorded landing is never taken back"),
        "{why}"
    );

    let out = caie(&["list", "--events", journal]);
    let listed = String::from_utf8(out.stdout).unwrap();
    let first: Vec<&str> = listed.lines().next().unwrap().split('\t').collect();
    assert_eq!(first[0], "judged");
    assert_eq!(
        first[2..4],
        ["example-web/pagegate", "example-web/pagegate:page/landing"]
    );
    assert_eq!(first[5..], ["0f8a.1", "failed", "contrast (model)"]);
    assert_eq!(listed.lines().count(), 6);
}
