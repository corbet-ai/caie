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
        let event = VerdictEvent::new("LAND", "rev-a@git.example.org", 1).unwrap();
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
    let event = VerdictEvent::new("LAND", "rev-a@git.example.org", 1).unwrap();
    append_verdict(&journal, &event).unwrap();
    let held = hold_exclusive(&dir.path().join("events.jsonl.lock"));

    let (done, finished) = mpsc::channel();
    let reader = thread::spawn(move || done.send(load_verdicts(&journal).unwrap().len()));

    assert!(finished.recv_timeout(Duration::from_millis(300)).is_err());
    drop(held);
    assert_eq!(finished.recv_timeout(Duration::from_secs(10)).unwrap(), 1);
    reader.join().unwrap().unwrap();
}

/// Two names of one journal must not get two locks: a writer through the second would cut
/// what a writer through the first is still writing.
#[test]
fn a_symlink_and_its_target_share_one_lock() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("real")).unwrap();
    let link = dir.path().join("events.jsonl");
    std::os::unix::fs::symlink("real/events.jsonl", &link).unwrap();

    let lock = std::fs::File::create(dir.path().join("real/events.jsonl.lock")).unwrap();
    lock.lock().unwrap();
    let event = VerdictEvent::new("LAND", "rev-a@git.example.org", 1).unwrap();
    let writer = std::thread::spawn({
        let link = link.clone();
        move || append_verdict(&link, &event).unwrap()
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!writer.is_finished(), "the writer took another lock");
    drop(lock);
    writer.join().unwrap();
    assert_eq!(load_verdicts(&link).unwrap().len(), 1);
    assert!(!dir.path().join("events.jsonl.lock").exists());
}
