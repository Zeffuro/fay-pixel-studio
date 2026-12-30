use super::State;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Cursor, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use zip::{ZipWriter, write::SimpleFileOptions};

const CURRENT: &str = "events.jsonl";
const PREVIOUS: &str = "previous.jsonl";
const LIMIT: u64 = 256 * 1024;
const LINE_LIMIT: usize = 16 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    unix_ms: i64,
    version: [u32; 3],
    state: State,
}

impl Record {
    fn new(state: &State) -> Self {
        Self {
            unix_ms: chrono::Utc::now().timestamp_millis(),
            version: [
                env!("CARGO_PKG_VERSION_MAJOR").parse().unwrap(),
                env!("CARGO_PKG_VERSION_MINOR").parse().unwrap(),
                env!("CARGO_PKG_VERSION_PATCH").parse().unwrap(),
            ],
            state: state.clone(),
        }
    }

    fn line(&self) -> Result<Vec<u8>> {
        ensure!(self.state.valid());
        let mut line = serde_json::to_vec(self)?;
        line.push(b'\n');
        ensure!(line.len() <= LINE_LIMIT);
        Ok(line)
    }
}

enum Job {
    Append(Record),
    Export(PathBuf, Record, bool, Sender<bool>),
}

#[derive(Default)]
pub(super) struct Writer {
    tx: Option<SyncSender<Job>>,
    worker: Option<JoinHandle<()>>,
    dropped: bool,
}

impl Writer {
    pub(super) fn start() -> Self {
        if cfg!(test) {
            return Self::default();
        }
        let root = crate::startup::dirs()
            .ok()
            .map(|dirs| dirs.data_local_dir().join("diagnostics"));
        Self::spawn(root)
    }

    pub(super) fn spawn(root: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::sync_channel(32);
        let worker = thread::Builder::new()
            .name("diagnostics".into())
            .spawn(move || {
                let mut complete = true;
                for job in rx {
                    match job {
                        Job::Append(record) => {
                            complete &= root
                                .as_deref()
                                .is_some_and(|dir| append(dir, &record).is_ok());
                        }
                        Job::Export(path, current, dropped, reply) => {
                            let saved =
                                export(root.as_deref(), &path, &current, complete && !dropped)
                                    .is_ok();
                            let _ = reply.send(saved);
                        }
                    }
                }
            })
            .ok();
        Self {
            tx: Some(tx),
            worker,
            dropped: false,
        }
    }

    pub(super) fn record(&mut self, state: &State) {
        if let Some(tx) = &self.tx {
            self.dropped |= tx.try_send(Job::Append(Record::new(state))).is_err();
        }
    }

    pub(super) fn export(&self, path: PathBuf, state: &State, reply: Sender<bool>) {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(Job::Export(path, Record::new(state), self.dropped, reply));
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn file_len(path: &Path) -> Result<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(meta.is_file());
            Ok(Some(meta.len()))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn writer_lock(root: &Path) -> Result<File> {
    let guard = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(root.join("writer.lock"))?;
    guard.try_lock()?;
    Ok(guard)
}

fn append(root: &Path, record: &Record) -> Result<()> {
    let line = record.line()?;
    fs::create_dir_all(root)?;
    let _guard = writer_lock(root)?;
    let current = root.join(CURRENT);
    let previous = root.join(PREVIOUS);
    if file_len(&previous)?.unwrap_or(0) > LIMIT {
        fs::remove_file(&previous)?;
    }
    let size = file_len(&current)?.unwrap_or(0);
    if size > LIMIT {
        fs::remove_file(&current)?;
    } else if size + line.len() as u64 > LIMIT {
        fs::rename(&current, &previous)?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(current)?
        .write_all(&line)?;
    Ok(())
}

fn read_log(path: &Path, out: &mut Vec<u8>) -> Result<bool> {
    let Some(size) = file_len(path)? else {
        return Ok(true);
    };
    ensure!(size <= LIMIT);
    let mut bytes = Vec::new();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT);
    let mut complete = true;
    for line in bytes.split_inclusive(|&byte| byte == b'\n') {
        if line.len() <= LINE_LIMIT
            && line.ends_with(b"\n")
            && let Ok(record) = serde_json::from_slice::<Record>(line)
            && let Ok(safe) = record.line()
            && safe == line
        {
            out.extend(safe);
        } else {
            complete = false;
        }
    }
    Ok(complete)
}

fn export(root: Option<&Path>, path: &Path, current: &Record, mut complete: bool) -> Result<()> {
    ensure!(
        path.extension()
            .is_none_or(|ext| ext.eq_ignore_ascii_case("zip"))
    );
    let mut events = Vec::new();
    if let Some(root) = root
        && let Ok(_guard) = writer_lock(root)
    {
        for name in [PREVIOUS, CURRENT] {
            complete &= read_log(&root.join(name), &mut events).unwrap_or(false);
        }
    } else {
        complete = false;
    }
    let summary = serde_json::json!({
        "schema": 1,
        "version": env!("CARGO_PKG_VERSION"),
        "platform": std::env::consts::OS,
        "architecture": std::env::consts::ARCH,
        "log_complete": complete,
        "current": current,
    });
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("diagnostics.json", options)?;
    serde_json::to_writer_pretty(&mut zip, &summary)?;
    zip.start_file(CURRENT, options)?;
    zip.write_all(&events)?;
    pixel_show::atomic_write(path, &zip.finish()?.into_inner())
}

#[cfg(test)]
mod tests;
