use crate::{Editor, I18n, Project, Tab, theme};
use eframe::egui;
use pixel_core::Scene;
use pixel_show::playback::Snapshot;
use pixel_timeline::Target;
use std::{
    collections::HashSet,
    thread::{self, JoinHandle},
    time::Duration,
};

mod checks;
mod relink;
use relink::Link;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Preflight {
    task: Option<JoinHandle<Vec<Issue>>>,
    result: Option<Result<Vec<Issue>, ()>>,
    extra: usize,
}

#[derive(Clone, Debug)]
struct Place {
    tab: Tab,
    topic: String,
    detail: String,
}

impl Place {
    fn new(tab: Tab, topic: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            tab,
            topic: topic.into(),
            detail: detail.into(),
        }
    }

    fn issue(self, reason: &'static str) -> Issue {
        Issue {
            place: self,
            link: None,
            reason,
        }
    }
}

#[derive(Debug)]
struct Issue {
    link: Option<Link>,
    place: Place,
    reason: &'static str,
}

#[derive(Default)]
struct Checks {
    issues: Vec<Issue>,
    copies: Vec<(Place, Scene)>,
    obs: Vec<Target>,
    sources: HashSet<&'static str>,
}

impl Checks {
    fn collect(editor: &Editor) -> Self {
        let mut checks = Self {
            sources: editor.registry.source_ids().collect(),
            ..Default::default()
        };
        checks.alerts(
            &editor.live_match.options,
            &editor.stream,
            &editor.alert_sources(),
        );
        if editor.scheduler.inhibited() {
            checks
                .issues
                .push(Place::new(Tab::Schedule, "schedule", "").issue("schedule-inhibited"));
        }
        let (failed, orphaned, obs) = editor.broadcast.link_checks();
        if failed {
            checks
                .issues
                .push(Place::new(Tab::Broadcast, "obs-automation", "").issue("obs-map-error"));
        }
        for target in orphaned {
            checks.issues.push(checks::obs_issue(&editor.doc, &target));
        }
        checks.obs = obs;
        checks
    }

    fn alerts(
        &mut self,
        options: &crate::football::feed::Options,
        stream: &crate::stream::Alerts,
        filters: &pixel_show::schedule::Sources,
    ) {
        if options.enabled && options.target.is_some() && !filters.football {
            self.issues
                .push(Place::new(Tab::Schedule, "football", "").issue("history-filtered"));
        }
        for rule in options.player_checks() {
            let mut place = Place::new(Tab::Football, rule.trigger, format!("#{}", rule.index));
            let Some(scene) = rule.scene else {
                self.issues.push(place.issue("preflight-target"));
                continue;
            };
            self.copies.push((place.clone(), scene.clone()));
            if !rule.active {
                self.issues.push(place.issue("history-disabled"));
            } else if let Some(first) = rule.earlier {
                place.detail = format!("#{first} → #{}", rule.index);
                self.issues.push(place.issue("preflight-shadow"));
            }
        }
        for (key, scene) in options.visual_checks() {
            self.copies
                .push((Place::new(Tab::Football, key, ""), scene));
        }
        for rule in stream.intro_checks(filters) {
            let place = Place::new(Tab::Stream, format!("stream-{}", rule.kind), rule.provider);
            if !rule.allowed {
                self.issues.push(
                    Place {
                        tab: Tab::Schedule,
                        ..place.clone()
                    }
                    .issue("history-filtered"),
                );
            }
            if !rule.valid {
                self.issues.push(place.clone().issue("stream-invalid"));
            }
            for scene in rule.scenes {
                self.copies.push((place.clone(), scene));
            }
        }
    }
}

impl Editor {
    pub(super) fn run_preflight(&mut self) {
        if self
            .preflight
            .task
            .as_ref()
            .is_some_and(|job| !job.is_finished())
        {
            return;
        }
        let checks = Checks::collect(self);
        let doc = self.doc.clone();
        let task = thread::Builder::new()
            .name("preflight".into())
            .spawn(move || checks.run(&doc));
        self.preflight = Preflight {
            result: task.is_err().then_some(Err(())),
            task: task.ok(),
            extra: 0,
        };
    }

    pub(super) fn preflight_ui(&mut self, ui: &mut egui::Ui) {
        if self
            .preflight
            .task
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            let task = self.preflight.task.take().unwrap();
            self.preflight.result = Some(task.join().map_err(|_| ()));
        }
        ui.weak(self.lang.t("preflight-hint"));
        let running = self.preflight.task.is_some();
        if ui
            .add_enabled(!running, egui::Button::new(self.lang.t("preflight-run")))
            .clicked()
        {
            self.run_preflight();
        }
        if self.preflight.task.is_some() {
            ui.spinner();
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            return;
        }
        let Some(result) = &self.preflight.result else {
            return;
        };
        let Ok(issues) = result else {
            ui.colored_label(ui.visuals().error_fg_color, self.lang.t("preflight-failed"));
            return;
        };
        let displays = display_checks(
            &self.doc,
            &self.snapshot,
            |i| self.devices.connected_at(i),
            self.connecting(),
        );
        let (tab, repair) = results(ui, &self.lang, &displays, issues, &mut self.preflight.extra);
        if let Some(link) = repair {
            self.relink(link);
        } else if let Some(tab) = tab {
            match tab {
                Tab::Scenes => self.show_scenes(),
                Tab::Playlist => self.show_playlist(),
                _ => {}
            }
            self.focus = Some(tab);
        }
    }
}

fn display_checks<'a>(
    doc: &Project,
    status: &Snapshot,
    connected: impl Fn(usize) -> Option<&'a pixel_outputs::Panel>,
    connecting: bool,
) -> Vec<Issue> {
    let Ok(wall) = doc.wall() else {
        return vec![Place::new(Tab::Outputs, "wall-title", "").issue("preflight-wall")];
    };
    let mut issues = Vec::new();
    for (i, panel) in wall.panels().iter().enumerate() {
        let place = Place::new(Tab::Outputs, "wall-title", checks::short(&panel.name));
        let reason = if panel.address.trim().is_empty() {
            "preview-note"
        } else if !matches!((panel.width, panel.height), (64, 16) | (32, 32)) {
            "wall-unsupported"
        } else if connecting {
            "connecting"
        } else if status.output_failed {
            "error"
        } else if !status.playing
            || !connected(i).is_some_and(|active| {
                active.slot == panel.slot
                    && active
                        .address
                        .trim()
                        .eq_ignore_ascii_case(panel.address.trim())
                    && (active.width, active.height, active.rotation)
                        == (panel.width, panel.height, panel.rotation)
            })
        {
            "stream-offline"
        } else if status
            .routes
            .get(i)
            .is_some_and(|r| r.stopped || r.consecutive_failures > 0)
        {
            "error"
        } else if status.blanked {
            "tray-blanked"
        } else if status.paused {
            "tray-paused"
        } else {
            ""
        };
        if !reason.is_empty() {
            issues.push(place.clone().issue(reason));
        }
        if panel.brightness == 0 {
            issues.push(
                Place::new(Tab::Outputs, "wall-title", format!("{} · 0%", place.detail))
                    .issue("brightness"),
            );
        }
    }
    issues
}

fn results(
    ui: &mut egui::Ui,
    lang: &I18n,
    displays: &[Issue],
    issues: &[Issue],
    extra: &mut usize,
) -> (Option<Tab>, Option<Link>) {
    const BATCH: usize = 20;
    let count = displays.len() + issues.len();
    ui.separator();
    if count == 0 {
        ui.colored_label(theme::accent(ui), lang.t("preflight-clean"));
        return (None, None);
    }
    ui.strong(format!("{} · {count}", lang.t("preflight-issues")));
    let visible = BATCH + *extra;
    let mut open = None;
    let mut repair = None;
    for issue in displays.iter().chain(issues).take(visible) {
        let place = &issue.place;
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.link(lang.t(place.tab.key())).clicked() {
                open = Some(place.tab);
            }
            if place.topic != place.tab.key() {
                ui.label(lang.t(&place.topic));
            }
        });
        if !place.detail.is_empty() {
            ui.strong(&place.detail);
        }
        ui.colored_label(ui.visuals().warn_fg_color, lang.t(issue.reason));
        if let Some(link) = &issue.link
            && link.button(ui, lang)
        {
            repair = Some(link.clone());
        }
    }
    if visible < count && ui.button(lang.t("preflight-more")).clicked() {
        *extra += BATCH;
    }
    (open, repair)
}
