use super::{
    Action, Cue, Dialog, Editor, Playlist, Project, RichText, Target, Ui, composition, egui,
    reorder,
};

struct CueDrag {
    playlist: String,
    from: usize,
    cue: Cue,
}

impl CueDrag {
    fn matches(&self, doc: &Project) -> bool {
        doc.selected == self.playlist && doc.playlist().items.get(self.from) == Some(&self.cue)
    }
}

fn move_or_remove(doc: &mut Project, from: usize, to: Option<usize>) -> anyhow::Result<()> {
    let list = doc.playlist_mut();
    let len = list.items.len();
    anyhow::ensure!(from < len && to.is_none_or(|i| i < len), "Playlist changed");
    let cue = list.items.remove(from);
    if let Some(to) = to {
        list.items.insert(to, cue.clone());
    }
    if let Err(error) = doc.validate() {
        let list = doc.playlist_mut();
        if let Some(to) = to {
            list.items.remove(to);
        }
        list.items.insert(from, cue);
        return Err(error);
    }
    Ok(())
}

fn points_to(cue: &Cue, name: &str) -> bool {
    matches!(&cue.target, Target::Playlist(key) if key == name)
}

fn delete_playlist(doc: &mut Project, name: &str, expected: &Playlist) -> anyhow::Result<()> {
    anyhow::ensure!(
        doc.selected == name && doc.playlists.get(name) == Some(expected),
        "Playlist changed"
    );
    let mut next = doc.clone();
    next.playlists.remove(name);
    let keep = |cue: &Cue| !points_to(cue, name);
    for list in next.playlists.values_mut() {
        list.items.retain(keep);
    }
    next.schedule.base.retain(keep);
    next.schedule.calendar.retain(|event| keep(&event.cue));
    if next.schedule.base.is_empty() && !doc.schedule.base.is_empty() {
        next.schedule.startup = false;
    }
    next.schedule.timed.retain(|row| keep(&row.cue));
    if next.playlists.is_empty() {
        let replacement = if name == "Main" { "Playlist" } else { "Main" };
        next.playlists
            .insert(replacement.into(), Playlist::default());
    }
    next.selected = next.playlists.keys().next().unwrap().clone();
    // A shortened loop can expand to more cues inside a duration-limited parent.
    next.validate()?;
    *doc = next;
    Ok(())
}

impl Editor {
    pub fn playlist_ui(&mut self, ui: &mut Ui) {
        let mut selected = self.doc.selected.clone();
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("show-list")
                .selected_text(&selected)
                .width((ui.available_width() - 104.).max(60.))
                .truncate()
                .show_ui(ui, |ui| {
                    for key in self.doc.playlists.keys() {
                        ui.selectable_value(&mut selected, key.clone(), key);
                    }
                });
            if ui
                .button("+")
                .on_hover_text(self.lang.t("add-list"))
                .clicked()
            {
                self.edit_dialog(Dialog::Playlist(None));
            }
            if Action::Copy.button(ui, 25., !self.connecting(), &self.lang.t("copy-list")) {
                self.duplicate_playlist();
            }
            if Action::Remove.button(ui, 25., !self.connecting(), &self.lang.t("delete-list")) {
                self.edit_dialog(Dialog::DeletePlaylist(
                    self.doc.selected.clone(),
                    self.doc.playlist().clone(),
                ));
            }
        });
        if selected != self.doc.selected {
            self.doc.selected = selected;
            self.select(0);
        }
        ui.horizontal_wrapped(|ui| {
            let list = self.doc.playlist_mut();
            ui.checkbox(&mut list.looped, self.lang.t("repeat"));
            ui.add(
                egui::DragValue::new(&mut list.limit_ms)
                    .range(0..=3600000)
                    .speed(100)
                    .suffix(" ms"),
            )
            .on_hover_text(self.lang.t("limit"));
            if self.doc.playlists.len() > 1 {
                ui.menu_button(self.lang.t("nest"), |ui| {
                    for key in self.doc.playlists.keys().cloned().collect::<Vec<_>>() {
                        if key != self.doc.selected && ui.button(&key).clicked() {
                            self.send_cue(
                                Cue {
                                    target: Target::Playlist(key),
                                    duration_ms: self.settings.defaults.cue_ms,
                                },
                                (self.doc.selected.clone(), false),
                            );
                            ui.close();
                        }
                    }
                });
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.doc.playlist().items.is_empty(),
                    egui::Button::new(self.lang.t("rehearse")),
                )
                .on_hover_text(self.lang.t("rehearse-hint"))
                .clicked()
            {
                self.rehearse(None);
            }
            self.playlist_actions(ui);
        });
        composition::transition(ui, &self.lang, &mut self.doc.playlist_mut().transition);
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("playlist-rows")
            .min_scrolled_height(64.)
            .show(ui, |ui| self.playlist_rows(ui));
    }

    fn playlist_rows(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 2.;
        let mut selection = None;
        let mut context = None;
        let mut preview = None;
        let mut send = None;
        let mut detach = None;
        let mut rows = Vec::with_capacity(self.doc.playlist().items.len());
        for (i, cue) in self.doc.playlist().items.iter().enumerate() {
            let name = match &cue.target {
                Target::Scene(id) => self
                    .doc
                    .scenes
                    .get(id)
                    .filter(|s| !s.name.trim().is_empty())
                    .map_or_else(|| id.clone(), |s| s.name.clone()),
                Target::Playlist(key) => format!("[{}] {key}", self.lang.t("playlist")),
            };
            let held = matches!(&cue.target, Target::Scene(id) if self.held.scene_id() == Some(id.as_str()));
            let text = format!("{:02}    {}", i + 1, name);
            let mut label = RichText::new(text);
            if held
                || (self.snapshot.playing
                    && !self.held.active()
                    && i == self.snapshot.index
                    && self.running.matches_row(&self.doc, i))
            {
                label = label.color(crate::theme::accent(ui))
            }
            let selected = self.library_scene.is_none() && self.cue == i;
            let tag = match &cue.target {
                Target::Scene(id) => self.delivery_tag(id, Some(cue.duration_ms)),
                _ => String::new(),
            };
            let row = crate::scenes::scene_row(
                ui,
                (&self.doc.selected, i),
                selected,
                label,
                held,
                tag,
                egui::Sense::click_and_drag(),
            );
            rows.push(row.rect);
            reorder::drag_source(&row, || CueDrag {
                playlist: self.doc.selected.clone(),
                from: i,
                cue: cue.clone(),
            });
            row.context_menu(|ui| {
                ui.strong(&name);
                if ui.button(self.lang.t("rehearse-cue")).clicked() {
                    preview = Some(i);
                    ui.close();
                }
                if let Some(destination) = self.destination_menu(ui) {
                    send = Some((cue.clone(), destination));
                }
                if ui
                    .button(self.lang.t("copy-unlink"))
                    .on_hover_text(self.lang.t("copy-separate"))
                    .clicked()
                {
                    detach = Some(i);
                    ui.close();
                }
                ui.separator();
                for (key, op) in [("duplicate", Action::Copy), ("remove", Action::Remove)] {
                    if ui.button(self.lang.t(key)).clicked() {
                        context = Some(op);
                        selection = Some(i);
                        ui.close();
                    }
                }
            });
            if row.clicked() {
                selection = Some(i);
            }
            row.on_hover_text(
                self.lang
                    .t(if held { "scene-held" } else { "schedule-edit" }),
            );
        }
        if let Some(drag) = egui::DragAndDrop::payload::<CueDrag>(ui.ctx())
            && drag.matches(&self.doc)
            && let Some(to) = reorder::drop_index(ui, &rows, drag.from)
        {
            self.move_cue(drag.from, Some(to));
            return;
        }
        if let Some(i) = detach {
            self.make_independent(i);
            return;
        }
        if let Some((cue, destination)) = send {
            self.send_cue(cue, destination);
            return;
        }
        if let Some(i) = preview {
            self.rehearse(Some(i));
        }
        if let Some(i) = selection {
            if context.is_none() {
                self.pick_scene(|editor| editor.select(i));
            } else {
                self.select(i);
            }
        }
        let count = self.doc.playlist().items.len();
        if count == 0 {
            ui.weak(self.lang.t("empty"));
        } else if self.library_scene.is_none()
            && self.cue < count
            && let Some(op) = self.order_buttons(ui, self.cue, count).or(context)
        {
            let i = self.cue;
            match op {
                Action::Up => self.move_cue(i, Some(i - 1)),
                Action::Down => self.move_cue(i, Some(i + 1)),
                Action::Copy => self.duplicate_row(i),
                Action::Remove => self.move_cue(i, None),
            }
        }
        ui.separator();
        self.scene_creation(ui, false);
    }

    fn move_cue(&mut self, from: usize, to: Option<usize>) {
        match move_or_remove(&mut self.doc, from, to) {
            Ok(()) => {
                if let Some(to) = to
                    && self.cue == from
                    && self.library_scene.is_none()
                {
                    self.cue = to;
                } else {
                    self.select(to.unwrap_or(from));
                }
                self.message.clear();
            }
            Err(error) => self.message = error.to_string(),
        }
    }

    pub(super) fn nested_playlist_link(&mut self, ui: &mut Ui) {
        if self.library_scene.is_some() {
            return;
        }
        if let Some(Cue {
            target: Target::Playlist(key),
            ..
        }) = self.doc.playlist().items.get(self.cue)
            && ui
                .button(format!("{} ↗ {key}", self.lang.t("playlist-edit")))
                .clicked()
        {
            self.doc.selected = key.clone();
            self.select(0);
            self.focus = Some(crate::Tab::Playlist);
        }
    }

    pub(crate) fn confirm_playlist_deletion(
        &mut self,
        ui: &mut Ui,
        name: &str,
        expected: &Playlist,
    ) -> bool {
        if self.doc.selected != name || self.doc.playlists.get(name) != Some(expected) {
            return true;
        }
        ui.heading(self.lang.t("delete-list-title"));
        ui.strong(name);
        ui.label(self.lang.t("delete-list-scenes"));
        if self.doc.playlists.len() == 1 {
            ui.label(self.lang.t("delete-list-empty"));
        }
        let mut links = self
            .doc
            .playlists
            .iter()
            .filter_map(|(key, list)| {
                let count = list.items.iter().filter(|cue| points_to(cue, name)).count();
                (count > 0).then_some((key, count))
            })
            .peekable();
        if links.peek().is_some() {
            ui.label(self.lang.t("delete-list-links"));
            egui::ScrollArea::vertical()
                .max_height(120.)
                .show(ui, |ui| {
                    for (key, count) in links {
                        ui.strong(format!("{key} × {count}"));
                    }
                });
        }
        let schedule = &self.doc.schedule;
        for (label, count) in [
            (
                "delete-list-base",
                schedule
                    .base
                    .iter()
                    .filter(|cue| points_to(cue, name))
                    .count(),
            ),
            (
                "calendar-title",
                schedule
                    .calendar
                    .iter()
                    .filter(|row| points_to(&row.cue, name))
                    .count(),
            ),
            (
                "delete-list-timed",
                schedule
                    .timed
                    .iter()
                    .filter(|row| points_to(&row.cue, name))
                    .count(),
            ),
        ] {
            if count > 0 {
                ui.strong(format!("{} · {count}", self.lang.t(label)));
            }
        }
        if self.snapshot.playing {
            ui.weak(self.lang.t("scene-delete-playing"));
        }
        ui.separator();
        if !ui
            .add_enabled(
                !self.connecting(),
                egui::Button::new(self.lang.t("delete-list")),
            )
            .clicked()
        {
            return false;
        }
        match delete_playlist(&mut self.doc, name, expected) {
            Ok(()) => {
                self.select(0);
                self.prune_obs_links();
            }
            Err(error) => self.message = error.to_string(),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_show::schedule::Timed;
    use pixel_timeline::Days;

    fn nested(name: &str, duration_ms: u64) -> Cue {
        Cue {
            target: Target::Playlist(name.into()),
            duration_ms,
        }
    }

    #[test]
    fn removes_only_matching_playlist_references_including_disabled_rows() {
        let mut doc = Project::default();
        let id = doc.add_scene(
            pixel_core::Scene {
                name: "Keep".into(),
                layers: vec![],
            },
            1000,
        );
        let direct = doc.playlist().items[0].clone();
        let child = nested(&id, 1000);
        doc.playlist_mut()
            .items
            .extend([child.clone(), child.clone()]);
        doc.playlists.insert(id.clone(), Playlist::default());
        doc.selected = id.clone();
        doc.schedule.base = vec![child.clone(), direct.clone()];
        doc.schedule.startup = true;
        for cue in [child, direct.clone()] {
            doc.schedule.timed.push(Timed {
                cue,
                days: Days::EveryDay,
                minute: 815,
                enabled: false,
            });
        }
        let before = doc.clone();
        delete_playlist(&mut doc, &id, before.playlist()).unwrap();
        assert_eq!(doc.scenes, before.scenes);
        assert_eq!(doc.selected, "Main");
        assert_eq!(doc.playlist().items, std::slice::from_ref(&direct));
        assert_eq!(doc.schedule.base, [direct]);
        assert!(doc.schedule.startup);
        assert_eq!(doc.schedule.timed, before.schedule.timed[1..]);
        assert_eq!(doc.sequence().unwrap().items().len(), 1);
    }

    #[test]
    fn last_list_has_an_empty_successor_and_stale_confirmations_do_nothing() {
        let mut doc = Project::default();
        let old = doc.playlist().clone();
        doc.schedule.base.push(nested("Main", 1000));
        doc.schedule.startup = true;
        doc.add_scene(
            pixel_core::Scene {
                name: "Keep".into(),
                layers: vec![],
            },
            1000,
        );
        let before = doc.clone();
        assert!(delete_playlist(&mut doc, "Main", &old).is_err());
        assert_eq!(doc, before);
        delete_playlist(&mut doc, "Main", before.playlist()).unwrap();
        assert_eq!(doc.scenes, before.scenes);
        assert!(!doc.playlists.contains_key("Main"));
        assert!(!doc.schedule.startup);
        assert!(doc.sequence().unwrap().items().is_empty());
    }

    #[test]
    fn drag_preserves_cue_timing_and_rejects_a_changed_source() {
        let mut doc = Project::default();
        for ms in [250, 450, 730] {
            doc.add_scene(
                pixel_core::Scene {
                    name: ms.to_string(),
                    layers: vec![],
                },
                ms,
            );
        }
        let original = doc.clone();
        let drag = CueDrag {
            playlist: doc.selected.clone(),
            from: 0,
            cue: doc.playlist().items[0].clone(),
        };
        assert!(drag.matches(&doc));
        doc.playlists.insert("Other".into(), doc.playlist().clone());
        doc.selected = "Other".into();
        assert!(!drag.matches(&doc));
        doc = original.clone();
        move_or_remove(&mut doc, 0, Some(2)).unwrap();
        assert!(!drag.matches(&doc));
        assert_eq!(doc.playlist().items[2], drag.cue);
        assert_eq!(doc.playlist().items[..2], original.playlist().items[1..]);
        move_or_remove(&mut doc, 2, Some(0)).unwrap();
        assert_eq!(doc, original);
        assert!(move_or_remove(&mut doc, 3, None).is_err());
        assert_eq!(doc, original);
    }

    #[test]
    fn moving_a_short_cue_first_cannot_expand_a_parent_past_its_limit() {
        let mut doc = Project::default();
        for ms in [200, 100] {
            doc.add_scene(
                pixel_core::Scene {
                    name: ms.to_string(),
                    layers: vec![],
                },
                ms,
            );
        }
        doc.playlists.insert(
            "Parent".into(),
            Playlist {
                items: vec![nested("Main", 150); pixel_timeline::MAX_CUES / 2 + 1],
                ..Default::default()
            },
        );
        doc.validate().unwrap();
        let before = doc.clone();
        assert!(move_or_remove(&mut doc, 1, Some(0)).is_err());
        assert_eq!(doc, before);
    }

    #[test]
    fn rejects_overflow_in_indirect_parent_atomically() {
        let mut doc = Project::default();
        doc.add_scene(
            pixel_core::Scene {
                name: "Keep".into(),
                layers: vec![],
            },
            1000,
        );
        let mut short = doc.playlist().items[0].clone();
        short.duration_ms = 100;
        let mut middle = Playlist {
            looped: true,
            ..Default::default()
        };
        middle.items.extend([nested("Main", 1000), short]);
        doc.playlists.insert("Middle".into(), middle);
        doc.playlists.insert(
            "Top".into(),
            Playlist {
                looped: true,
                items: vec![nested("Middle", 600_000)],
                ..Default::default()
            },
        );
        pixel_timeline::compile(&doc.playlists, "Top").unwrap();
        let before = doc.clone();
        assert!(delete_playlist(&mut doc, "Main", before.playlist()).is_err());
        assert_eq!(doc, before);
        doc.selected = "Middle".into();
        let before = doc.clone();
        assert!(move_or_remove(&mut doc, 0, None).is_err());
        assert_eq!(doc, before);
    }
}
