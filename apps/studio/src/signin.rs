use crate::{i18n::I18n, startup::Launch};
use anyhow::{Context, Result, ensure};
use eframe::egui::Ui;
use std::path::Path;
use windows_registry::{CURRENT_USER, Key};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Fay Pixel Studio";
const FILE_NOT_FOUND: u32 = 0x8007_0002;

fn read(value: windows_registry::Result<String>) -> Result<Option<String>> {
    match value {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.code().0 as u32 == FILE_NOT_FOUND => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn command(exe: &Path, tray: bool) -> Result<String> {
    let path = exe.to_str().context("Invalid executable path")?;
    ensure!(
        exe.is_absolute() && !path.contains(['"', '\0']),
        "Invalid executable path"
    );
    let flag = if tray {
        "--windows-sign-in-tray"
    } else {
        "--windows-sign-in"
    };
    Ok(format!("\"{path}\" {flag}"))
}

#[derive(Default)]
pub(crate) struct Options {
    original: Option<String>,
    enabled: bool,
    tray: bool,
    read_error: Option<String>,
    write_error: Option<String>,
}

impl Options {
    pub fn load() -> Self {
        match read(CURRENT_USER.open(RUN).and_then(|key| key.get_string(NAME)))
            .and_then(|value| Self::from_value(value, &std::env::current_exe()?))
        {
            Ok(options) => options,
            Err(error) => Self {
                read_error: Some(error.to_string()),
                ..Self::default()
            },
        }
    }

    fn from_value(original: Option<String>, exe: &Path) -> Result<Self> {
        let mut options = Self {
            original,
            ..Self::default()
        };
        if let Some(value) = &options.original {
            let recognized = value
                .strip_prefix('"')
                .and_then(|s| s.split_once("\" "))
                .is_some_and(|(path, flag)| {
                    Path::new(path).is_absolute()
                        && !path.contains('"')
                        && Launch::parse(Some(flag.into())).at_sign_in()
                });
            ensure!(recognized, "The startup name is already in use.");
            options.tray = value.eq_ignore_ascii_case(&command(exe, true)?);
            options.enabled = options.tray || value.eq_ignore_ascii_case(&command(exe, false)?);
        }
        Ok(options)
    }

    pub fn save(&self) -> Result<()> {
        self.apply(&std::env::current_exe()?, || CURRENT_USER.create(RUN))
    }

    fn apply(
        &self,
        exe: &Path,
        open: impl FnOnce() -> windows_registry::Result<Key>,
    ) -> Result<()> {
        if self.read_error.is_some() {
            return Ok(());
        }
        let previous = Self::from_value(self.original.clone(), exe)?;
        if (previous.enabled, previous.tray) == (self.enabled, self.tray) {
            return Ok(());
        }
        let next = self.enabled.then(|| command(exe, self.tray)).transpose()?;
        if let Some(value) = &next {
            ensure!(
                value.encode_utf16().count() <= 260,
                "Windows startup command exceeds 260 characters"
            );
        }
        let key = open()?;
        ensure!(
            read(key.get_string(NAME))? == self.original,
            "Startup entry changed. Reopen settings."
        );
        match next {
            Some(value) => key.set_string(NAME, value)?,
            None => key.remove_value(NAME)?,
        }
        Ok(())
    }

    pub fn controls(&mut self, ui: &mut Ui, lang: &I18n, tray_available: bool) -> bool {
        let t = |key| lang.t(key);
        if let Some(error) = &self.read_error {
            ui.weak(format!("{} {error}", t("settings-signin-read")));
            return false;
        }
        let mut changed = ui
            .checkbox(&mut self.enabled, t("settings-signin"))
            .on_hover_text(t("settings-signin-hint"))
            .changed();
        if !self.enabled {
            self.tray = false;
        }
        ui.indent("sign-in", |ui| {
            let response = ui
                .add_enabled_ui(self.enabled && (tray_available || self.tray), |ui| {
                    ui.checkbox(&mut self.tray, t("settings-signin-tray"))
                        .on_hover_text(t("settings-signin-tray-hint"))
                })
                .inner;
            changed |= response.changed();
            if self.enabled && !tray_available {
                ui.weak(t("settings-tray-unavailable"));
            }
        });
        if let Some(error) = &self.write_error {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("{} {error}", t("settings-signin-error")),
            );
        }
        changed
    }

    pub fn settings(&mut self, ui: &mut Ui, lang: &I18n, tray_available: bool) {
        if self.controls(ui, lang, tray_available) {
            let error = self.save().err();
            *self = Self::load();
            self.write_error = error.map(|e| e.to_string());
        }
        ui.weak(lang.t(if self.tray {
            "settings-signin-tray-hint"
        } else {
            "settings-signin-hint"
        }));
    }
}

#[cfg(test)]
mod tests;
