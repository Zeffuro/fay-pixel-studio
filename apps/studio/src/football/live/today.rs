use super::{I18n, Ui, egui, feed};
use chrono::{DateTime, Local, NaiveDate, NaiveTime};
use pixel_show::{Project, playback::Snapshot};
use pixel_timeline::{Cue, LocalMinute, Target};
use std::collections::HashSet;

struct Row<'a> {
    time: Option<NaiveTime>,
    label: Option<&'static str>,
    title: &'a str,
    away: Option<&'a str>,
}

fn rows<'a>(doc: &'a Project, report: &'a feed::Report, day: NaiveDate) -> Vec<Row<'a>> {
    let schedule = &doc.schedule;
    let name = |cue: &'a Cue| match &cue.target {
        Target::Playlist(id) => id.as_str(),
        Target::Scene(id) => doc
            .scenes
            .get(id)
            .map_or(id.as_str(), |scene| scene.name.as_str()),
    };
    let mut list = Vec::new();
    for cue in &schedule.base {
        list.push(Row {
            time: None,
            label: None,
            title: name(cue),
            away: None,
        });
    }
    if schedule.enabled {
        let weekday = LocalMinute::new(day.to_epoch_days(), 0, 0)
            .unwrap()
            .weekday();
        for item in &schedule.timed {
            if item.enabled
                && item.days.includes(weekday)
                && let Some(at) =
                    NaiveTime::from_num_seconds_from_midnight_opt(u32::from(item.minute) * 60, 0)
            {
                list.push(Row {
                    time: Some(at),
                    label: None,
                    title: name(&item.cue),
                    away: None,
                });
            }
        }
    }
    let mut seen = HashSet::new();
    for game in report.rows.iter().filter_map(|row| row.game.as_ref()) {
        if !seen.insert(&game.id) || game.kickoff_unix <= 0 {
            continue;
        }
        let mut add = |before: u32, key| {
            let Some(at) = DateTime::from_timestamp(game.kickoff_unix - i64::from(before), 0)
            else {
                return;
            };
            let local = at.with_timezone(&Local);
            if local.date_naive() == day {
                list.push(Row {
                    time: Some(local.time()),
                    label: Some(key),
                    title: &game.home,
                    away: Some(&game.away),
                });
            }
        };
        if !game.finished
            && !game.live
            && !matches!(game.status.as_str(), "STATUS_SCHEDULED" | "STATUS_DELAYED")
        {
            continue;
        }
        if schedule.football.enabled && schedule.sources.football {
            let (lead, hold, _) = schedule.football.timing();
            if lead > hold {
                add(lead, "live-countdown");
            }
            if hold > 0 {
                add(hold, "live-scoreboard");
            }
        }
        add(0, "live-kickoff");
    }
    list.sort_by_key(|row| row.time);
    list
}

pub(super) fn show(
    ui: &mut Ui,
    lang: &I18n,
    doc: &Project,
    report: &feed::Report,
    status: &Snapshot,
) {
    ui.collapsing(lang.t("live-day"), |ui| {
        let now = Local::now();
        ui.label(format!(
            "{}  {}",
            lang.t("schedule-local"),
            now.format("%d-%m-%Y  %H:%M")
        ));
        if status.playing {
            ui.strong(status.event.as_ref().unwrap_or(&status.scene));
        }
        let list = rows(doc, report, now.date_naive());
        if list.is_empty() {
            ui.weak(lang.t("live-none"));
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("football-today")
            .max_height(190.)
            .show_rows(
                ui,
                ui.text_style_height(&egui::TextStyle::Body),
                list.len(),
                |ui, range| {
                    for row in &list[range] {
                        let when = row.time.map_or_else(
                            || lang.t("schedule-base"),
                            |time| time.format("%H:%M:%S").to_string(),
                        );
                        let title = match (row.label, row.away) {
                            (Some(key), Some(away)) => {
                                format!("{}  {} - {away}", lang.t(key), row.title)
                            }
                            _ => row.title.to_owned(),
                        };
                        ui.add(egui::Label::new(format!("{when}    {title}")).truncate())
                            .on_hover_text(title);
                    }
                },
            );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_football::live::Fixture;
    use pixel_show::schedule::Timed;
    use pixel_timeline::{Days, Weekday};

    #[test]
    fn local_times_include_lead_across_midnight_and_one_row_per_shared_fixture() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let at = day
            .and_hms_opt(0, 3, 0)
            .unwrap()
            .and_local_timezone(Local)
            .earliest()
            .unwrap();
        let game = Fixture {
            id: "1".into(),
            kickoff_unix: at.timestamp(),
            status: "STATUS_SCHEDULED".into(),
            ..Default::default()
        };
        let report = feed::Report {
            rows: vec![
                feed::Row {
                    game: Some(game),
                    ..Default::default()
                };
                2
            ],
            ..Default::default()
        };
        let mut doc = Project::default();
        let cue = Cue {
            target: Target::Playlist("Main".into()),
            duration_ms: 0,
        };
        doc.schedule.base.push(cue.clone());
        doc.schedule.football.enabled = true;
        doc.schedule.enabled = true;
        for (days, enabled) in [
            (Days::Weekend, true),
            (Days::On(Weekday::Friday), true),
            (Days::EveryDay, false),
        ] {
            doc.schedule.timed.push(Timed {
                cue: cue.clone(),
                minute: 2,
                days,
                enabled,
            });
        }
        let today = rows(&doc, &report, day);
        assert_eq!(today.len(), 4);
        assert!(today[0].time.is_none());
        assert_eq!(today[1].label, Some("live-scoreboard"));
        assert_eq!(today[2].title, "Main");
        assert_eq!(today[3].label, Some("live-kickoff"));
        assert_eq!(
            rows(&doc, &report, day.pred_opt().unwrap())[1].label,
            Some("live-countdown")
        );
        doc.schedule.enabled = false;
        doc.schedule.sources.football = false;
        assert_eq!(rows(&doc, &report, day).len(), 2);
    }
}
