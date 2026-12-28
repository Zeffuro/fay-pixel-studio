use super::{Cue, Editor, Playlist, Project, Target, Ui, egui};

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
    for key in next.playlists.keys() {
        pixel_timeline::compile(&next.playlists, key)?;
    }
    *doc = next;
    Ok(())
}

impl Editor {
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
    }
}
