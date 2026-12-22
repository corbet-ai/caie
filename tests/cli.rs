//! The `caie` program, end to end.
#![cfg(feature = "cli")]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

const BASE: &str = "1111111111111111111111111111111111111111";
const TIP: &str = "2222222222222222222222222222222222222222";

fn caie(dir: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_caie"))
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A command that reads no input may be gone already.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().unwrap()
}

fn ok(dir: &Path, args: &[&str], stdin: &str) -> String {
    let output = caie(dir, args, stdin);
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn listed(dir: &Path, extra: &[&str]) -> Vec<Value> {
    let mut args = vec!["list", "--events", "events.jsonl", "--json"];
    args.extend(extra);
    serde_json::from_str(&ok(dir, &args, "")).unwrap()
}

#[test]
fn verdicts_are_written_and_listed_as_bound_or_not() {
    let dir = tempfile::tempdir().unwrap();
    let said = ok(
        dir.path(),
        &[
            "verdict",
            "o-1",
            "LAND",
            "--by",
            "rev-a@git.example.org",
            "--events",
            "events.jsonl",
            "--slice-id",
            "sl-1",
            "--request-id",
            "req-1",
        ],
        "",
    );
    assert!(said.contains("not bound"), "{said}");
    ok(
        dir.path(),
        &[
            "verdict",
            "o-2",
            "FIX",
            "--by",
            "rev-b@git.example.org",
            "--events",
            "events.jsonl",
            "--base",
            BASE,
            "--tip",
            TIP,
            "--maker",
            "maker-b",
            "--session-id",
            "s-1",
            "--request-id",
            "req-2",
            "--slice-id",
            "sl-2",
        ],
        "",
    );

    let rows = listed(dir.path(), &[]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["order_id"], "o-1");
    assert_eq!(rows[0]["bound"], false);
    assert_eq!(rows[1]["bound"], true);
    assert_eq!(rows[1]["tip"], TIP);
    assert_eq!(rows[1]["session_id"], "s-1");
    assert_eq!(rows[1]["slice_id"], "sl-2");
    let bound = listed(dir.path(), &["--bound"]);
    assert_eq!(bound.len(), 1);
    assert_eq!(bound[0]["order_id"], "o-2");

    let table = ok(dir.path(), &["list", "--events", "events.jsonl"], "");
    assert!(
        table
            .lines()
            .next()
            .unwrap()
            .ends_with("not bound to a commit")
    );
    assert!(table.contains(&format!("{BASE}..{TIP}")), "{table}");
}

#[test]
fn a_review_outside_a_job_names_no_order() {
    let dir = tempfile::tempdir().unwrap();
    let args = [
        "LAND",
        "--by",
        "rev-a@git.example.org",
        "--events",
        "events.jsonl",
    ];
    let said = ok(dir.path(), &[&["verdict"][..], &args].concat(), "");
    assert!(said.starts_with("verdict LAND by rev-a"), "{said}");
    let rows = listed(dir.path(), &[]);
    assert!(rows[0].get("order_id").is_none(), "{rows:?}");

    let named = caie(dir.path(), &[&["verdict", "o-1"][..], &args].concat(), "");
    assert_eq!(named.status.code(), Some(1), "{named:?}");
    let said = String::from_utf8_lossy(&named.stderr);
    assert!(said.contains("slice_id and request_id"), "{said}");
}

#[test]
fn outcomes_come_from_a_report() {
    let dir = tempfile::tempdir().unwrap();
    let report = r#"{"version":1,"order_id":"o-1","slice_id":"sl-1","request_id":"req-1","not_landed_reason":"red\tcheck\nsee log"}"#;
    let args = ["outcome", "--events", "events.jsonl"];
    assert!(ok(dir.path(), &args, report).contains("req-1 recorded"));

    std::fs::write(dir.path().join("report.json"), report).unwrap();
    let said = ok(
        dir.path(),
        &[
            "outcome",
            "--events",
            "events.jsonl",
            "--from",
            "report.json",
        ],
        "",
    );
    assert!(said.contains("already recorded"), "{said}");

    let rows = listed(dir.path(), &[]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["event"], "outcome");
    assert!(listed(dir.path(), &["--bound"]).is_empty());
    let table = ok(dir.path(), &["list", "--events", "events.jsonl"], "");
    assert_eq!(table.lines().count(), 1, "{table}");
    assert!(table.contains("never landed: red check see log"), "{table}");
}

#[test]
fn a_disagreement_is_shown_and_another_slice_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let ids = ["--slice-id", "sl-1", "--request-id", "req-1"];
    let verdict = [
        "verdict",
        "o-1",
        "FIX",
        "--by",
        "r@git.example.org",
        "--events",
        "events.jsonl",
    ];
    ok(dir.path(), &[&verdict[..], &ids].concat(), "");
    let report = r#"{"version":1,"order_id":"o-1","slice_id":"sl-9","request_id":"req-1","landed_commit":"3333333333333333333333333333333333333333"}"#;
    let output = caie(dir.path(), &["outcome", "--events", "events.jsonl"], report);
    assert!(output.status.success(), "{output:?}");
    let warning = String::from_utf8_lossy(&output.stderr);
    assert!(warning.contains("another order or slice"), "{warning}");

    assert_eq!(listed(dir.path(), &[])[1]["disagreement"], true);
    let table = ok(dir.path(), &["list", "--events", "events.jsonl"], "");
    assert!(table.trim_end().ends_with("verdicts disagree"), "{table}");
}

#[test]
fn old_and_broken_lines_are_listed_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("events.jsonl"),
        "{\"order_id\":\"o-1\",\"verdict\":\"LAND\",\"ts\":1}\n\
         not json\n\
         {\"event\":\"outcome\",\"version\":1,\"request_id\":\"r\",\"not_landed_reason\":\"x\"}\n",
    )
    .unwrap();
    let table = ok(dir.path(), &["list", "--events", "events.jsonl"], "");
    let kinds: Vec<&str> = table
        .lines()
        .map(|line| line.split('\t').next().unwrap())
        .collect();
    assert_eq!(kinds, ["old-verdict", "broken", "old-outcome"], "{table}");
    assert!(table.contains("line 2"), "{table}");

    let rows = listed(dir.path(), &[]);
    assert_eq!(rows[0]["old_form"], true);
    assert_eq!(rows[1]["broken_line"], 2);
    assert_eq!(rows[2]["old_form"], true);
}

#[test]
fn refusals_write_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let verdict = [
        "verdict",
        "LAND",
        "--by",
        "r@git.example.org",
        "--events",
        "events.jsonl",
    ];
    let mut half = verdict.to_vec();
    half.extend(["--base", BASE, "--tip", TIP]);
    let output = caie(dir.path(), &half, "");
    assert_eq!(output.status.code(), Some(1));
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        said.contains("half-bound") && said.contains("maker"),
        "{said}"
    );

    let mut unknown = verdict;
    unknown[1] = "MAYBE";
    assert_eq!(caie(dir.path(), &unknown, "").status.code(), Some(1));

    let args = ["outcome", "--events", "events.jsonl"];
    let output = caie(dir.path(), &args, r#"{"version":2,"request_id":"req-1"}"#);
    assert_eq!(output.status.code(), Some(1));
    assert!(!dir.path().join("events.jsonl").exists());
}

#[test]
fn an_unfinished_line_is_named_on_standard_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("events.jsonl"),
        r#"{"order_id":"o-0","verd"#,
    )
    .unwrap();

    let listed = caie(dir.path(), &["list", "--events", "events.jsonl"], "");
    assert!(listed.status.success());
    let warning = String::from_utf8_lossy(&listed.stderr);
    assert!(
        warning.contains("unfinished last line ignored"),
        "{warning}"
    );

    let verdict = [
        "verdict",
        "LAND",
        "--by",
        "rev-a@git.example.org",
        "--events",
        "events.jsonl",
    ];
    let written = caie(dir.path(), &verdict, "");
    assert!(written.status.success());
    let warning = String::from_utf8_lossy(&written.stderr);
    assert!(warning.contains("moved to"), "{warning}");
    assert!(warning.contains("events.jsonl.torn"), "{warning}");
}

/// A file size limit of one KiB stands in for a full disk: the new line crosses it, so the
/// write stops half way.
#[test]
fn a_failed_write_leaves_the_journal_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("events.jsonl");
    let old = format!(
        "{{\"order_id\":\"{}\",\"verdict\":\"LAND\",\"ts\":1}}\n",
        "o".repeat(940)
    );
    std::fs::write(&journal, &old).unwrap();

    let output = Command::new("bash")
        .args(["-c", r#"trap "" XFSZ; ulimit -f 1; exec "$0" "$@""#])
        .arg(env!("CARGO_BIN_EXE_caie"))
        .args(["verdict", "LAND", "--by"])
        .arg(format!("{}@git.example.org", "r".repeat(200)))
        .args(["--events", "events.jsonl"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(std::fs::read_to_string(&journal).unwrap(), old);
}
