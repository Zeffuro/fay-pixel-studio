use super::{FORMAT, parse};
use crate::{
    I18n, Project,
    artwork::Action,
    schedule::{browser::Browser, panel::name},
};
use chrono::{Datelike, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike};
use eframe::egui::{self, Ui};
use pixel_show::schedule::CalendarEvent;
use pixel_timeline::{Cue, Target};

pub(super) fn show(ui: &mut Ui, doc: &mut Project, browser: &mut Browser, lang: &I18n) {
    let now = Local::now().naive_local();
    let start = browser.new_time(now);
    ui.horizontal_wrapped(|ui| {
        let add = egui::Button::new(format!("+ {}", lang.t("calendar-add"))).wrap();
        if ui
            .add_enabled(doc.schedule.calendar.len() < 128, add)
            .clicked()
        {
            let i = doc.schedule.calendar.len();
            doc.schedule.calendar.push(CalendarEvent {
                at: start.format(FORMAT).to_string(),
                enabled: false,
                yearly: false,
                protect: true,
                cue: Cue {
                    target: Target::Playlist(doc.selected.clone()),
                    duration_ms: 8000,
                },
            });
            browser.select(doc, i);
        }
        ui.strong(start.date().to_string());
    });
    let Some(i) = browser
        .current()
        .filter(|i| *i < doc.schedule.calendar.len())
    else {
        return;
    };
    let mut event = doc.schedule.calendar[i].clone();
    let remove = ui
        .push_id(("calendar", i), |ui| {
            ui.separator();
            edit_start(ui, &mut event, browser, lang);
            target(ui, doc, &mut event.cue, lang);
            ui.checkbox(&mut event.yearly, lang.t("calendar-repeat"));
            ui.checkbox(&mut event.protect, lang.t("calendar-protect"));
            if event != doc.schedule.calendar[i] {
                event.enabled = false;
            }
            let valid = parse(&event.at).is_some_and(|at| {
                event.yearly || Local.from_local_datetime(&at).earliest().is_some()
            });
            let usable = playable(doc, &event.cue.target);
            if !valid {
                ui.colored_label(ui.visuals().error_fg_color, lang.t("calendar-invalid"));
            }
            if !usable {
                ui.weak(lang.t("schedule-invalid"));
            }
            ui.add_enabled(
                event.enabled || valid && usable,
                egui::Checkbox::new(&mut event.enabled, lang.t("calendar-enable")),
            );
            ui.horizontal_wrapped(|ui| {
                let status = if !event.enabled {
                    "calendar-draft"
                } else if !valid || !usable {
                    "calendar-waiting"
                } else if !doc.schedule.enabled {
                    "calendar-paused"
                } else {
                    "schedule-playing"
                };
                ui.strong(lang.t(status));
                Action::Remove.button(ui, 25., true, &lang.t("remove"))
            })
            .inner
        })
        .inner;
    if remove {
        doc.schedule.calendar.remove(i);
        browser.close();
    } else {
        if doc.schedule.calendar[i] != event {
            doc.schedule.calendar[i] = event;
            browser.remember(doc, i);
        }
        ui.weak(lang.t("calendar-help"));
        if std::mem::take(&mut browser.reveal) {
            ui.scroll_to_cursor(Some(egui::Align::Max));
        }
    }
}

fn playable(doc: &Project, target: &Target) -> bool {
    match target {
        Target::Scene(id) => doc.scenes.contains_key(id),
        Target::Playlist(id) => pixel_timeline::compile(&doc.playlists, id).is_ok_and(|seq| {
            !seq.items().is_empty()
                && seq
                    .items()
                    .iter()
                    .all(|c| doc.scenes.contains_key(&c.scene_id))
        }),
    }
}

fn target(ui: &mut Ui, doc: &Project, cue: &mut Cue, lang: &I18n) {
    let kind = if matches!(cue.target, Target::Scene(_)) {
        "schedule-scene"
    } else {
        "playlist"
    };
    let title = format!("{} · {}", lang.t(kind), name(doc, &cue.target));
    egui::ComboBox::from_id_salt("target")
        .width(ui.available_width())
        .truncate()
        .selected_text(&title)
        .show_ui(ui, |ui| {
            let mut select = |ui: &mut Ui, target: Target| {
                let label = name(doc, &target);
                if ui
                    .add(egui::Button::selectable(cue.target == target, label).truncate())
                    .on_hover_text(label)
                    .clicked()
                {
                    cue.target = target;
                }
            };
            ui.strong(lang.t("playlist"));
            for id in doc.playlists.keys() {
                select(ui, Target::Playlist(id.clone()));
            }
            ui.strong(lang.t("scenes"));
            for id in doc.scenes.keys() {
                select(ui, Target::Scene(id.clone()));
            }
        })
        .response
        .on_hover_text(title);
    if matches!(cue.target, Target::Scene(_)) {
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.t("duration"));
            ui.add(
                egui::DragValue::new(&mut cue.duration_ms)
                    .range(100..=3_600_000)
                    .clamp_existing_to_range(false)
                    .speed(50.)
                    .suffix(" ms"),
            );
        });
    }
}

fn edit_start(ui: &mut Ui, event: &mut CalendarEvent, browser: &mut Browser, lang: &I18n) {
    let previous = parse(&event.at);
    let at = previous.unwrap_or_else(|| {
        let date = browser.date.unwrap_or_else(|| Local::now().date_naive());
        let time = event
            .at
            .split_whitespace()
            .last()
            .and_then(|s| NaiveTime::parse_from_str(s, "%H:%M:%S").ok())
            .unwrap_or_else(|| NaiveTime::from_hms_opt(12, 0, 0).unwrap());
        date.and_time(time)
    });
    let mut date = at.date();
    let mut time = at.time();
    if ui.available_width() >= 400. {
        ui.columns(2, |cols| {
            date_fields(&mut cols[0], &mut date, lang);
            time_fields(&mut cols[1], &mut time, lang);
        });
    } else {
        date_fields(ui, &mut date, lang);
        time_fields(ui, &mut time, lang);
    }
    let use_date = previous.is_none() && ui.button(lang.t("calendar-use-date")).clicked();
    let edited = NaiveDateTime::new(date, time);
    if use_date || edited != at {
        event.at = edited.format(FORMAT).to_string();
        browser.date = Some(date);
    }
}

fn number(ui: &mut Ui, value: &mut u32, min: u32, max: u32) {
    ui.add(
        egui::DragValue::new(value)
            .range(min..=max)
            .speed(0.15)
            .update_while_editing(false)
            .custom_formatter(|n, _| format!("{n:02.0}")),
    );
}

fn date_fields(ui: &mut Ui, date: &mut NaiveDate, lang: &I18n) {
    ui.weak(lang.t("calendar-date"));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        let (mut day, mut month, mut year) = (date.day(), date.month(), date.year() as u32);
        number(ui, &mut day, 1, 31);
        ui.label("/");
        number(ui, &mut month, 1, 12);
        ui.label("/");
        number(ui, &mut year, 1970, 9999);
        let first = NaiveDate::from_ymd_opt(year as i32, month, 1).unwrap();
        *date = first
            .with_day(day)
            .unwrap_or_else(|| (first + Months::new(1)).pred_opt().unwrap());
    });
}

fn time_fields(ui: &mut Ui, time: &mut NaiveTime, lang: &I18n) {
    ui.weak(lang.t("schedule-local"));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        let (mut h, mut m, mut s) = (time.hour(), time.minute(), time.second());
        number(ui, &mut h, 0, 23);
        ui.label(":");
        number(ui, &mut m, 0, 59);
        ui.label(":");
        number(ui, &mut s, 0, 59);
        if (h, m, s) != (time.hour(), time.minute(), time.second()) {
            *time = NaiveTime::from_hms_opt(h, m, s).unwrap();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        i18n::Language,
        test_ui::{primary_click, visible},
    };

    fn project() -> Project {
        let mut doc = Project::default();
        doc.add_scene(
            pixel_core::Scene {
                name: "Midnight ".repeat(20),
                layers: vec![],
            },
            5000,
        );
        doc
    }

    #[test]
    fn moving_a_leap_day_keeps_the_local_time_and_disarms_the_event() {
        let ctx = egui::Context::default();
        let lang = I18n::new(Language::English);
        let mut doc = project();
        doc.schedule.calendar.push(CalendarEvent {
            at: "2028-02-29 12:15:39".into(),
            yearly: false,
            enabled: true,
            protect: true,
            cue: Cue {
                target: Target::Playlist(doc.selected.clone()),
                duration_ms: 0,
            },
        });
        let mut browser = Browser::default();
        browser.select(&doc, 0);
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(450.);
                    show(ui, &mut doc, &mut browser, &lang);
                },
            )
        };
        let first = frame(vec![]);
        let year = first
            .shapes
            .iter()
            .find_map(|s| {
                if let egui::Shape::Text(label) = &s.shape
                    && label.galley.text() == "2028"
                {
                    Some(label.pos + label.galley.size() * 0.5)
                } else {
                    None
                }
            })
            .unwrap();
        for events in primary_click(year) {
            frame(events);
        }
        frame(vec![egui::Event::Text("2029".into())]);
        frame(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![]);
        assert_eq!(doc.schedule.calendar[0].at, "2029-02-28 12:15:39");
        assert!(!doc.schedule.calendar[0].enabled);
        assert_eq!(browser.date, NaiveDate::from_ymd_opt(2029, 2, 28));
    }

    #[test]
    fn add_repair_and_edit_require_explicit_activation() {
        let ctx = egui::Context::default();
        let lang = I18n::new(Language::English);
        let mut doc = project();
        let mut browser = Browser::default();
        browser.date = NaiveDate::from_ymd_opt(2028, 2, 29);
        let mut frame = |doc: &mut Project, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(450.);
                    show(ui, doc, &mut browser, &lang);
                },
            )
        };
        let mut click = |doc: &mut Project, key| {
            let before = frame(doc, vec![]);
            for events in primary_click(visible(&before, &lang.t(key)).unwrap()) {
                frame(doc, events);
            }
            frame(doc, vec![])
        };
        let draft = click(&mut doc, "calendar-add");
        assert!(visible(&draft, &lang.t("calendar-draft")).is_some());
        assert!(doc.schedule.calendar[0].at.starts_with("2028-02-29 "));
        assert!(!doc.schedule.calendar[0].enabled);
        doc.schedule.calendar[0].at = "2027-02-29 12:15:39".into();
        click(&mut doc, "calendar-enable");
        assert!(!doc.schedule.calendar[0].enabled);
        assert_eq!(doc.schedule.calendar[0].at, "2027-02-29 12:15:39");
        click(&mut doc, "calendar-use-date");
        assert_eq!(doc.schedule.calendar[0].at, "2028-02-29 12:15:39");
        assert!(!doc.schedule.calendar[0].enabled);
        let paused = click(&mut doc, "calendar-enable");
        assert!(visible(&paused, &lang.t("calendar-paused")).is_some());
        assert!(doc.schedule.calendar[0].enabled);
        assert!(!doc.schedule.enabled);
        doc.schedule.enabled = true;
        click(&mut doc, "calendar-repeat");
        assert!(!doc.schedule.calendar[0].enabled);
        assert!(doc.schedule.enabled);
    }

    #[test]
    fn enabled_event_with_an_empty_playlist_is_not_a_draft() {
        let mut doc = Project::default();
        doc.schedule.calendar.push(CalendarEvent {
            at: "2028-03-10 12:00:00".into(),
            enabled: true,
            yearly: false,
            protect: true,
            cue: Cue {
                target: Target::Playlist(doc.selected.clone()),
                duration_ms: 0,
            },
        });
        let mut browser = Browser::default();
        browser.select(&doc, 0);
        let lang = I18n::new(Language::English);
        let frame = egui::Context::default().run_ui(Default::default(), |ui| {
            show(ui, &mut doc, &mut browser, &lang);
        });
        assert!(visible(&frame, &lang.t("calendar-waiting")).is_some());
        assert!(visible(&frame, &lang.t("calendar-draft")).is_none());
        assert!(doc.schedule.calendar[0].enabled);
    }

    #[test]
    fn fields_fit_narrow_docks_without_mutating_the_event() {
        let mut doc = project();
        doc.schedule.calendar.push(CalendarEvent {
            at: "2028-02-29 00:45:37".into(),
            yearly: true,
            enabled: true,
            protect: false,
            cue: Cue {
                target: Target::Scene(doc.scenes.keys().next().unwrap().clone()),
                duration_ms: 5000,
            },
        });
        let original = doc.schedule.calendar.clone();
        let mut browser = Browser::default();
        browser.select(&doc, 0);
        let ctx = egui::Context::default();
        for language in Language::ALL {
            let lang = I18n::new(language);
            for width in [190., 320., 400., 696.] {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = egui::vec2(7., 7.);
                    ui.spacing_mut().button_padding = egui::vec2(8., 5.);
                    let rect = ui
                        .scope(|ui| show(ui, &mut doc, &mut browser, &lang))
                        .response
                        .rect;
                    assert!(rect.width() <= width + 1., "{language:?} {width} {rect:?}");
                });
            }
        }
        assert_eq!(doc.schedule.calendar, original);
    }
}
