use super::Action;
use crate::{Editor, I18n, Project, Snapshot, held::Request};
use pixel_outputs::Panel;
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Menu {
    pub status: Option<&'static str>,
    pub manual: bool,
    pub timed: bool,
    pub can_manual: bool,
    pub can_timed: bool,
    pub can_stop: bool,
    pub can_blank: bool,
    pub can_resume: bool,
    pub blanked: bool,
    pub scenes: Vec<Entry>,
    pub playlists: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
    pub id: String,
    pub label: String,
    pub active: bool,
    pub enabled: bool,
}

impl Menu {
    fn switch_blocker(
        s: &Snapshot,
        manual: bool,
        dialog: bool,
        busy: bool,
    ) -> Option<&'static str> {
        if dialog {
            Some("tray-dialog")
        } else if busy {
            Some("tray-busy")
        } else if s.blanked {
            Some("tray-blanked")
        } else if s.paused || s.suspension_requested {
            Some("tray-paused")
        } else if s.schedule_pending != 0 || (s.playing && !manual && s.duration_ms == 0) {
            Some("tray-interrupt")
        } else {
            None
        }
    }

    pub(super) fn show_label(&self, lang: &I18n) -> String {
        let show = lang.t("tray-show");
        match self.status {
            Some(key) => format!("{show} — {}", lang.t(key)),
            None => show,
        }
    }

    pub(super) fn target_label(lang: &I18n, label: String, empty: bool) -> String {
        if empty {
            format!("{label} ({})", lang.t("tray-empty"))
        } else {
            label
        }
    }

    pub(super) fn new(e: &Editor) -> Self {
        let s = &e.snapshot;
        let manual = e.held.active();
        let dialog = e.pending.is_some() || e.profiles.editing() || e.devices.setup_open();
        let busy = e.busy() || e.closing;
        let ready = !busy && !dialog;
        let status = Self::switch_blocker(s, manual, dialog, busy);
        let switch = status.is_none();
        let playing = s.playing && !e.connecting();
        let mut menu = Self {
            status,
            manual,
            timed: playing && !manual && !s.schedule_standalone && s.duration_ms != 0,
            can_manual: switch && !e.doc.scenes.is_empty(),
            can_timed: switch
                && ((playing && !e.held.standalone()) || !e.doc.playlist().items.is_empty()),
            can_stop: !e.closing && !e.devices.setup_open() && (s.playing || e.connecting()),
            can_blank: ready && playing && !s.blanked,
            can_resume: ready && e.resumable(),
            blanked: s.blanked,
            ..Default::default()
        };
        let list = if menu.timed {
            e.running.playlist_name(&e.doc)
        } else {
            None
        };
        menu.targets(&e.doc, e.held.scene_id(), list, switch, &e.lang);
        menu
    }

    fn targets(
        &mut self,
        doc: &Project,
        scene: Option<&str>,
        list: Option<&str>,
        enabled: bool,
        lang: &I18n,
    ) {
        let mut counts = HashMap::new();
        for item in doc.scenes.values() {
            *counts.entry(&item.name).or_insert(0) += 1;
        }
        self.scenes = doc
            .scene_ids()
            .into_iter()
            .map(|id| {
                let name = &doc.scenes[id].name;
                let label = if name.trim().is_empty() {
                    id.to_owned()
                } else if counts[name] > 1 {
                    format!("{name} ({id})")
                } else {
                    name.clone()
                };
                Entry {
                    id: id.into(),
                    label: label.replace(char::is_control, " "),
                    active: scene == Some(id),
                    enabled,
                }
            })
            .collect();
        self.playlists = doc
            .playlists
            .iter()
            .map(|(name, playlist)| Entry {
                id: name.clone(),
                label: Self::target_label(
                    lang,
                    name.replace(char::is_control, " "),
                    playlist.items.is_empty(),
                ),
                active: list == Some(name),
                enabled: enabled && !playlist.items.is_empty(),
            })
            .collect();
    }

    fn allows(&self, action: &Action) -> bool {
        match action {
            Action::Stop => self.can_stop,
            Action::Blank => self.can_blank,
            Action::Resume => self.can_resume,
            Action::Manual => self.can_manual,
            Action::Timed => self.can_timed,
            Action::Scene(id) => self.scenes.iter().any(|e| e.enabled && e.id == *id),
            Action::Playlist(id) => self.playlists.iter().any(|e| e.enabled && e.id == *id),
            Action::Show | Action::Quit => false,
        }
    }
}

pub(crate) struct Stopped {
    playback: u64,
    panels: Option<Vec<Panel>>,
    target: Target,
    staged: bool,
}

enum Target {
    Scene(Request),
    Playlist { name: String, temporary: bool },
    Rotation,
}

impl Stopped {
    fn capture(e: &Editor) -> Option<Self> {
        let s = &e.snapshot;
        if !s.playing || e.connecting() || e.held.drawing() {
            return None;
        }
        let target = if let Some(request) = e.held.request() {
            Target::Scene(request.clone())
        } else if s.schedule_standalone || s.duration_ms == 0 {
            return None;
        } else if e.running.rotation {
            Target::Rotation
        } else {
            Target::Playlist {
                name: e.running.playlist_name(&e.doc)?.to_owned(),
                temporary: e.running.temporary,
            }
        };
        Some(Self {
            playback: s.playback_id,
            staged: e.settings.defaults.studio_mode,
            panels: e.devices.live.then(|| e.doc.panels.clone()),
            target,
        })
    }

    fn valid(&self, e: &Editor) -> bool {
        self.playback == e.snapshot.playback_id
            && self
                .panels
                .as_ref()
                .is_none_or(|saved| *saved == e.doc.panels && e.has_display())
            && match &self.target {
                Target::Scene(r) => r.id.as_ref().is_none_or(|id| e.doc.scenes.contains_key(id)),
                Target::Playlist { name, .. } => e.running.playlist_name(&e.doc) == Some(name),
                Target::Rotation => !e.doc.schedule.base.is_empty(),
            }
    }
}

impl Editor {
    pub(crate) fn stop_playback(&mut self) {
        self.devices.recovery.clear();
        self.stopped = Stopped::capture(self);
        self.scheduler.stop_waiting();
        self.stream.cancel_pending_output();
        if self.connecting() {
            self.devices.cancel();
        }
        self.player.stop();
    }

    pub(crate) fn blank_display(&mut self) {
        self.scheduler.stop_waiting();
        self.stream.cancel_pending_output();
        self.player.blank();
    }

    pub(crate) fn resumable(&self) -> bool {
        if self.snapshot.playing {
            self.snapshot.blanked || self.snapshot.paused
        } else {
            self.stopped.as_ref().is_some_and(|stop| stop.valid(self))
        }
    }

    pub(crate) fn resume_output(&mut self) {
        if self.snapshot.playing {
            self.player.resume();
        } else if let Some(stop) = self.stopped.take().filter(|s| s.valid(self)) {
            let staged = stop.staged || self.settings.defaults.studio_mode;
            match stop.target {
                Target::Scene(request) if staged => {
                    self.present_resolved(request, stop.panels.is_some())
                }
                Target::Playlist { .. } | Target::Rotation if staged => {
                    let rotation = self.running.rotation;
                    if let Some(project) = self.running.captured_program().cloned() {
                        if stop.panels.is_some() {
                            self.play_project(project, !rotation);
                        } else if self.preview_program(project) {
                            self.running.rotation = rotation;
                        }
                    }
                }
                Target::Scene(mut request) => {
                    if let Some(id) = &request.id {
                        request.scene = self.doc.scenes[id].clone();
                    }
                    self.present_on(request, stop.panels.is_some());
                }
                Target::Playlist { name, temporary } => {
                    self.tray_playlist(name, stop.panels.is_some(), temporary)
                }
                Target::Rotation => {
                    self.start_rotation_on(stop.panels.is_some());
                }
            }
        }
    }

    fn tray_playlist(&mut self, name: String, display: bool, temporary: bool) {
        if !temporary && name == self.doc.selected {
            if display {
                self.request_playlist();
            } else {
                self.start(false);
            }
            return;
        }
        let mut project = self.doc.clone();
        project.selected = name;
        if display {
            self.play_temporary(project);
        } else {
            self.preview_program(project);
        }
    }

    pub(crate) fn follow_program(&mut self, target: pixel_timeline::Target) {
        let display = if self.snapshot.playing {
            self.devices.live
        } else {
            self.has_display()
        };
        match target {
            pixel_timeline::Target::Scene(id) => {
                if Menu::new(self).allows(&Action::Scene(id.clone())) {
                    let request = Request {
                        scene: self.doc.scenes[&id].clone(),
                        id: Some(id),
                    };
                    self.insights.remote("obs-title", "deck-scene");
                    self.present_on(request, display);
                }
            }
            pixel_timeline::Target::Playlist(name) => {
                let action = Action::Playlist(name.clone());
                if !Menu::new(self).allows(&action) {
                    return;
                }
                let mut project = self.doc.clone();
                project.selected = name;
                if let Err(error) = project.sequence().and_then(|seq| {
                    let mut checked = std::collections::HashSet::new();
                    for clip in seq.items() {
                        if checked.insert(&clip.scene_id) {
                            project.prepare(&self.registry, &clip.scene_id)?;
                        }
                    }
                    Ok(())
                }) {
                    self.message = format!("{error:#}");
                    return;
                }
                self.insights.remote("obs-title", "deck-playlist");
                if display {
                    self.play_temporary(project);
                } else {
                    self.preview_program(project);
                }
            }
        }
    }

    pub(super) fn shortcut_action(&mut self, control: crate::hotkeys::Control) {
        use crate::hotkeys::Control;
        let action = match control {
            Control::Show => return,
            Control::Previous | Control::Next => {
                if Menu::new(self).can_manual
                    && !self.held.drawing()
                    && self.step_scene(control == Control::Next)
                {
                    self.insights.remote("hotkeys-title", control.label());
                }
                return;
            }
            Control::Manual => Action::Manual,
            Control::Timed => Action::Timed,
            Control::Stop => Action::Stop,
            Control::Blank => Action::Blank,
            Control::Resume => Action::Resume,
        };
        self.tray_action(action, "hotkeys-title");
    }

    pub(super) fn tray_action(&mut self, action: Action, source: &'static str) {
        if matches!(action, Action::Show | Action::Quit) || !Menu::new(self).allows(&action) {
            return;
        }
        let label = match &action {
            Action::Stop => "stop",
            Action::Blank => "tray-blank",
            Action::Resume => "resume",
            Action::Manual => "scene-mode",
            Action::Timed => "playlist-mode",
            Action::Scene(_) => "deck-scene",
            Action::Playlist(_) => "deck-playlist",
            Action::Show | Action::Quit => return,
        };
        self.insights.remote(source, label);
        match action {
            Action::Stop => self.stop_playback(),
            Action::Blank => self.blank_display(),
            Action::Resume => self.resume_output(),
            Action::Manual if !self.held.active() => {
                self.show_scenes();
                self.show_selected();
            }
            Action::Timed if self.held.active() => self.return_to_playlist(),
            Action::Timed if !self.snapshot.playing => {
                self.tray_playlist(self.doc.selected.clone(), self.has_display(), false)
            }
            Action::Scene(id) => {
                self.select_library(id);
                self.show_selected();
            }
            Action::Playlist(name) => {
                let display = if self.snapshot.playing {
                    self.devices.live
                } else {
                    self.has_display()
                };
                self.tray_playlist(name, display, true);
            }
            _ => {}
        }
    }
}

#[test]
fn temporary_switch_blockers_clear_without_rebuilding_the_project() {
    let mut snapshot = Snapshot {
        playing: true,
        ..Default::default()
    };
    let blocker = |s: &Snapshot| Menu::switch_blocker(s, false, false, false);
    assert_eq!(blocker(&snapshot), Some("tray-interrupt"));
    assert_eq!(Menu::switch_blocker(&snapshot, true, false, false), None);
    snapshot.duration_ms = 2000;
    assert_eq!(blocker(&snapshot), None);
    snapshot.schedule_pending = 1;
    assert_eq!(blocker(&snapshot), Some("tray-interrupt"));
    snapshot.schedule_pending = 0;
    snapshot.suspension_requested = true;
    assert_eq!(blocker(&snapshot), Some("tray-paused"));
    snapshot.suspension_requested = false;
    snapshot.paused = true;
    assert_eq!(blocker(&snapshot), Some("tray-paused"));
    snapshot.blanked = true;
    assert_eq!(blocker(&snapshot), Some("tray-blanked"));
    assert_eq!(
        Menu::switch_blocker(&snapshot, false, false, true),
        Some("tray-busy")
    );
    assert_eq!(
        Menu::switch_blocker(&snapshot, false, true, true),
        Some("tray-dialog")
    );
    snapshot.blanked = false;
    snapshot.paused = false;
    assert_eq!(blocker(&snapshot), None);
}

#[test]
fn temporary_cue_is_not_a_saved_playlist_even_with_the_same_name() {
    use crate::preview::Timeline;
    let mut doc = Project::default();
    for name in ["Rain", "Clouds"] {
        doc.add_scene(
            pixel_core::Scene {
                name: name.into(),
                layers: vec![],
            },
            2000,
        );
    }
    let mut single = doc.clone();
    single.playlist_mut().items.pop();
    assert_eq!(Timeline::new(&single).playlist_name(&doc), None);
    let run = Timeline::new(&doc);
    doc.playlists.insert("Other".into(), Default::default());
    doc.selected = "Other".into();
    assert_eq!(run.playlist_name(&doc), Some("Main"));
    doc.playlists.remove("Main");
    assert_eq!(run.playlist_name(&doc), None);
}

#[test]
fn menu_preserves_scene_order_and_checks_the_running_playlist() {
    let mut doc = Project::default();
    let scene = pixel_core::Scene {
        name: "A & B\t".into(),
        layers: vec![],
    };
    let first = doc.add_scene(scene.clone(), 1000);
    let second = doc.insert_scene(scene);
    doc.scene_order = vec![second.clone(), first.clone()];
    doc.playlists.insert("Other".into(), doc.playlist().clone());
    doc.playlists.insert("Empty".into(), Default::default());
    let mut menu = Menu::default();
    let lang = I18n::new(crate::i18n::Language::English);
    menu.targets(&doc, Some(&second), Some("Other"), true, &lang);
    assert_eq!(menu.scenes[0].id, second);
    assert!(menu.scenes[0].active);
    assert_ne!(menu.scenes[0].label, menu.scenes[1].label);
    assert!(!menu.scenes[0].label.contains('\t'));
    assert!(menu.allows(&Action::Scene(first)));
    assert!(!menu.allows(&Action::Scene("deleted".into())));
    assert!(menu.allows(&Action::Playlist("Other".into())));
    assert!(!menu.allows(&Action::Playlist("Empty".into())));
    assert_eq!(
        menu.playlists
            .iter()
            .find(|row| row.id == "Empty")
            .unwrap()
            .label,
        "Empty (Empty)"
    );
    assert_eq!(
        menu.playlists.iter().find(|row| row.active).unwrap().id,
        "Other"
    );
    menu.targets(&doc, None, None, false, &lang);
    assert!(!menu.allows(&Action::Scene(second)));
    assert!(!menu.allows(&Action::Playlist("Other".into())));
}
