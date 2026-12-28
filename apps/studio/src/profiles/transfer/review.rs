use super::{Editor, Loaded, Project, Scope, Ui};
use std::collections::BTreeSet;

fn sources(doc: &Project) -> BTreeSet<&str> {
    doc.scenes
        .values()
        .flat_map(|scene| &scene.layers)
        .map(|layer| layer.kind.as_str())
        .collect()
}

impl Loaded {
    pub(super) fn review(&self, ui: &mut Ui, editor: &Editor) {
        let t = |key| editor.lang.t(key);
        ui.strong(t(if self.scope == Scope::Backup {
            "pack-backup"
        } else {
            "template-title"
        }));
        if self.scope == Scope::Event {
            for event in &self.doc.schedule.calendar {
                ui.label(format!("{} · {}", t("schedule-local"), event.at));
                if event.yearly {
                    ui.label(t("calendar-repeat"));
                }
            }
            ui.weak(t("calendar-import"));
        }
        if self.logins.is_some() {
            ui.colored_label(ui.visuals().warn_fg_color, t("pack-restore"));
        }
        let backup = self.scope == Scope::Backup;
        crate::profiles::backups::summary(ui, &editor.lang, &self.doc, backup);
        if !backup
            && let (Ok(pack), Ok(current)) = (self.doc.wall(), editor.doc.wall())
            && pack.size() != current.size()
        {
            let (w, h) = current.size();
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("{} {w}×{h}. {}", t("gallery-fit"), t("gallery-mismatch")),
            );
        }
        let registry = &editor.registry;
        let known: BTreeSet<_> = registry.source_ids().chain(["scene"]).collect();
        ui.horizontal_wrapped(|ui| {
            for id in sources(&self.doc) {
                if !known.contains(id) {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!(
                            "{} · {}",
                            t("missing"),
                            id.chars().take(48).collect::<String>()
                        ),
                    );
                } else if let Some(desc) = registry.get(id) {
                    ui.weak(t(desc.title));
                } else {
                    ui.weak(id);
                }
            }
        });
        if self.doc.scenes.len() > 6 {
            ui.collapsing(t("scenes"), |ui| {
                for id in self.doc.scene_ids() {
                    ui.label(
                        self.doc.scenes[id]
                            .name
                            .chars()
                            .take(96)
                            .collect::<String>(),
                    );
                }
            });
        }
        ui.separator();
    }
}

#[test]
fn canceling_shared_preview_drops_staged_media_and_never_uses_local_targets() -> anyhow::Result<()>
{
    use crate::profiles::package;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("image.png");
    image::RgbImage::new(1, 1).save(&file)?;
    let mut doc = Project::default();
    doc.add_media(&file);
    doc.panels[0].address = "private".into();
    doc.schedule.enabled = true;
    let bytes = package::encode(&doc, &Scope::All)?;
    let assets = tempfile::tempdir_in(dir.path())?;
    let path = assets.path().to_owned();
    let (doc, scope) = package::decode(&bytes, &path)?;
    let preview = Loaded {
        doc,
        scope,
        assets,
        logins: None,
    };
    assert_eq!(sources(&preview.doc), BTreeSet::from(["media"]));
    assert!(preview.doc.panels[0].address.is_empty());
    assert!(!preview.doc.schedule.enabled);
    assert!(path.read_dir()?.next().is_some());
    drop(preview);
    assert!(!path.exists());
    assert!(file.is_file());
    Ok(())
}
