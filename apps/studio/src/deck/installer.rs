use crate::I18n;
use eframe::egui::{Button, Ui};
use std::{io, path::Path, thread::JoinHandle, time::Duration};
use tempfile::TempDir;

#[cfg(bundled_stream_deck)]
const PACKAGE: Option<&[u8]> = Some(include_bytes!(env!("FAY_STREAM_DECK_PLUGIN")));
#[cfg(not(bundled_stream_deck))]
const PACKAGE: Option<&[u8]> = None;

#[derive(Default)]
pub(super) struct Installer {
    pending: Option<JoinHandle<io::Result<TempDir>>>,
    opened: Option<TempDir>,
    failed: bool,
}

impl Installer {
    pub fn ui(&mut self, ui: &mut Ui, lang: &I18n) {
        if !cfg!(any(windows, target_os = "macos")) {
            ui.weak(lang.t("deck-install-platform"));
            return;
        }
        let Some(package) = PACKAGE else {
            ui.weak(lang.t("deck-install-separate"));
            return;
        };
        if self.pending.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(worker) = self.pending.take()
        {
            match worker.join() {
                Ok(Ok(dir)) => self.opened = Some(dir),
                _ => self.failed = true,
            }
        }
        if ui
            .add_enabled(self.pending.is_none(), Button::new(lang.t("deck-install")))
            .clicked()
        {
            self.pending = std::thread::Builder::new()
                .name("stream-deck-installer".into())
                .spawn(move || launch(package, open_package))
                .ok();
            self.failed = self.pending.is_none();
        }
        if self.pending.is_some() {
            ui.spinner();
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        } else if self.failed {
            ui.colored_label(ui.visuals().error_fg_color, lang.t("deck-install-error"));
        } else {
            ui.weak(lang.t(if self.opened.is_some() {
                "deck-install-confirm"
            } else {
                "deck-install-hint"
            }));
        }
    }
}

fn launch(bytes: &[u8], open: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<TempDir> {
    use std::io::Write;
    let dir = tempfile::Builder::new()
        .prefix("fay-stream-deck-")
        .tempdir()?;
    let path = dir
        .path()
        .join("com.zeffuro.fay-pixel-studio.streamDeckPlugin");
    std::fs::File::create_new(&path)?.write_all(bytes)?;
    open(&path)?;
    // Stream Deck may read the file after the OS launcher exits.
    Ok(dir)
}

#[cfg(windows)]
fn open_package(path: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    let root =
        std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("Missing SystemRoot"))?;
    let system = Path::new(&root).join("System32");
    let mut command =
        std::process::Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    command
        .current_dir(system)
        .creation_flags(0x0800_0000)
        .env("FAY_PACKAGE_TO_OPEN", path)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "Start-Process -FilePath $env:FAY_PACKAGE_TO_OPEN -ErrorAction Stop",
        ]);
    run_launcher(command)
}

#[cfg(target_os = "macos")]
fn open_package(path: &Path) -> io::Result<()> {
    let mut command = std::process::Command::new("/usr/bin/open");
    command.arg(path);
    run_launcher(command)
}

#[cfg(any(windows, target_os = "macos"))]
fn run_launcher(mut command: std::process::Command) -> io::Result<()> {
    if command.status()?.success() {
        Ok(())
    } else {
        Err(io::Error::other("Could not open Stream Deck package"))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn open_package(_: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_follows_build_configuration() {
        assert_eq!(
            PACKAGE.is_some(),
            option_env!("FAY_STREAM_DECK_PLUGIN").is_some()
        );
        if let Some(bytes) = PACKAGE {
            assert!(bytes.starts_with(b"PK\x03\x04"));
        }
    }

    #[test]
    fn launcher_gets_a_fresh_file_that_outlives_the_handoff() -> io::Result<()> {
        let mut path = std::path::PathBuf::new();
        let dir = launch(b"one", |file| {
            path = file.into();
            assert_eq!(std::fs::read(file)?, b"one");
            Ok(())
        })?;
        assert!(path.is_file());
        let mut rejected = std::path::PathBuf::new();
        let result = launch(b"two", |file| {
            rejected = file.into();
            Err(io::ErrorKind::PermissionDenied.into())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_ne!(rejected, path);
        assert!(!rejected.exists());
        assert!(path.is_file());
        drop(dir);
        assert!(!path.exists());
        Ok(())
    }
}
