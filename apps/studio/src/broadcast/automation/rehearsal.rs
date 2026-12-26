use super::{I18n, Link, Phase, Project, State, Ui, View, label, valid};
use eframe::egui;
use pixel_timeline::Target;

impl State {
    fn mode(&mut self, generation: u64, follow: bool, rehearsal: bool) {
        if !follow
            || rehearsal
            || (self.view.generation == generation && self.view.phase == Phase::Connected)
        {
            self.pending = None;
            self.view.follow = follow && !rehearsal;
            self.view.rehearsal = rehearsal;
        }
    }
}

pub(super) fn controls(ui: &mut Ui, lang: &I18n, doc: &Project, link: &Link, view: &mut View) {
    let before = (view.follow, view.rehearsal);
    let mut mode = before;
    ui.horizontal_wrapped(|ui| {
        for (value, key) in [
            ((false, false), "settings-off"),
            ((false, true), "obs-rehearse"),
            ((true, false), "obs-follow"),
        ] {
            crate::theme::tab_value(ui, &mut mode, value, lang.t(key));
        }
    });
    if mode != before {
        link.state
            .lock()
            .unwrap()
            .mode(view.generation, mode.0, mode.1);
    }
    if !mode.1 {
        ui.weak(lang.t(if mode.0 {
            "obs-direct-output"
        } else {
            "obs-follow-hint"
        }));
        return;
    }
    ui.weak(lang.t("obs-rehearse-hint"));
    let id = ui
        .id()
        .with(("simulate", view.generation, &view.collection));
    let mut choice = ui
        .data_mut(|d| d.get_temp::<String>(id))
        .filter(|s| view.scenes.contains_key(s));
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width())
        .selected_text(choice.as_deref().unwrap_or(&lang.t("obs-program")))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut choice, None, lang.t("obs-program"));
            for name in view.scenes.keys() {
                ui.selectable_value(&mut choice, Some(name.clone()), name);
            }
        });
    ui.data_mut(|d| {
        if let Some(name) = &choice {
            d.insert_temp(id, name.clone());
        } else {
            d.remove::<String>(id);
        }
    });
    let name = choice.as_deref().unwrap_or(&view.program);
    let target = view.mappings.get(name);
    ui.strong(format!("{name} → {}", label(lang, doc, target)));
    if let Some(target) = target {
        let warn = || lang.t("preflight-target");
        if !valid(doc, target) {
            ui.colored_label(ui.visuals().warn_fg_color, warn());
        } else if let Target::Playlist(key) = target {
            match pixel_timeline::compile(&doc.playlists, key) {
                Ok(seq)
                    if seq
                        .items()
                        .iter()
                        .all(|cue| doc.scenes.contains_key(&cue.scene_id)) =>
                {
                    ui.label(lang.summary(seq.items().len(), seq.duration_ms()));
                }
                _ => {
                    ui.colored_label(ui.visuals().warn_fg_color, warn());
                }
            }
        }
    }
    ui.separator();
}

#[test]
fn rehearsal_cancels_pending_actions_and_never_replays_a_simulated_switch() {
    let mut state = State::default();
    let mut doc = Project::default();
    let id = doc.add_scene(
        pixel_core::Scene {
            name: "One".into(),
            layers: vec![],
        },
        1000,
    );
    let target = Target::Scene(id);
    state.view.phase = Phase::Connected;
    state.view.mappings.insert("Game".into(), target.clone());
    state.mode(0, true, false);
    state.program_changed("Game");
    assert!(state.pending.is_some());
    state.view.generation += 1;
    state.mode(0, false, true);
    assert!(state.view.rehearsal && !state.view.follow);
    assert!(state.pending.is_none());
    state.program_changed("Break");
    state.program_changed("Game");
    assert_eq!(state.view.program, "Game");
    assert!(state.take_target(&doc).is_none());
    state.mode(0, true, false);
    assert!(!state.view.follow);
    state.mode(1, true, false);
    assert!(state.take_target(&doc).is_none());
    state.program_changed("Break");
    state.program_changed("Game");
    assert_eq!(state.take_target(&doc), Some(target));
}
