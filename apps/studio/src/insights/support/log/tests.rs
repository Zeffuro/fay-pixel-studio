use super::*;
use crate::insights::support::{Failure, Panel, PanelInfo, Snapshot, Support, Upload, Writes};
use serde_json::{Value, json};
use std::time::Duration;
use tempfile::tempdir;
use zip::ZipArchive;

fn report(path: &Path) -> (Value, String) {
    let mut zip = ZipArchive::new(File::open(path).unwrap()).unwrap();
    assert_eq!(zip.len(), 2);
    let summary = serde_json::from_reader(zip.by_name("diagnostics.json").unwrap()).unwrap();
    let mut events = String::new();
    zip.by_name(CURRENT)
        .unwrap()
        .read_to_string(&mut events)
        .unwrap();
    (summary, events)
}

#[test]
fn report_uses_only_numeric_panel_details_and_closed_categories() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let path = root.join("fixture-secret.zip");
    let private = "fixture-secret token=1234 C:/Users/anon AA:BB:CC:DD:EE:FF";
    let s = Snapshot {
        scene: private.into(),
        event: Some(private.into()),
        error: Some(format!("No panel acknowledgement (block 2/3): {private}")),
        slot_order: vec![1, 0, 3],
        slots_active: true,
        slot_head: 2,
        index: 2,
        ..Default::default()
    };
    let info = PanelInfo {
        family: 0x83,
        firmware: Some([14, 2, 7, 4]),
        mtu: Some(515),
    };
    let mut writes = Writes {
        png: 244,
        gif: 512,
        stored: 20,
        confirmed: false,
    };
    assert!(!Panel::from((info, writes, false)).confirmed_slots);
    let panel = Panel::from((info, writes, true));
    writes.confirmed = true;
    assert!(Panel::from((info, writes, false)).confirmed_slots);
    let state = State {
        panels: vec![panel],
        planned: vec![1, 0, 3],
        retry_attempt: 2,
        retry_limit: 4,
        ..State::playback(&s)
    };
    let mut writer = Writer::spawn(Some(root.to_owned()));
    writer.record(&state);
    let (tx, rx) = mpsc::channel();
    writer.export(path.clone(), &state, tx);
    assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
    let (summary, log) = report(&path);
    assert_eq!(summary["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(summary["log_complete"], true);
    assert!(!summary.to_string().contains("fixture-secret"));
    assert!(!log.contains("fixture-secret"));
    assert_eq!(log.as_bytes(), fs::read(root.join(CURRENT)).unwrap());
    let entry = serde_json::from_str::<Record>(&log).unwrap();
    assert!(entry.unix_ms > 0);
    assert_eq!(entry.state, state);
    assert_eq!(entry.state.failure, Some(Failure::Acknowledgement));
    assert_eq!(entry.state.active_slot, Some(3));
    let data = &summary["current"]["state"];
    assert_eq!(data["order"], json!([1, 0, 3]));
    assert_eq!(data["retry_attempt"], 2);
    let first = &data["panels"][0];
    assert_eq!(first["family"], 0x83);
    assert_eq!(first["firmware"], json!([14, 2, 7, 4]));
    assert_eq!(first["max_chunk"], 512);
    assert_eq!(first["confirmed_slots"], true);
}

#[test]
fn rejects_injected_fields_raw_errors_and_partial_lines() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let path = root.join("report.zip");
    let rec = Record::new(&State::default());
    let valid = rec.line().unwrap();
    let mut tampered = valid.clone();
    tampered.extend(
        String::from_utf8(valid.clone())
            .unwrap()
            .replace(r#""order":[]"#, r#""order":[97,98,99]"#)
            .as_bytes(),
    );
    for field in ["failure", "account", "panels", "order"] {
        let mut bad = serde_json::to_value(&rec).unwrap();
        bad["state"][field] = json!("sensitive");
        tampered.extend(serde_json::to_vec(&bad).unwrap());
        tampered.push(b'\n');
    }
    tampered.extend(b"raw sensitive text\n{");
    fs::write(root.join(CURRENT), tampered).unwrap();
    fs::write(root.join(PREVIOUS), vec![b'x'; LIMIT as usize + 1]).unwrap();
    export(Some(root), &path, &rec, true).unwrap();
    let (summary, log) = report(&path);
    assert_eq!(summary["log_complete"], false);
    assert_eq!(log.as_bytes(), valid.as_slice());
    assert!(!summary.to_string().contains("sensitive"));
}

#[test]
fn rotates_twice_without_splitting_records_and_reads_oldest_first() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let path = root.join("report.zip");
    let current = root.join(CURRENT);
    let previous = root.join(PREVIOUS);
    let mut rec = Record::new(&State::default());
    let line = rec.line().unwrap();
    let full = line.repeat(LIMIT as usize / line.len());
    fs::write(&current, &full).unwrap();
    append(root, &rec).unwrap();
    assert_eq!(fs::read(&previous).unwrap(), full);
    assert_eq!(fs::read(&current).unwrap(), line);
    rec.unix_ms += 1;
    let second = rec.line().unwrap();
    fs::write(&current, second.repeat(full.len() / second.len())).unwrap();
    rec.unix_ms += 1;
    append(root, &rec).unwrap();
    assert!(file_len(&previous).unwrap().unwrap() <= LIMIT);
    assert!(file_len(&current).unwrap().unwrap() <= LIMIT);
    export(Some(root), &path, &rec, true).unwrap();
    let (summary, log) = report(&path);
    assert_eq!(summary["log_complete"], true);
    assert!(log.as_bytes().starts_with(&second));
    assert!(log.as_bytes().ends_with(&rec.line().unwrap()));
    assert_eq!(log.len(), full.len() + second.len());
}

#[test]
fn repeated_samples_are_coalesced_but_wait_and_failure_are_recorded() {
    let dir = tempdir().unwrap();
    let mut support = Support {
        writer: Some(Writer::spawn(Some(dir.path().to_owned()))),
        ..Default::default()
    };
    for sent in 1..=25 {
        let upload = Some(Upload {
            slot: 7,
            total: 100,
            sent,
            waiting: false,
        });
        support.observe(State {
            upload,
            ..Default::default()
        });
    }
    let mut state = support.last.clone().unwrap();
    state.upload.as_mut().unwrap().waiting = true;
    support.observe(state.clone());
    support.failure("Bluetooth failed: fixture-secret");
    support.observe(state);
    drop(support);
    let log = fs::read_to_string(dir.path().join(CURRENT)).unwrap();
    assert!(!log.contains("fixture-secret"));
    let states = log
        .lines()
        .map(|line| serde_json::from_str::<Record>(line).unwrap().state)
        .collect::<Vec<_>>();
    assert_eq!(states.len(), 4);
    assert_eq!(states[1].upload.unwrap().sent, 25);
    assert!(states[2].upload.unwrap().waiting);
    assert_eq!(states[3].failure, Some(Failure::Connection));
}

#[test]
fn failed_write_still_allows_snapshot_and_failed_export_is_reported() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("not-a-directory");
    fs::write(&root, b"preserve").unwrap();
    let mut writer = Writer::spawn(Some(root.clone()));
    let state = State::default();
    writer.record(&state);
    let path = dir.path().join("report.zip");
    let (tx, rx) = mpsc::channel();
    writer.export(path.clone(), &state, tx.clone());
    assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
    assert_eq!(report(&path).0["log_complete"], false);
    writer.export(root.join("invalid.zip"), &state, tx);
    assert!(!rx.recv_timeout(Duration::from_secs(5)).unwrap());
    assert_eq!(fs::read(&root).unwrap(), b"preserve");
}
