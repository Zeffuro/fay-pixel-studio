use super::{
    calendar::parse,
    panel::{day_key, name},
    planner::{Entry, Month, Row},
};
use crate::{I18n, Project, theme};
use chrono::{Datelike, Duration, Local, Months, NaiveDate, NaiveDateTime, Timelike};
use eframe::egui::{self, RichText, Ui};

#[derive(Default)]
pub(super) struct Browser {
    pub date: Option<NaiveDate>,
    editing: Option<(usize, pixel_show::schedule::CalendarEvent)>,
    pub reveal: bool,
    month: Option<Month>,
    extra: usize,
}

impl Browser {
    pub fn select(&mut self, doc: &Project, index: usize) {
        self.open(doc, index);
        if let Some(at) = parse(&doc.schedule.calendar[index].at) {
            self.date = Some(at.date());
        } else {
            self.date.get_or_insert_with(|| Local::now().date_naive());
        }
    }

    fn open(&mut self, doc: &Project, index: usize) {
        self.remember(doc, index);
        self.reveal = true;
    }

    pub fn remember(&mut self, doc: &Project, index: usize) {
        self.editing = Some((index, doc.schedule.calendar[index].clone()));
    }

    pub fn current(&self) -> Option<usize> {
        self.editing.as_ref().map(|(i, _)| *i)
    }

    pub fn close(&mut self) {
        self.editing = None;
        self.reveal = false;
    }

    pub fn new_time(&self, now: NaiveDateTime) -> NaiveDateTime {
        let next = now + Duration::minutes(5);
        let date = self.date.unwrap_or(now.date());
        if date == now.date() && next.date() != date {
            date.and_hms_opt(23, 59, 59).unwrap()
        } else {
            date.and_hms_opt(next.hour(), next.minute(), 0).unwrap()
        }
    }

    pub fn show(&mut self, ui: &mut Ui, doc: &Project, lang: &I18n) -> Option<usize> {
        if let Some((index, original)) = &self.editing
            && doc.schedule.calendar.get(*index) != Some(original)
        {
            self.close();
        }
        let today = Local::now().date_naive();
        let mut date = self.date.unwrap_or(today);
        navigation(ui, &mut date, today, lang);
        let month = Month::get(&mut self.month, doc, date);
        let mut picked = None;
        if ui.available_width() >= 655. {
            ui.columns(2, |cols| {
                grid(&mut cols[0], month, &mut date, today, lang);
                picked = agenda(&mut cols[1], month, date, doc, lang, &mut self.extra);
            });
        } else {
            grid(ui, month, &mut date, today, lang);
            picked = agenda(ui, month, date, doc, lang, &mut self.extra);
        }
        if self.date != Some(date) {
            self.date = Some(date);
            self.close();
            self.extra = 0;
        }
        match picked {
            Some(Row::Event(i)) => self.open(doc, i),
            Some(Row::Timed(i)) => return Some(i),
            None => (),
        }
        let rows = &doc.schedule.calendar;
        if rows.is_empty() {
            self.close();
            return None;
        }
        ui.separator();
        let label = |i: usize| {
            let row = &rows[i];
            format!("#{}   {}    {}", i + 1, row.at, name(doc, &row.cue.target))
        };
        let current = self.current();
        let title = current
            .map(label)
            .unwrap_or_else(|| format!("{}  ({})", lang.t("calendar-all"), rows.len()));
        egui::ComboBox::from_id_salt("calendar-rows")
            .selected_text(title)
            .width(ui.available_width())
            .truncate()
            .show_ui(ui, |ui| {
                for i in 0..rows.len() {
                    if ui
                        .add(egui::Button::selectable(current == Some(i), label(i)).truncate())
                        .clicked()
                    {
                        self.select(doc, i);
                    }
                }
            });
        None
    }
}

fn navigation(ui: &mut Ui, date: &mut NaiveDate, today: NaiveDate, lang: &I18n) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        let prev = date
            .checked_sub_months(Months::new(1))
            .filter(|d| d.year() >= 1970);
        let next = date
            .checked_add_months(Months::new(1))
            .filter(|d| d.year() <= 9999);
        if ui
            .add_enabled(prev.is_some(), egui::Button::new("◀"))
            .on_hover_text(lang.t("calendar-prev"))
            .clicked()
        {
            *date = prev.unwrap();
        }
        let mut year = date.year();
        if ui
            .add(
                egui::DragValue::new(&mut year)
                    .range(1970..=9999)
                    .update_while_editing(false),
            )
            .changed()
        {
            *date = date
                .with_year(year)
                .unwrap_or_else(|| date.with_day(28).unwrap().with_year(year).unwrap());
        }
        let months = lang.t("calendar-months");
        let labels: Vec<_> = months.split_whitespace().collect();
        let mut month = date.month0() as usize;
        if egui::ComboBox::from_id_salt("calendar-month")
            .width(100.)
            .truncate()
            .show_index(ui, &mut month, labels.len(), |i| labels[i])
            .changed()
        {
            let first = date.with_day(1).unwrap().with_month0(month as u32).unwrap();
            let last = (first + Months::new(1)).pred_opt().unwrap();
            *date = first.with_day(date.day()).unwrap_or(last);
        }
        if ui
            .add_enabled(next.is_some(), egui::Button::new("▶"))
            .on_hover_text(lang.t("calendar-next"))
            .clicked()
        {
            *date = next.unwrap();
        }
        if ui.button(lang.t("live-today")).clicked() {
            *date = today;
        }
    });
}

fn grid(ui: &mut Ui, month: &Month, date: &mut NaiveDate, today: NaiveDate, lang: &I18n) {
    let first = date.with_day(1).unwrap();
    let offset = first.weekday().num_days_from_monday() as usize;
    let width = ((ui.available_width() - 12.) / 7.).floor().max(1.);
    let accent = theme::accent(ui);
    let warning = ui.visuals().warn_fg_color;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(2., 2.);
        ui.spacing_mut().button_padding = egui::vec2(1., 1.);
        ui.horizontal(|ui| {
            for day in lang.t("calendar-week").split_whitespace() {
                ui.add_sized(
                    [width, 18.],
                    egui::Label::new(RichText::new(day).small().weak()).truncate(),
                );
            }
        });
        for week in 0..(month.days.len() + offset).div_ceil(7) {
            ui.horizontal(|ui| {
                for column in 0..7 {
                    let slot = 7 * week + column;
                    if slot < offset {
                        ui.allocate_space(egui::vec2(width, 28.));
                        continue;
                    }
                    let Some(day) = month.days.get(slot - offset) else {
                        break;
                    };
                    let at = first + Duration::days((slot - offset) as i64);
                    let mut text = at.day().to_string();
                    if width >= 45. && day.count != 0 {
                        text.push_str(&format!(" · {}", day.count));
                    }
                    let mut title = RichText::new(text);
                    if day.conflict {
                        title = title.color(warning).strong();
                    } else if day.active {
                        title = title.color(accent).strong();
                    }
                    let mut button = egui::Button::selectable(*date == at, title).truncate();
                    if at == today {
                        button = button.stroke((1., accent));
                    }
                    let response = ui.add_sized([width, 28.], button);
                    if day.count != 0 {
                        let color = if day.conflict {
                            warning
                        } else if day.active {
                            accent
                        } else {
                            ui.visuals().weak_text_color()
                        };
                        let rect = response.rect.shrink(3.);
                        ui.painter()
                            .hline(rect.x_range(), rect.bottom(), (2., color));
                    }
                    if response.clicked() {
                        *date = at;
                    }
                    response.on_hover_ui(|ui| {
                        ui.strong(format!("{at}  ·  {}", day.count));
                        if day.conflict {
                            ui.colored_label(warning, lang.t("calendar-overlap"));
                        }
                    });
                }
            });
        }
    });
}

fn summary(doc: &Project, lang: &I18n, date: NaiveDate, entry: Entry) -> String {
    let kind = match entry.row {
        Row::Event(i) => {
            let row = &doc.schedule.calendar[i];
            let key = if !row.enabled {
                "calendar-draft"
            } else if row.yearly {
                "calendar-repeat"
            } else {
                "calendar-title"
            };
            format!("{} #{}", lang.t(key), i + 1)
        }
        Row::Timed(i) => format!("{} #{}", lang.t(day_key(doc.schedule.timed[i].days)), i + 1),
    };
    let time = |at: chrono::DateTime<Local>| {
        at.format(if at.date_naive() == date {
            "%H:%M:%S"
        } else {
            "%m-%d %H:%M:%S"
        })
        .to_string()
    };
    let title = name(doc, &entry.row.cue(doc).target);
    format!(
        "{} – {}   {kind}   ·   {title}",
        time(entry.start),
        time(entry.end)
    )
}

fn agenda(
    ui: &mut Ui,
    month: &Month,
    date: NaiveDate,
    doc: &Project,
    lang: &I18n,
    extra: &mut usize,
) -> Option<Row> {
    let day = month.days[date.day0() as usize];
    ui.strong(format!("{date}  ·  {}", day.count));
    if day.count == 0 {
        ui.weak(lang.t("calendar-empty"));
        return None;
    }
    if day.conflict {
        ui.colored_label(ui.visuals().warn_fg_color, lang.t("calendar-overlap"));
    }
    let mut picked = None;
    for (entry, conflict) in month.agenda(date).into_iter().take(6 + *extra) {
        let label = summary(doc, lang, date, entry);
        let mut title = RichText::new(&label);
        if conflict {
            title = RichText::new(format!("!  {label}")).color(ui.visuals().warn_fg_color);
        } else if !entry.enabled {
            title = title.weak();
        }
        let button = egui::Button::new("").left_text(title).truncate();
        if ui
            .add_sized([ui.available_width(), 25.], button)
            .on_hover_text(label)
            .clicked()
        {
            picked = Some(entry.row);
        }
    }
    if day.count > 6 + *extra && ui.button(lang.t("preflight-more")).clicked() {
        *extra += 20;
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;
    use pixel_show::schedule::CalendarEvent;
    use pixel_timeline::{Cue, Target};

    #[test]
    fn late_add_stays_on_the_selected_day_and_invalid_import_keeps_focus() {
        let mut browser = Browser::default();
        let now = parse("2027-12-31 23:58:46").unwrap();
        assert_eq!(browser.new_time(now), parse("2027-12-31 23:59:59").unwrap());
        let mut doc = Project::default();
        doc.schedule.calendar.push(CalendarEvent {
            at: "2027-02-29 12:15:00".into(),
            yearly: false,
            enabled: false,
            protect: false,
            cue: Cue {
                target: Target::Playlist(doc.selected.clone()),
                duration_ms: 0,
            },
        });
        browser.select(&doc, 0);
        let lang = I18n::new(Language::English);
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            browser.show(ui, &doc, &lang);
        });
        assert_eq!(browser.current(), Some(0));
    }

    #[test]
    fn deleting_an_earlier_event_elsewhere_does_not_redirect_the_editor() {
        let mut doc = Project::default();
        for day in 1..=3 {
            doc.schedule.calendar.push(CalendarEvent {
                at: format!("2027-01-0{day} 10:00:00"),
                enabled: false,
                yearly: false,
                protect: false,
                cue: Cue {
                    target: Target::Playlist(doc.selected.clone()),
                    duration_ms: 0,
                },
            });
        }
        let mut browser = Browser::default();
        browser.select(&doc, 1);
        doc.schedule.calendar.remove(0);
        let lang = I18n::new(Language::English);
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            browser.show(ui, &doc, &lang);
        });
        assert_eq!(browser.current(), None);
        assert_eq!(browser.date, NaiveDate::from_ymd_opt(2027, 1, 2));
    }

    #[test]
    fn month_navigation_and_agenda_clicks_choose_the_underlying_rows() {
        use crate::test_ui::{primary_click, visible};
        use pixel_show::schedule::Timed;
        let mut doc = Project::default();
        let id = doc.add_scene(
            pixel_core::Scene {
                name: "Midnight".into(),
                layers: vec![],
            },
            120_000,
        );
        let cue = Cue {
            target: Target::Scene(id),
            duration_ms: 120_000,
        };
        doc.schedule.calendar.push(CalendarEvent {
            at: "2026-12-31 23:59:00".into(),
            yearly: true,
            enabled: true,
            protect: true,
            cue: cue.clone(),
        });
        doc.schedule.timed.push(Timed {
            cue,
            minute: 0,
            days: pixel_timeline::Days::EveryDay,
            enabled: true,
        });
        let mut browser = Browser {
            date: NaiveDate::from_ymd_opt(2026, 12, 1),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let lang = I18n::new(Language::English);
        let mut timed = None;
        let mut draw = |events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(860.);
                    if let Some(i) = browser.show(ui, &doc, &lang) {
                        timed = Some(i);
                    }
                },
            )
        };
        let start = draw(vec![]);
        for events in primary_click(visible(&start, "▶").unwrap()) {
            draw(events);
        }
        let january = draw(vec![]);
        assert!(visible(&january, "2027-01-01").is_some());
        assert!(visible(&january, &lang.t("calendar-overlap")).is_some());
        for events in primary_click(visible(&january, "12-31 23:59:00").unwrap()) {
            draw(events);
        }
        let selected = draw(vec![]);
        assert!(visible(&selected, "2026-12-31 23:59:00").is_some());
        for events in primary_click(visible(&selected, "00:02:00").unwrap()) {
            draw(events);
        }
        assert_eq!(timed, Some(0));
        assert_eq!(browser.current(), Some(0));
        assert!(!doc.schedule.enabled);
    }

    #[test]
    fn browser_fits_dock_widths_and_uses_the_selected_day_for_new_events() {
        let mut doc = Project::default();
        let id = doc.add_scene(
            pixel_core::Scene {
                name: "Long title ".repeat(20),
                layers: vec![],
            },
            5000,
        );
        doc.schedule.calendar.push(CalendarEvent {
            at: "2028-02-29 12:15:00".into(),
            yearly: true,
            enabled: true,
            protect: false,
            cue: Cue {
                target: Target::Scene(id),
                duration_ms: 5_000,
            },
        });
        let mut browser = Browser::default();
        browser.select(&doc, 0);
        assert_eq!(
            browser.new_time(parse("2027-10-10 11:00:00").unwrap()),
            parse("2028-02-29 11:05:00").unwrap()
        );
        let ctx = egui::Context::default();
        for language in Language::ALL {
            let lang = I18n::new(language);
            assert_eq!(lang.t("calendar-week").split_whitespace().count(), 7);
            assert_eq!(lang.t("calendar-months").split_whitespace().count(), 12);
            for width in [190., 320., 410., 696.] {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = egui::vec2(6., 6.);
                    ui.spacing_mut().button_padding = egui::vec2(7., 4.);
                    let rect = ui.scope(|ui| browser.show(ui, &doc, &lang)).response.rect;
                    assert!(rect.width() <= width + 1., "{language:?} {width} {rect:?}");
                });
            }
        }
    }
}
