use eframe::egui;
use pixel_stream::accounts::obs;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
};
use zeroize::Zeroizing;

type Password = Zeroizing<String>;
static REVISION: AtomicU64 = AtomicU64::new(0);

pub(super) enum Request {
    Save(Password),
    Forget,
    Connect,
}

enum Change {
    Login(egui::Context, Password),
    Saved,
    Removed,
}

struct Job {
    port: u16,
    request: Request,
    reply: mpsc::Sender<Option<Change>>,
    ctx: egui::Context,
}

#[derive(Default)]
pub(super) struct Vault {
    marker: Option<(u16, u64, bool)>,
    pending: Option<mpsc::Receiver<Option<Change>>>,
    pub connecting: bool,
    pub failed: bool,
}

fn marker(port: u16) -> Option<PathBuf> {
    Some(
        crate::startup::dirs()
            .ok()?
            .config_dir()
            .join(format!("obs-{port}-login")),
    )
}

fn save(path: &Path, write: impl FnOnce() -> bool) -> Option<Change> {
    fs::create_dir_all(path.parent()?).ok()?;
    let existing = path.try_exists().ok()?;
    if existing && !path.is_file() {
        return None;
    }
    if !existing {
        pixel_show::atomic_write(path, b"1").ok()?;
    }
    if !write() {
        if !existing {
            let _ = fs::remove_file(path);
        }
        return None;
    }
    Some(Change::Saved)
}

fn forget(path: &Path, remove: impl FnOnce() -> bool) -> Option<Change> {
    if !remove() {
        return None;
    }
    if path.try_exists().ok()? {
        fs::remove_file(path).ok()?;
    }
    Some(Change::Removed)
}

fn run(request: Request, port: u16, ctx: &egui::Context) -> Option<Change> {
    let path = marker(port)?;
    match request {
        Request::Save(password) => save(&path, || obs::save(port, &password)),
        Request::Forget => forget(&path, || obs::forget(port)),
        Request::Connect => {
            let password = Zeroizing::new(obs::load(port)?);
            (!password.is_empty()).then_some(Change::Login(ctx.clone(), password))
        }
    }
}

fn submit(job: Job) -> bool {
    // Keep saves and removals ordered even across profile switches.
    static QUEUE: OnceLock<Option<mpsc::Sender<Job>>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        thread::Builder::new()
            .name("OBS credentials".into())
            .spawn(move || {
                for job in rx {
                    let result = run(job.request, job.port, &job.ctx);
                    REVISION.fetch_add(1, Ordering::Release);
                    let _ = job.reply.send(result);
                    job.ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
            })
            .ok()?;
        Some(tx)
    });
    queue.as_ref().is_some_and(|queue| queue.send(job).is_ok())
}

impl Vault {
    pub fn saved(&mut self, port: u16) -> bool {
        let revision = REVISION.load(Ordering::Acquire);
        if let Some((cached, seen, saved)) = self.marker
            && cached == port
            && seen == revision
        {
            return saved;
        }
        let saved = marker(port).is_some_and(|p| p.is_file());
        self.marker = Some((port, revision, saved));
        saved
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn start(&mut self, port: u16, ctx: &egui::Context, request: Request) {
        let (reply, result) = mpsc::channel();
        let connecting = matches!(request, Request::Connect);
        self.failed = !submit(Job {
            port,
            request,
            reply,
            ctx: ctx.clone(),
        });
        self.pending = (!self.failed).then_some(result);
        self.connecting = !self.failed && connecting;
    }

    pub fn cancel_login(&mut self) {
        if self.connecting {
            self.pending = None;
            self.connecting = false;
        }
    }

    pub fn poll(&mut self) -> Option<(egui::Context, Password)> {
        let result = match self.pending.as_ref()?.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            result => result.ok().flatten(),
        };
        self.pending = None;
        self.connecting = false;
        self.marker = None;
        self.failed = result.is_none();
        if let Some(Change::Login(ctx, password)) = result {
            Some((ctx, password))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_keychain_lookup_cannot_start_a_late_connection() {
        let (reply, result) = mpsc::channel();
        let mut vault = Vault {
            pending: Some(result),
            connecting: true,
            ..Default::default()
        };
        vault.cancel_login();
        let late = Change::Login(egui::Context::default(), Password::new("mock".into()));
        assert!(reply.send(Some(late)).is_err());
        assert!(vault.poll().is_none());
        assert!(!vault.busy());
    }

    #[test]
    fn marker_never_contains_credentials_and_survives_failed_replacement_or_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("obs");
        assert!(save(&path, || false).is_none());
        assert!(!path.exists());
        assert!(save(&path, || true).is_some());
        assert!(save(&path, || false).is_none());
        assert!(forget(&path, || false).is_none());
        assert_eq!(fs::read(&path).unwrap(), b"1");
        assert!(forget(&path, || true).is_some());
        assert!(!path.exists());
    }
}
