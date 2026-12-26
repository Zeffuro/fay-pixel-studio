use crate::I18n;
use eframe::egui::{ComboBox, Context, Ui, ViewportId};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash, Serialize, Deserialize)]
pub(crate) enum Control {
    Show,
    Previous,
    Next,
    Manual,
    Timed,
    Stop,
    Blank,
    Resume,
}

impl Control {
    const ALL: [Self; 8] = [
        Self::Show,
        Self::Previous,
        Self::Next,
        Self::Manual,
        Self::Timed,
        Self::Stop,
        Self::Blank,
        Self::Resume,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Show => "tray-show",
            Self::Previous => "deck-previous-scene",
            Self::Next => "deck-next-scene",
            Self::Manual => "scene-mode",
            Self::Timed => "playlist-mode",
            Self::Stop => "tray-stop",
            Self::Blank => "tray-blank",
            Self::Resume => "tray-resume",
        }
    }
}

const MODIFIERS: [&str; 3] = ["Ctrl+Alt", "Alt+Shift", "Ctrl+Alt+Shift"];
const KEYS: &[&str] = &[
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "0", "1", "2", "3", "4",
    "5", "6", "7", "8", "9", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N",
    "O", "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
];

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
struct Binding {
    modifiers: String,
    key: String,
}

impl Default for Binding {
    fn default() -> Self {
        Self {
            modifiers: MODIFIERS[0].into(),
            key: String::new(),
        }
    }
}

impl Binding {
    fn hotkey(&self) -> Option<HotKey> {
        if !MODIFIERS.contains(&self.modifiers.as_str()) || !KEYS.contains(&self.key.as_str()) {
            return None;
        }
        format!("{}+{}", self.modifiers, self.key).parse().ok()
    }

    fn picker(&mut self, ui: &mut Ui, lang: &I18n) {
        ComboBox::from_id_salt("modifiers")
            .width(135.)
            .selected_text(&self.modifiers)
            .show_ui(ui, |ui| {
                for modifier in MODIFIERS {
                    ui.selectable_value(&mut self.modifiers, modifier.into(), modifier);
                }
            });
        ComboBox::from_id_salt("key")
            .width(64.)
            .selected_text(if self.key.is_empty() {
                "—"
            } else {
                &self.key
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.key, String::new(), lang.t("hotkeys-none"));
                for &key in KEYS {
                    ui.selectable_value(&mut self.key, key.into(), key);
                }
            });
        if !self.key.is_empty() && ui.small_button(lang.t("settings-clear")).clicked() {
            *self = Self::default();
        }
    }
}

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    enabled: bool,
    bindings: BTreeMap<Control, Binding>,
}

#[derive(Default)]
struct Registrations {
    active: Vec<(HotKey, Control)>,
    errors: BTreeMap<Control, &'static str>,
}

impl Registrations {
    fn apply(options: &Options, mut register: impl FnMut(HotKey) -> bool) -> Self {
        let mut result = Self::default();
        if !options.enabled {
            return result;
        }
        for (&control, binding) in &options.bindings {
            if binding.key.is_empty() {
                continue;
            }
            if options
                .bindings
                .iter()
                .any(|(&other, value)| other != control && value == binding)
            {
                result.errors.insert(control, "hotkeys-conflict");
            } else if let Some(key) = binding.hotkey().filter(|key| register(*key)) {
                result.active.push((key, control));
            } else {
                result.errors.insert(control, "hotkeys-failed");
            }
        }
        result
    }
}

struct Inbox {
    ctx: Context,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    active: Vec<(HotKey, Control)>,
    pending: Presses,
}

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Presses {
    pub show: bool,
    pub command: Option<Control>,
}

impl Inbox {
    fn receive(&self, event: GlobalHotKeyEvent) {
        if event.state != HotKeyState::Pressed {
            return;
        }
        let mut state = self.state.lock().unwrap();
        let Some(&(_, control)) = state.active.iter().find(|(key, _)| key.id() == event.id) else {
            return;
        };
        if control == Control::Show {
            state.pending.show = true;
        } else {
            state.pending.command = Some(control);
        }
        drop(state);
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }
}

#[derive(Default)]
pub struct Shortcuts {
    inbox: Option<Arc<Inbox>>,
    manager: Option<GlobalHotKeyManager>,
    errors: BTreeMap<Control, &'static str>,
}

fn supported() -> bool {
    cfg!(any(windows, target_os = "macos"))
        || (cfg!(target_os = "linux")
            && std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty())
            && std::env::var_os("WAYLAND_DISPLAY").is_none()
            && std::env::var("XDG_SESSION_TYPE").as_deref() != Ok("wayland"))
}

impl Shortcuts {
    pub fn start(&mut self, ctx: &Context, options: &Options) {
        if !supported() {
            return;
        }
        let inbox = Arc::new(Inbox {
            ctx: ctx.clone(),
            state: Mutex::default(),
        });
        let weak = Arc::downgrade(&inbox);
        GlobalHotKeyEvent::set_event_handler(Some(move |event| {
            if let Some(inbox) = weak.upgrade() {
                inbox.receive(event);
            }
        }));
        self.inbox = Some(inbox);
        self.configure(options);
    }

    fn configure(&mut self, options: &Options) {
        self.unregister();
        let Some(inbox) = &self.inbox else { return };
        if !options.enabled || options.bindings.values().all(|b| b.key.is_empty()) {
            self.manager = None;
            return;
        }
        if self.manager.is_none() {
            self.manager = GlobalHotKeyManager::new().ok();
        }
        let registrations = Registrations::apply(options, |key| {
            self.manager
                .as_ref()
                .is_some_and(|m| m.register(key).is_ok())
        });
        if registrations.active.is_empty() {
            self.manager = None;
        }
        self.errors = registrations.errors;
        inbox.state.lock().unwrap().active = registrations.active;
    }

    fn unregister(&mut self) {
        self.errors.clear();
        let Some(inbox) = &self.inbox else { return };
        let old = std::mem::take(&mut *inbox.state.lock().unwrap());
        if let Some(manager) = &self.manager {
            let mut failed = false;
            for (key, _) in old.active {
                failed |= manager.unregister(key).is_err();
            }
            if failed {
                self.manager = None;
            }
        }
    }

    pub fn stop(&mut self) {
        self.unregister();
        self.manager = None;
        self.inbox = None;
    }

    pub fn take(&self) -> Presses {
        let Some(inbox) = &self.inbox else {
            return Presses::default();
        };
        std::mem::take(&mut inbox.state.lock().unwrap().pending)
    }

    pub fn ui(&mut self, ui: &mut Ui, lang: &I18n, options: &mut Options) -> bool {
        if self.inbox.is_none() {
            ui.strong(lang.t("hotkeys-title"));
            ui.weak(lang.t(if supported() {
                "hotkeys-owner"
            } else {
                "hotkeys-platform"
            }));
            return false;
        }
        let mut changed = ui
            .checkbox(&mut options.enabled, lang.t("hotkeys-title"))
            .changed();
        ui.weak(lang.t("hotkeys-hint"));
        let mut retry = false;
        if options.enabled || !options.bindings.is_empty() {
            for control in Control::ALL {
                let previous = options.bindings.get(&control).cloned().unwrap_or_default();
                let mut binding = previous.clone();
                ui.push_id(control, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_sized(
                            [144., 24.],
                            eframe::egui::Label::new(lang.t(control.label())).wrap(),
                        );
                        binding.picker(ui, lang);
                    });
                    if let Some(error) = self.errors.get(&control) {
                        ui.colored_label(ui.visuals().error_fg_color, lang.t(error));
                    }
                });
                if binding != previous {
                    if binding == Binding::default() {
                        options.bindings.remove(&control);
                    } else {
                        options.bindings.insert(control, binding);
                    }
                    changed = true;
                }
            }
            if !self.errors.is_empty() {
                retry = ui.button(lang.t("updates-retry")).clicked();
            }
        }
        if changed || retry {
            self.configure(options);
            ui.ctx().request_repaint();
        }
        changed
    }
}

impl Drop for Shortcuts {
    fn drop(&mut self) {
        self.stop();
    }
}
