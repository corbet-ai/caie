//! `by` is `<login>@<forge host>` in lower case: checked when written, never when read.

use std::process::Command;

use caie::{Event, VerdictEvent, append_verdict, check_by, load_events};

const REFUSED: [&str; 25] = [
    "[bot]@git.example.org",
    "ada[Bot]@git.example.org",
    "ada[bot][bot]@git.example.org",
    "ada[bot]x@git.example.org",
    "ada@git.example.org[bot]",
    "",
    "ada",
    "ada@",
    "@git.example.org",
    "Ada@git.example.org",
    "ada@Git.example.org",
    " ada@git.example.org",
    "ada@git.example.org ",
    "ada @git.example.org",
    "ada@localhost",
    "ada@git.example.org:3000",
    "ada@git.example.org.",
    "ada@git..example.org",
    "ada@.git.example.org",
    "ada@-git.example.org",
    "ada@git-.example.org",
    "-ada@git.example.org",
    "ada.@git.example.org",
    "ada@bob@git.example.org",
    "ada/bob@git.example.org",
];

const ACCEPTED: [&str; 5] = [
    "renovate[bot]@git.example.org",
    "ada@git.example.org",
    "a@b.c",
    "ada-b_c.d2@forge-1.example.org",
    "9lives@git.example.org",
];

#[test]
fn the_schema_says_what_the_writer_says() {
    let schema = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/schemas/verdict-event.schema.json"
    );
    let schema: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(schema).unwrap()).unwrap();
    let schema = jsonschema::validator_for(&schema).unwrap();
    let line = |by: &str| serde_json::json!({"verdict": "LAND", "by": by, "ts": 1});
    for by in ACCEPTED {
        assert!(schema.is_valid(&line(by)), "{by}");
    }
    for by in REFUSED {
        assert!(!schema.is_valid(&line(by)), "{by}");
    }
}

#[test]
fn only_a_login_at_a_forge_host_is_accepted() {
    for by in ACCEPTED {
        check_by(by).unwrap_or_else(|err| panic!("{by}: {err}"));
    }
    for by in REFUSED {
        let said = check_by(by).expect_err(by).to_string();
        assert!(
            said.contains("<login>@<forge host>") && said.contains("ada@git.example.org"),
            "{said}"
        );
    }
}

#[test]
fn a_writer_refuses_another_spelling_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("events.jsonl");
    for by in ["", "reviewer", "Ada@git.example.org"] {
        assert!(VerdictEvent::new("LAND", by, 1).is_err(), "{by}");
        let mut event = VerdictEvent::new("LAND", "ada@git.example.org", 1).unwrap();
        event.by = by.to_owned();
        let said = append_verdict(&journal, &event).unwrap_err().to_string();
        assert!(said.contains("<login>@<forge host>"), "{said}");
    }
    assert!(!journal.exists());
}

#[test]
fn older_lines_keep_what_they_say() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("events.jsonl");
    std::fs::write(
        &journal,
        "{\"verdict\":\"LAND\",\"by\":\"Reviewer One\",\"ts\":1}\n\
         {\"verdict\":\"FIX\",\"ts\":2}\n",
    )
    .unwrap();
    let new = VerdictEvent::new("LAND", "ada@git.example.org", 3).unwrap();
    append_verdict(&journal, &new).unwrap();

    let by: Vec<String> = load_events(&journal)
        .unwrap()
        .into_iter()
        .map(|event| match event {
            Event::Verdict(verdict) => verdict.by,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(by, ["Reviewer One", "", "ada@git.example.org"]);
}

#[test]
fn the_command_says_the_expected_form() {
    let dir = tempfile::tempdir().unwrap();
    let verdict = |by: &str| {
        Command::new(env!("CARGO_BIN_EXE_caie"))
            .current_dir(dir.path())
            .args(["verdict", "LAND", "--by", by, "--events", "events.jsonl"])
            .output()
            .unwrap()
    };
    let refused = verdict("reviewer");
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains("<login>@<forge host>"), "{said}");
    assert!(!dir.path().join("events.jsonl").exists());
    assert!(verdict("ada@git.example.org").status.success());
}

#[test]
fn a_review_sent_again_is_answered_with_the_name_in_the_journal() {
    let dir = tempfile::tempdir().unwrap();
    let (base, tip) = ("a".repeat(40), "b".repeat(40));
    let verdict = |request: &str, by: &str| {
        Command::new(env!("CARGO_BIN_EXE_caie"))
            .current_dir(dir.path())
            .args(["verdict", "LAND", "--by", by, "--events", "events.jsonl"])
            .args(["--base", &base, "--tip", &tip, "--maker", "m"])
            .args(["--session-id", "s", "--request-id", request])
            .output()
            .unwrap()
    };
    let journal = dir.path().join("events.jsonl");
    assert!(verdict("r1", "ada@git.example.org").status.success());
    let before = std::fs::read_to_string(&journal).unwrap();
    let other = verdict("r1", "bob@git.example.org");
    assert_eq!(other.status.code(), Some(1), "{other:?}");
    let said = String::from_utf8_lossy(&other.stderr);
    assert!(said.contains("recorded by ada@git.example.org"), "{said}");
    assert_eq!(std::fs::read_to_string(&journal).unwrap(), before);

    // A line from before the rule: a repeat is one, and names what the journal holds.
    let old = before.replace("ada@git.example.org", "Reviewer One");
    std::fs::write(&journal, &old).unwrap();
    let again = verdict("r1", "bob@git.example.org");
    assert!(again.status.success(), "{again:?}");
    let said = String::from_utf8_lossy(&again.stdout);
    assert!(said.contains("by Reviewer One ("), "{said}");
    assert!(said.contains("already recorded"), "{said}");
    assert_eq!(std::fs::read_to_string(&journal).unwrap(), old);
}
