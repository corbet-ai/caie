//! The journal is shared by writers in different processes: appends and reads go through
//! `<journal>.lock`.

use std::fs::{File, OpenOptions};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use caie::{VerdictEvent, append_verdict, load_verdicts};

fn hold_exclusive(lock: &std::path::Path) -> File {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(lock)
        .unwrap();
    file.lock().unwrap();
    file
}

#[test]
fn append_waits_for_the_lock_holder() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("events.jsonl");
    let held = hold_exclusive(&dir.path().join("events.jsonl.lock"));

    let (done, finished) = mpsc::channel();
    let path = journal.clone();
    let writer = thread::spawn(move || {
        let event = VerdictEvent::new("o-1", "LAND", "rev-a", 1).unwrap();
        append_verdict(&path, &event).unwrap();
        done.send(()).unwrap();
    });

    assert!(finished.recv_timeout(Duration::from_millis(300)).is_err());
    assert!(
        !journal.exists(),
        "nothing is written while another holds the lock"
    );
    drop(held);
    finished.recv_timeout(Duration::from_secs(10)).unwrap();
    writer.join().unwrap();
    assert_eq!(load_verdicts(&journal).unwrap().len(), 1);
}

#[test]
fn load_waits_for_the_lock_holder() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("events.jsonl");
    let event = VerdictEvent::new("o-1", "LAND", "rev-a", 1).unwrap();
    append_verdict(&journal, &event).unwrap();
    let held = hold_exclusive(&dir.path().join("events.jsonl.lock"));

    let (done, finished) = mpsc::channel();
    let reader = thread::spawn(move || done.send(load_verdicts(&journal).unwrap().len()));

    assert!(finished.recv_timeout(Duration::from_millis(300)).is_err());
    drop(held);
    assert_eq!(finished.recv_timeout(Duration::from_secs(10)).unwrap(), 1);
    reader.join().unwrap().unwrap();
}

#[test]
fn append_after_a_torn_line_keeps_the_new_record_whole() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("events.jsonl");
    std::fs::write(&journal, "{\"order_id\":\"o-0\",\"verd").unwrap();
    let event = VerdictEvent::new("o-1", "FIX", "rev-a", 2).unwrap();
    append_verdict(&journal, &event).unwrap();

    let text = std::fs::read_to_string(&journal).unwrap();
    let last: VerdictEvent = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!(last, event);
    let torn = load_verdicts(&journal).unwrap_err().to_string();
    assert!(torn.contains("events.jsonl:1"), "{torn}");
}
