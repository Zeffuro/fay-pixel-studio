use super::{calendar::parse, minute};
use crate::Project;
use chrono::{DateTime, Datelike, Duration, Local, Months, NaiveDate, NaiveDateTime, TimeZone};
use pixel_show::schedule::{CalendarEvent, Timed};
use pixel_timeline::{Cue, Playlist, Target, compile};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub(crate) enum Row {
    Event(usize),
    Timed(usize),
}

impl Row {
    pub(crate) fn cue(self, doc: &Project) -> &Cue {
        match self {
            Self::Event(i) => &doc.schedule.calendar[i].cue,
            Self::Timed(i) => &doc.schedule.timed[i].cue,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Entry {
    pub row: Row,
    pub start: DateTime<Local>,
    pub end: DateTime<Local>,
    pub enabled: bool,
}

impl Entry {
    fn new(row: Row, at: NaiveDateTime, ms: Option<u64>, enabled: bool) -> Option<Self> {
        let start = Local.from_local_datetime(&at).earliest()?;
        Some(Self {
            row,
            start,
            end: start + Duration::milliseconds(ms.unwrap_or(0) as i64),
            enabled: enabled && ms.is_some(),
        })
    }

    fn on(self, date: NaiveDate) -> bool {
        self.start.date_naive() == date
            || (self.start.date_naive() < date && self.end.naive_local() > date.into())
    }

    fn overlaps(self, other: Self) -> bool {
        self.enabled && other.enabled && self.end > other.start && other.end > self.start
    }
}

fn calendar_entry(i: usize, event: &CalendarEvent, year: i32, ms: Option<u64>) -> Option<Entry> {
    let date = parse(&event.at)?;
    if !event.yearly && date.year() != year {
        return None;
    }
    Entry::new(Row::Event(i), date.with_year(year)?, ms, event.enabled)
}

fn timed_entry(i: usize, row: &Timed, day: NaiveDate, ms: u64) -> Option<Entry> {
    let at = day.and_hms_opt((row.minute / 60).into(), (row.minute % 60).into(), 0)?;
    if !row.days.includes(minute(at).weekday()) {
        return None;
    }
    Entry::new(Row::Timed(i), at, Some(ms), true)
}

#[derive(Default, Clone, Copy)]
pub(super) struct Day {
    pub count: usize,
    pub active: bool,
    pub conflict: bool,
}

pub(super) struct Month {
    first: NaiveDate,
    events: Vec<CalendarEvent>,
    timed: Vec<Timed>,
    lists: BTreeMap<String, Playlist>,
    ids: Vec<String>,
    entries: Vec<Entry>,
    pub days: Vec<Day>,
}

impl Month {
    pub fn get<'a>(cache: &'a mut Option<Self>, doc: &Project, date: NaiveDate) -> &'a Self {
        let first = date.with_day(1).unwrap();
        if cache.as_ref().is_none_or(|m| {
            m.first != first
                || m.events != doc.schedule.calendar
                || m.timed != doc.schedule.timed
                || m.lists != doc.playlists
                || !m.ids.iter().eq(doc.scenes.keys())
        }) {
            *cache = Some(Self::new(doc, first));
        }
        cache.as_ref().unwrap()
    }

    fn new(doc: &Project, first: NaiveDate) -> Self {
        let next = first + Months::new(1);
        let mut lengths = HashMap::new();
        let mut duration = |cue: &Cue| match &cue.target {
            Target::Scene(id) => doc
                .scenes
                .contains_key(id)
                .then_some(cue.duration_ms.clamp(100, 3_600_000)),
            Target::Playlist(id) => *lengths.entry(id.clone()).or_insert_with(|| {
                let seq = compile(&doc.playlists, id).ok()?;
                (!seq.items().is_empty()
                    && seq
                        .items()
                        .iter()
                        .all(|c| doc.scenes.contains_key(&c.scene_id)))
                .then(|| seq.items().iter().map(|c| c.duration_ms.max(100)).sum())
            }),
        };
        let mut entries = Vec::new();
        for (i, event) in doc.schedule.calendar.iter().take(128).enumerate() {
            let ms = duration(&event.cue);
            for year in [first.year() - 1, first.year()] {
                if let Some(entry) = calendar_entry(i, event, year, ms)
                    && entry.start.date_naive() < next
                    && (entry.start.date_naive() >= first || entry.on(first))
                {
                    entries.push(entry);
                }
            }
        }
        for (i, row) in doc
            .schedule
            .timed
            .iter()
            .enumerate()
            .filter(|(_, row)| row.enabled)
        {
            let Some(ms) = duration(&row.cue) else {
                continue;
            };
            let lookback = (ms / 86_400_000 + 1) as i64;
            let mut day = first - Duration::days(lookback);
            while day < next {
                if let Some(entry) = timed_entry(i, row, day, ms)
                    && (day >= first || entry.on(first))
                {
                    entries.push(entry);
                }
                day += Duration::days(1);
            }
        }
        entries.sort_unstable_by_key(|e| (e.start, e.row));
        let mut days = Vec::new();
        for offset in 0..(next - first).num_days() {
            let date = first + Duration::days(offset);
            let mut day = Day::default();
            let mut free = None;
            for entry in entries.iter().filter(|e| e.on(date)) {
                day.count += 1;
                if entry.enabled {
                    day.active = true;
                    day.conflict |= free.is_some_and(|end| entry.start < end);
                    free = free.max(Some(entry.end));
                }
            }
            days.push(day);
        }
        Self {
            first,
            days,
            entries,
            events: doc.schedule.calendar.clone(),
            timed: doc.schedule.timed.clone(),
            lists: doc.playlists.clone(),
            ids: doc.scenes.keys().cloned().collect(),
        }
    }

    pub fn agenda(&self, date: NaiveDate) -> Vec<(Entry, bool)> {
        let mut agenda: Vec<(Entry, bool)> = Vec::new();
        let mut longest: Option<(usize, Entry)> = None;
        for &entry in self.entries.iter().filter(|e| e.on(date)) {
            let conflict = longest.is_some_and(|(_, prev)| prev.overlaps(entry));
            if let Some((i, _)) = longest
                && conflict
            {
                agenda[i].1 = true;
            }
            if entry.enabled && longest.is_none_or(|(_, prev)| prev.end < entry.end) {
                longest = Some((agenda.len(), entry));
            }
            agenda.push((entry, conflict));
        }
        agenda
    }
}

pub(crate) fn calendar_conflicts(
    doc: &Project,
    now: DateTime<Local>,
    duration: impl Fn(&Target, u64) -> Option<u64>,
) -> Vec<(usize, Row, NaiveDateTime)> {
    let mut dated = Vec::new();
    let mut annual = Vec::new();
    for (i, event) in doc.schedule.calendar.iter().take(128).enumerate() {
        if !event.enabled {
            continue;
        }
        let Some(at) = parse(&event.at) else { continue };
        let Some(ms) = duration(&event.cue.target, event.cue.duration_ms) else {
            continue;
        };
        if event.yearly {
            annual.push((i, event, ms));
        } else if let Some(entry) = calendar_entry(i, event, at.year(), Some(ms))
            && entry.end > now
        {
            dated.push(entry);
        }
    }
    let mut recurring = Vec::new();
    // A 28-year window includes the weekday rotation of leap days outside century exceptions.
    for year in now.year() - 1..=now.year() + 28 {
        for &(i, event, ms) in &annual {
            if let Some(entry) = calendar_entry(i, event, year, Some(ms))
                && entry.end > now
            {
                recurring.push(entry);
            }
        }
    }
    let mut seen = HashSet::new();
    let mut warnings = Vec::new();
    let mut check = |a: Entry, b: Entry| {
        let Row::Event(i) = a.row else { return };
        if a.row != b.row
            && b.end > now
            && a.overlaps(b)
            && seen.insert((a.row.min(b.row), a.row.max(b.row)))
        {
            warnings.push((i, b.row, a.start.max(b.start).naive_local()));
        }
    };
    for (n, &event) in dated.iter().enumerate() {
        for &other in &dated[..n] {
            check(event, other);
        }
        let year = event.start.year();
        for &(i, row, ms) in &annual {
            for y in year - 1..=year + 1 {
                if let Some(other) = calendar_entry(i, row, y, Some(ms)) {
                    check(event, other);
                }
            }
        }
    }
    recurring.sort_by_key(|e| e.start);
    for (n, &event) in recurring.iter().enumerate() {
        for &other in recurring[n + 1..]
            .iter()
            .take_while(|e| e.start < event.end)
        {
            check(event, other);
        }
    }
    for (i, row) in doc
        .schedule
        .timed
        .iter()
        .enumerate()
        .filter(|(_, row)| row.enabled)
    {
        let Some(ms) = duration(&row.cue.target, row.cue.duration_ms) else {
            continue;
        };
        for &event in dated.iter().chain(&recurring) {
            let before = (ms / 86_400_000 + 1).min(7) as i64;
            let after = (event.end.date_naive() - event.start.date_naive())
                .num_days()
                .min(7);
            for offset in -before..=after {
                let day = event.start.date_naive() + Duration::days(offset);
                if let Some(other) = timed_entry(i, row, day, ms) {
                    check(event, other);
                }
            }
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_timeline::{Days, Weekday};

    fn event(at: &str, yearly: bool, cue: Cue) -> CalendarEvent {
        CalendarEvent {
            at: at.into(),
            yearly,
            protect: true,
            enabled: true,
            cue,
        }
    }

    fn fixture(ms: u64) -> (Project, Cue) {
        let mut doc = Project::default();
        let id = doc.add_scene(
            pixel_core::Scene {
                name: "Midnight".into(),
                layers: vec![],
            },
            ms,
        );
        (
            doc,
            Cue {
                target: Target::Scene(id),
                duration_ms: ms,
            },
        )
    }

    #[test]
    fn month_keeps_drafts_visible_but_only_flags_enabled_overlaps_across_year_end() {
        let (mut doc, cue) = fixture(60_001);
        let date = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        doc.schedule.calendar = vec![
            event(
                "2024-12-31 23:59:00",
                true,
                Cue {
                    target: Target::Playlist("Main".into()),
                    duration_ms: 0,
                },
            ),
            event("2027-01-01 00:00:00", false, cue.clone()),
            event("2026-01-01 00:00:00", false, cue.clone()),
        ];
        doc.schedule.calendar[1].enabled = false;
        doc.schedule.timed.push(Timed {
            cue,
            minute: 0,
            days: Days::On(Weekday::Friday),
            enabled: true,
        });
        let mut cache = None;
        let month = Month::get(&mut cache, &doc, date);
        assert!(month.days[0].conflict);
        assert_eq!(month.days[0].count, 3);
        assert_eq!(
            month
                .agenda(date)
                .iter()
                .map(|(e, warn)| (e.row, *warn))
                .collect::<Vec<_>>(),
            [
                (Row::Event(0), true),
                (Row::Event(1), false),
                (Row::Timed(0), true)
            ]
        );
        doc.playlist_mut().items[0].duration_ms = 60_000;
        let month = Month::get(&mut cache, &doc, date);
        assert_eq!(month.days[0].count, 2);
        assert!(!month.days[0].conflict);
        doc.schedule.calendar[1].enabled = true;
        assert!(Month::get(&mut cache, &doc, date).days[0].conflict);
        doc.schedule.timed[0].enabled = false;
        assert!(!Month::get(&mut cache, &doc, date).days[0].conflict);
    }

    #[test]
    fn leap_day_rollover_conflicts_even_if_next_leap_year_is_distant() {
        let (mut doc, cue) = fixture(61_000);
        doc.schedule.calendar = vec![
            event("2024-02-29 23:59:00", true, cue.clone()),
            event("2033-03-01 00:00:00", true, cue.clone()),
            event("bad date", true, cue),
        ];
        let nonleap = NaiveDate::from_ymd_opt(2025, 3, 1).unwrap();
        let leap = NaiveDate::from_ymd_opt(2028, 3, 1).unwrap();
        assert_eq!(Month::new(&doc, nonleap).days[0].count, 1);
        assert!(Month::new(&doc, leap).days[0].conflict);
        let warnings = calendar_conflicts(
            &doc,
            Local.from_local_datetime(&nonleap.into()).unwrap(),
            |_, ms| Some(ms),
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].2.date(), leap);
    }

    #[test]
    fn preflight_skips_elapsed_events_and_checks_future_weekdays() {
        let (mut doc, cue) = fixture(10_000);
        doc.schedule.calendar = vec![
            event("2026-12-26 10:00:00", false, cue.clone()),
            event("2027-01-01 10:00:00", true, cue.clone()),
        ];
        doc.schedule.timed.push(Timed {
            cue,
            minute: 600,
            days: Days::On(Weekday::Saturday),
            enabled: true,
        });
        let now = Local.with_ymd_and_hms(2026, 12, 26, 10, 0, 10).unwrap();
        let warnings = calendar_conflicts(&doc, now, |_, ms| Some(ms));
        assert_eq!(
            warnings,
            [(1, Row::Timed(0), parse("2028-01-01 10:00:00").unwrap())]
        );
    }

    #[test]
    fn containment_marks_every_overlapping_row_and_excludes_invalid_targets() {
        let (mut doc, cue) = fixture(240_000);
        doc.schedule.calendar = vec![
            event("2027-06-01 10:00:00", false, cue.clone()),
            event(
                "2027-06-01 10:01:00",
                false,
                Cue {
                    duration_ms: 1_000,
                    ..cue.clone()
                },
            ),
            event(
                "2027-06-01 10:02:00",
                false,
                Cue {
                    duration_ms: 500,
                    ..cue.clone()
                },
            ),
            event("2027-06-01 10:04:00", false, cue),
        ];
        let date = NaiveDate::from_ymd_opt(2027, 6, 1).unwrap();
        let mut cache = None;
        let month = Month::get(&mut cache, &doc, date);
        assert_eq!(
            month
                .agenda(date)
                .iter()
                .map(|(_, conflict)| *conflict)
                .collect::<Vec<_>>(),
            [true, true, true, false]
        );
        doc.scenes.clear();
        assert!(!Month::get(&mut cache, &doc, date).days[0].active);
    }
}
