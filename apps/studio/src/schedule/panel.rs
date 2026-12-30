use super::minute;
use crate::{Editor, I18n, Project, Tab, editor::reorder, theme};
use chrono::{Days as Offset, Local, NaiveDateTime};
use eframe::egui::{self, Ui};
use pixel_show::schedule::Timed;
use pixel_timeline::{Cue, Days, Scheduler, Target, Weekday};

mod row;

#[derive(Default, Clone, Copy, PartialEq)]
enum Page {
    #[default]
    Times,
    Calendar,
    Rotation,
    Events,
}

#[derive(Default)]
pub struct Panel {
    page: Page,
    draft: Option<Draft>,
}

struct Draft {
    index: Option<usize>,
    row: Timed,
    search: String,
}

struct Drag(Page, usize);

enum Change {
    Move(usize, usize),
    Copy(usize),
    Remove(usize),
    Edit(usize),
    Run(usize),
}

const DAYS: [(Days, &str); 10] = [
    (Days::EveryDay, "schedule-daily"),
    (Days::Weekdays, "schedule-weekdays"),
    (Days::Weekend, "schedule-weekend"),
    (Days::On(Weekday::Monday), "schedule-mon"),
    (Days::On(Weekday::Tuesday), "schedule-tue"),
    (Days::On(Weekday::Wednesday), "schedule-wed"),
    (Days::On(Weekday::Thursday), "schedule-thu"),
    (Days::On(Weekday::Friday), "schedule-fri"),
    (Days::On(Weekday::Saturday), "schedule-sat"),
    (Days::On(Weekday::Sunday), "schedule-sun"),
];

pub(super) fn day_key(days: Days) -> &'static str {
    DAYS.iter().find(|(d, _)| *d == days).unwrap().1
}

fn clock(m: u16) -> String {
    format!("{:02}:{:02}", m / 60, m % 60)
}

pub(super) fn upcoming(
    rows: &[Timed],
    now: NaiveDateTime,
    fired: &Scheduler,
) -> Option<(NaiveDateTime, usize)> {
    for offset in 0..=7 {
        let date = now.date().checked_add_days(Offset::new(offset))?;
        let weekday = minute(date.and_hms_opt(0, 0, 0)?).weekday();
        if let Some(first) = rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                if !row.enabled || !row.days.includes(weekday) {
                    return None;
                }
                let at =
                    date.and_hms_opt(u32::from(row.minute / 60), u32::from(row.minute % 60), 0)?;
                (at >= now && !fired.fired(minute(at))).then_some((at, i))
            })
            .min()
        {
            return Some(first);
        }
    }
    None
}

pub(super) fn name<'a>(doc: &'a Project, target: &'a Target) -> &'a str {
    match target {
        Target::Playlist(key) => key,
        Target::Scene(id) => doc.scenes.get(id).map_or(id.as_str(), |s| s.name.as_str()),
    }
}

fn describe(doc: &Project, lang: &I18n, cue: &Cue) -> String {
    let kind = match cue.target {
        Target::Playlist(_) => lang.t("playlist"),
        Target::Scene(_) => format!(
            "{}  {} s",
            lang.t("schedule-scene"),
            cue.duration_ms as f64 / 1000.
        ),
    };
    format!("{}     {kind}", name(doc, &cue.target))
}

impl Editor {
    pub(crate) fn open_calendar(&mut self) {
        if let Some(i) = self.doc.schedule.calendar.len().checked_sub(1) {
            self.scheduler.browser.select(&self.doc, i);
        }
        self.scheduler.panel.page = Page::Calendar;
        self.scheduler.panel.draft = None;
        self.focus = Some(Tab::Schedule);
    }

    pub(super) fn edit_timed_row(&mut self, i: usize) {
        self.scheduler.panel.page = Page::Times;
        self.change_row(Change::Edit(i), true);
    }

    pub(crate) fn open_match_schedule(&mut self) {
        if self.scheduler.panel.draft.is_none() {
            self.scheduler.panel.page = Page::Events;
        }
        self.focus = Some(Tab::Schedule);
    }

    pub fn schedule_ui(&mut self, ui: &mut Ui) {
        let t = |k| self.lang.t(k);
        let now = Local::now().naive_local();
        if self.scheduler.inhibited {
            ui.horizontal_wrapped(|ui| {
                ui.label(t("schedule-inhibited"));
                if ui.button(t("schedule-enable-session")).clicked() {
                    self.scheduler.inhibited = false;
                }
            });
            if !self.scheduler.error.is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, &self.scheduler.error);
            }
            return;
        }
        let mut stop = false;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));
        ui.horizontal_wrapped(|ui| {
            let p = &mut self.scheduler.panel.page;
            for (page, key) in [
                (Page::Times, "schedule-times"),
                (Page::Calendar, "calendar-title"),
                (Page::Rotation, "schedule-base"),
                (Page::Events, "schedule-events"),
            ] {
                if crate::theme::tab_value(ui, p, page, t(key)).clicked() {
                    self.scheduler.panel.draft = None;
                }
            }
            ui.separator();
            ui.weak(format!(
                "{}  {}",
                t("schedule-local"),
                now.format("%H:%M:%S")
            ));
            stop = ui
                .button(t("schedule-stop"))
                .on_hover_text(t("schedule-stop-help"))
                .clicked();
        });
        if stop {
            self.stop_schedule();
            return;
        }
        ui.separator();
        let page = self.scheduler.panel.page;
        if page == Page::Calendar {
            return self.calendar_ui(ui);
        }
        let mut start = false;
        let mut cancel = false;
        let schedule = &mut self.doc.schedule;
        if page == Page::Events {
            let sources = &mut schedule.sources;
            ui.strong(t("schedule-allow"));
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut sources.football, t("football"));
                ui.checkbox(&mut sources.twitch, "Twitch");
                ui.checkbox(&mut sources.tipeee, "TipeeeStream");
                ui.checkbox(&mut sources.streamelements, "StreamElements");
                ui.checkbox(&mut sources.youtube, "YouTube");
                ui.checkbox(&mut sources.streamlabs, "Streamlabs");
            });
            ui.weak(t("schedule-live-help"));
            let mut open_live = false;
            ui.horizontal_wrapped(|ui| {
                if ui.button(t("live-football")).clicked() {
                    open_live = true;
                }
                if ui.button(t("stream-title")).clicked() {
                    self.focus = Some(Tab::Stream)
                }
            });
            ui.separator();
            ui.add_enabled_ui(sources.football, |ui| {
                crate::football::live::match_schedule_ui(ui, &self.lang, &mut schedule.football);
            });
            if open_live {
                self.open_football(crate::football::Page::Live);
            }
            return;
        }
        let timed = page == Page::Times;
        let count = if timed {
            schedule.timed.len()
        } else {
            schedule.base.len()
        };
        let mut add = false;
        let busy = self.busy();
        ui.horizontal_wrapped(|ui| {
            if timed {
                ui.checkbox(&mut self.doc.schedule.enabled, t("schedule-enabled"));
            } else {
                start = ui
                    .add_enabled(
                        count > 0
                            && !busy
                            && self.snapshot.schedule_pending == 0
                            && (self.snapshot.event.is_none() || self.snapshot.live_scene),
                        egui::Button::new(t("schedule-start")),
                    )
                    .clicked();
                ui.checkbox(&mut self.doc.schedule.repeat, t("repeat"));
                ui.add_enabled(
                    self.profiles.managed && count > 0,
                    egui::Checkbox::new(&mut self.doc.schedule.startup, t("schedule-startup")),
                )
                .on_hover_text(t("schedule-startup-help"));
            }
            add = ui
                .add_enabled(
                    count < 5000 && (!self.doc.playlists.is_empty() || !self.doc.scenes.is_empty()),
                    egui::Button::new(t("schedule-add")),
                )
                .clicked();
            if self.snapshot.schedule_pending > 0 || !self.scheduler.waiting.is_empty() {
                ui.colored_label(
                    theme::accent(ui),
                    format!(
                        "{}  {}",
                        t("schedule-queued"),
                        self.snapshot.schedule_pending + self.scheduler.waiting.len()
                    ),
                );
                cancel = ui.button(t("schedule-return")).clicked();
            }
        });
        if timed
            && self.doc.schedule.enabled
            && let Some((at, i)) = upcoming(&self.doc.schedule.timed, now, &self.scheduler.fired)
        {
            let day = if at.date() == now.date() {
                t("live-today")
            } else {
                t(day_key(Days::On(minute(at).weekday())))
            };
            ui.colored_label(
                theme::accent(ui),
                format!(
                    "{}   {day} {}   {}",
                    t("next"),
                    at.format("%H:%M"),
                    name(&self.doc, &self.doc.schedule.timed[i].cue.target)
                ),
            );
        }
        ui.weak(t(if timed {
            "schedule-hint"
        } else {
            "schedule-order"
        }));
        if !self.scheduler.error.is_empty() {
            ui.colored_label(egui::Color32::LIGHT_RED, &self.scheduler.error);
        }
        ui.separator();
        if add {
            let cue = Cue {
                target: Target::Playlist(self.doc.selected.clone()),
                duration_ms: self.settings.defaults.cue_ms,
            };
            self.scheduler.panel.draft = Some(Draft {
                index: None,
                row: Timed {
                    cue,
                    days: Days::EveryDay,
                    minute: (minute(now).minute_of_day() + 1) % 1440,
                    enabled: true,
                },
                search: String::new(),
            });
        }
        if cancel {
            self.cancel_inserts()
        }
        if start {
            self.start_rotation();
        }
        if let Some(change) = self.schedule_rows(ui, page, count) {
            self.change_row(change, timed);
        }
        if let Some(mut draft) = self.scheduler.panel.draft.take() {
            let mut save = false;
            let response = egui::Modal::new("schedule-edit".into()).show(ui.ctx(), |ui| {
                ui.set_width(355.);
                ui.heading(self.lang.t(if timed {
                    "schedule-times"
                } else {
                    "schedule-base"
                }));
                draft.edit(ui, &self.doc, &self.lang, timed);
                ui.separator();
                ui.horizontal(|ui| {
                    let valid = match &draft.row.cue.target {
                        Target::Scene(id) => self.doc.scenes.contains_key(id),
                        Target::Playlist(id) => self
                            .doc
                            .playlists
                            .get(id)
                            .is_some_and(|p| !p.items.is_empty()),
                    };
                    if ui
                        .add_enabled(valid, egui::Button::new(self.lang.t("save")))
                        .clicked()
                    {
                        save = true;
                    }
                    if ui.button(self.lang.t("cancel")).clicked() {
                        ui.close()
                    }
                    if !valid {
                        ui.weak(self.lang.t("schedule-invalid"));
                    }
                });
            });
            if save {
                let s = &mut self.doc.schedule;
                if timed {
                    save_row(&mut s.timed, draft.index, draft.row)
                } else {
                    save_row(&mut s.base, draft.index, draft.row.cue)
                }
                self.scheduler.error.clear();
            } else if !response.should_close() {
                self.scheduler.panel.draft = Some(draft)
            }
        }
    }

    fn schedule_rows(&mut self, ui: &mut Ui, page: Page, count: usize) -> Option<Change> {
        let mut change = None;
        let timed = page == Page::Times;
        let mut rects = Vec::new();
        let can_run = !self.busy();
        let t = |k| self.lang.t(k);
        for i in 0..count {
            let row = ui.push_id((timed, i), |ui| {
                let (prefix, cue) = if timed {
                    let r = &self.doc.schedule.timed[i];
                    (
                        format!("{}   {}", clock(r.minute), t(day_key(r.days))),
                        &r.cue,
                    )
                } else {
                    (format!("{:02}", i + 1), &self.doc.schedule.base[i])
                };
                let title = format!("{prefix}     {}", describe(&self.doc, &self.lang, cue));
                let enabled = timed.then(|| &mut self.doc.schedule.timed[i].enabled);
                row::Row {
                    page,
                    i,
                    count,
                    can_run,
                    lang: &self.lang,
                }
                .show(ui, title, enabled)
            });
            if row.inner.is_some() {
                change = row.inner;
            }
            rects.push(row.response.rect);
        }
        if let Some(drag) = egui::DragAndDrop::payload::<Drag>(ui.ctx())
            && drag.0 == page
            && drag.1 < count
            && let Some(to) = reorder::drop_index(ui, &rects, drag.1)
        {
            change = Some(Change::Move(drag.1, to))
        }
        change
    }

    fn change_row(&mut self, change: Change, timed: bool) {
        let i = match change {
            Change::Edit(i) | Change::Run(i) => i,
            _ => {
                let schedule = &mut self.doc.schedule;
                if timed {
                    reorder_rows(&mut schedule.timed, change)
                } else {
                    reorder_rows(&mut schedule.base, change);
                    if schedule.base.is_empty() {
                        schedule.startup = false
                    }
                }
                return;
            }
        };
        let row = if timed {
            self.doc.schedule.timed[i].clone()
        } else {
            Timed {
                cue: self.doc.schedule.base[i].clone(),
                minute: 0,
                days: Days::EveryDay,
                enabled: true,
            }
        };
        if matches!(change, Change::Run(_)) {
            let batch = self.doc.compile_rows([&row.cue]);
            self.scheduler.error = batch.errors.join("\n");
            self.send_insert(batch);
        } else {
            self.scheduler.panel.draft = Some(Draft {
                index: Some(i),
                row,
                search: String::new(),
            });
        }
    }
}

fn save_row<T>(rows: &mut Vec<T>, index: Option<usize>, value: T) {
    if let Some(row) = index.and_then(|i| rows.get_mut(i)) {
        *row = value
    } else {
        rows.push(value)
    }
}

fn reorder_rows<T: Clone>(rows: &mut Vec<T>, change: Change) {
    match change {
        Change::Move(i, to) => {
            let item = rows.remove(i);
            rows.insert(to, item);
        }
        Change::Copy(i) => rows.insert(i + 1, rows[i].clone()),
        Change::Remove(i) => {
            rows.remove(i);
        }
        _ => {}
    }
}

impl Draft {
    fn edit(&mut self, ui: &mut Ui, doc: &Project, lang: &I18n, timed: bool) {
        let t = |k| lang.t(k);
        let row = &mut self.row;
        if timed {
            ui.horizontal_wrapped(|ui| {
                let mut h = row.minute / 60;
                let mut m = row.minute % 60;
                for (value, max) in [(&mut h, 23), (&mut m, 59)] {
                    if max == 59 {
                        ui.label(":");
                    }
                    ui.add(
                        egui::DragValue::new(value)
                            .speed(0.15)
                            .range(0..=max)
                            .custom_formatter(|n, _| format!("{n:02.0}")),
                    );
                }
                row.minute = h * 60 + m;
                egui::ComboBox::from_id_salt("days")
                    .selected_text(t(day_key(row.days)))
                    .show_ui(ui, |ui| {
                        for (days, key) in DAYS {
                            ui.selectable_value(&mut row.days, days, t(key));
                        }
                    });
            });
        }
        ui.horizontal(|ui| {
            for (scene, key) in [(false, "playlist"), (true, "schedule-scene")] {
                if ui
                    .add_enabled(
                        !scene || !doc.scenes.is_empty(),
                        egui::Button::selectable(
                            matches!(row.cue.target, Target::Scene(_)) == scene,
                            t(key),
                        ),
                    )
                    .clicked()
                {
                    row.cue.target = if scene {
                        Target::Scene(doc.scene_ids()[0].into())
                    } else {
                        Target::Playlist(doc.selected.clone())
                    };
                    self.search.clear();
                }
            }
        });
        egui::ComboBox::from_id_salt("schedule-target")
            .width(ui.available_width())
            .selected_text(name(doc, &row.cue.target))
            .show_ui(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.search).hint_text(t("schedule-search")),
                );
                let query = self.search.to_lowercase();
                let scenes = matches!(row.cue.target, Target::Scene(_));
                let ids: Vec<_> = if scenes {
                    doc.scene_ids()
                } else {
                    doc.playlists.keys().map(String::as_str).collect()
                };
                for id in ids {
                    let target = if scenes {
                        Target::Scene(id.into())
                    } else {
                        Target::Playlist(id.into())
                    };
                    let title = name(doc, &target).to_owned();
                    if title.to_lowercase().contains(&query)
                        && ui
                            .selectable_value(&mut row.cue.target, target, title)
                            .clicked()
                    {
                        self.search.clear();
                    }
                }
            });
        if matches!(row.cue.target, Target::Scene(_)) {
            ui.horizontal(|ui| {
                ui.label(t("duration"));
                ui.add(
                    egui::DragValue::new(&mut row.cue.duration_ms)
                        .speed(50.)
                        .range(100..=3600000)
                        .suffix(" ms"),
                );
            });
        } else if row.cue.duration_ms == 0 {
            row.cue.duration_ms = 8000
        }
    }
}
