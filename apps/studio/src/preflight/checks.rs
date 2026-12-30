use super::{Checks, Issue, Place, Project, Scene, Tab, Target};
use crate::schedule::planner::{Row, calendar_conflicts};
use pixel_timeline::{Cue, Weekday, compile};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

pub(super) fn short(value: &str) -> String {
    let mut chars = value.chars().filter(|c| !c.is_control());
    let mut label: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
        label.push('…');
    }
    label
}

fn target_name(doc: &Project, target: &Target) -> String {
    match target {
        Target::Scene(id) => short(doc.scenes.get(id).map_or(id.as_str(), |s| &s.name)),
        Target::Playlist(name) => short(name),
    }
}

pub(super) fn obs_issue(doc: &Project, target: &Target) -> Issue {
    Place::new(Tab::Broadcast, "obs-automation", target_name(doc, target)).issue("preflight-target")
}

impl Checks {
    pub(super) fn run(mut self, doc: &Project) -> Vec<Issue> {
        let mut files = HashMap::new();
        if doc.scenes.is_empty() {
            self.issues
                .push(Place::new(Tab::Scenes, "scenes", "").issue("empty"));
        }
        let mut broken = false;
        for (id, scene) in &doc.scenes {
            let label = if scene.name.trim().is_empty() {
                id
            } else {
                &scene.name
            };
            let place = Place::new(Tab::Scenes, "art-layer", short(label));
            broken |= self.layers(doc, &mut files, &place, scene, Some(id));
        }
        if !broken && doc.validate_components().is_err() {
            self.issues
                .push(Place::new(Tab::Scenes, "layers", "").issue("scene-component-invalid"));
        }
        for (place, scene) in std::mem::take(&mut self.copies) {
            self.layers(doc, &mut files, &place, &scene, None);
        }
        self.targets(doc);
        self.issues
    }

    fn layers(
        &mut self,
        doc: &Project,
        files: &mut HashMap<(String, bool), bool>,
        place: &Place,
        scene: &Scene,
        scene_id: Option<&str>,
    ) -> bool {
        let mut broken = false;
        for (i, layer) in scene.layers.iter().enumerate() {
            let text = layer.kind == "text" && layer.settings["input"] == "file";
            let reason = if layer.kind == "scene" {
                if scene_id.is_none() {
                    if let Some(copy) = &layer.component {
                        self.layers(doc, files, place, copy, None);
                        continue;
                    }
                } else if layer
                    .component_id()
                    .is_some_and(|id| doc.scenes.contains_key(id))
                {
                    continue;
                }
                broken = true;
                "preflight-target"
            } else if text
                || matches!(
                    layer.kind.as_str(),
                    "media" | crate::football::feed::ALERT_MEDIA
                )
            {
                let path = layer.settings["path"].as_str().unwrap_or_default();
                if *files
                    .entry((path.to_owned(), text))
                    .or_insert_with(|| local_file(path, text))
                {
                    continue;
                }
                "preflight-file"
            } else if !self.sources.contains(layer.kind.as_str()) {
                "missing"
            } else {
                continue;
            };
            let mut at = place.clone();
            if !at.detail.is_empty() {
                at.detail.push_str(" · ");
            }
            at.detail.push_str(&format!("#{}", scene.layers.len() - i));
            if !layer.name.trim().is_empty() {
                at.detail.push_str(&format!(" · {}", short(&layer.name)));
            }
            let mut issue = at.issue(reason);
            if reason == "preflight-file"
                && let Some(id) = scene_id
            {
                issue.link = super::Link::new(id, i, layer);
            }
            self.issues.push(issue);
        }
        broken
    }

    fn targets(&mut self, doc: &Project) {
        let mut lengths = HashMap::new();
        for (name, list) in &doc.playlists {
            if list.items.is_empty() {
                continue;
            }
            let sequence = compile(&doc.playlists, name);
            let mut invalid = false;
            for (i, cue) in list.items.iter().enumerate() {
                let missing = match &cue.target {
                    Target::Scene(id) => !doc.scenes.contains_key(id),
                    Target::Playlist(id) => {
                        doc.playlists.get(id).is_none_or(|p| p.items.is_empty())
                    }
                };
                if missing {
                    let detail = format!(
                        "{} · #{} → {}",
                        short(name),
                        i + 1,
                        target_name(doc, &cue.target)
                    );
                    self.issues.push(
                        Place::new(Tab::Playlist, "playlist", detail).issue("preflight-target"),
                    );
                    invalid = true;
                }
            }
            if invalid {
                continue;
            }
            if let Ok(seq) = sequence
                && !seq.items().is_empty()
                && seq
                    .items()
                    .iter()
                    .all(|c| doc.scenes.contains_key(&c.scene_id))
            {
                let ms: u64 = seq.items().iter().map(|c| c.duration_ms.max(100)).sum();
                lengths.insert(name.as_str(), ms);
            } else {
                self.issues.push(
                    Place::new(Tab::Playlist, "playlist", short(name)).issue("preflight-target"),
                );
            }
        }
        if !doc.playlists.contains_key(&doc.selected) {
            self.issues.push(
                Place::new(Tab::Playlist, "playlist", short(&doc.selected))
                    .issue("preflight-target"),
            );
        }
        let duration = |target: &Target, ms: u64| match target {
            Target::Scene(id) => doc
                .scenes
                .contains_key(id)
                .then_some(ms.clamp(100, 3_600_000)),
            Target::Playlist(name) => lengths.get(name.as_str()).copied(),
        };
        for target in &self.obs {
            if duration(target, 0).is_none() {
                self.issues.push(obs_issue(doc, target));
            }
        }
        let schedule = &doc.schedule;
        if schedule.startup && schedule.base.is_empty() {
            self.issues
                .push(Place::new(Tab::Schedule, "schedule-startup", "").issue("schedule-invalid"));
        }
        let invalid = |i: usize, key: &'static str, cue: &Cue| {
            let detail = format!("#{} · {}", i + 1, target_name(doc, &cue.target));
            Place::new(Tab::Schedule, key, detail).issue("schedule-invalid")
        };
        for (i, cue) in schedule.base.iter().enumerate() {
            if duration(&cue.target, cue.duration_ms).is_none() {
                self.issues.push(invalid(i, "schedule-base", cue));
            }
        }
        for (i, row) in schedule.calendar.iter().enumerate() {
            if crate::schedule::calendar::parse(&row.at).is_none() {
                self.issues.push(
                    Place::new(
                        Tab::Schedule,
                        "calendar-title",
                        format!("#{} · {}", i + 1, row.at),
                    )
                    .issue("preflight-target"),
                );
            } else if duration(&row.cue.target, row.cue.duration_ms).is_none() {
                self.issues.push(invalid(i, "calendar-title", &row.cue));
            }
        }
        let mut events = Vec::new();
        for (i, row) in schedule.timed.iter().enumerate() {
            let Some(ms) = duration(&row.cue.target, row.cue.duration_ms) else {
                self.issues.push(invalid(i, "schedule-times", &row.cue));
                continue;
            };
            if row.minute >= 1440 {
                self.issues.push(
                    Place::new(Tab::Schedule, "schedule-local", format!("#{}", i + 1))
                        .issue("preflight-target"),
                );
            } else if schedule.enabled && row.enabled {
                for (d, day) in DAYS.into_iter().enumerate() {
                    if row.days.includes(day) {
                        let time = (d as u64 * 1440 + u64::from(row.minute)) * 60_000;
                        events.push((time, i, ms));
                    }
                }
            }
        }
        self.overlaps(doc, events);
        if schedule.enabled {
            for (i, other, at) in calendar_conflicts(doc, chrono::Local::now(), duration) {
                let (topic, j) = match other {
                    Row::Event(j) => ("calendar-title", j),
                    Row::Timed(j) => ("calendar-timed", j),
                };
                let pair = format!(
                    "{} · #{} {} / #{} {}",
                    at.format("%Y-%m-%d %H:%M:%S"),
                    i + 1,
                    target_name(doc, &schedule.calendar[i].cue.target),
                    j + 1,
                    target_name(doc, &other.cue(doc).target),
                );
                self.issues
                    .push(Place::new(Tab::Schedule, topic, pair).issue("calendar-overlap"));
            }
        }
    }

    fn overlaps(&mut self, doc: &Project, mut events: Vec<(u64, usize, u64)>) {
        const WEEK: u64 = 7 * 1440 * 60_000;
        events.sort_unstable();
        let mut warned = HashSet::new();
        let mut free = 0;
        let mut previous = 0;
        // A second pass catches Sunday queues that spill into Monday.
        for offset in [0, WEEK] {
            for &(at, i, ms) in &events {
                let start = at + offset;
                if start < free && warned.insert((previous, i)) {
                    let row = &doc.schedule.timed[i];
                    let pair = format!(
                        "#{} → #{} · {:02}:{:02}",
                        previous + 1,
                        i + 1,
                        row.minute / 60,
                        row.minute % 60
                    );
                    self.issues.push(
                        Place::new(Tab::Schedule, "schedule-times", pair)
                            .issue("preflight-overlap"),
                    );
                }
                free = free.max(start) + ms;
                previous = i;
            }
        }
    }
}

const DAYS: [Weekday; 7] = [
    Weekday::Monday,
    Weekday::Tuesday,
    Weekday::Wednesday,
    Weekday::Thursday,
    Weekday::Friday,
    Weekday::Saturday,
    Weekday::Sunday,
];

fn local_file(raw: &str, text: bool) -> bool {
    if raw.trim().is_empty() || raw.replace('\\', "/").starts_with("//") || raw.contains("://") {
        return false;
    }
    let Ok(path) = std::path::absolute(Path::new(raw)) else {
        return false;
    };
    if text
        && !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("txt"))
    {
        return false;
    }
    #[cfg(windows)]
    {
        use std::{
            os::windows::fs::MetadataExt,
            path::{Component, Prefix},
        };
        if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        {
            return false;
        }
        for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            if !part
                .symlink_metadata()
                .is_ok_and(|m| m.file_attributes() & 0x400 == 0)
            {
                return false;
            }
        }
    }
    path.symlink_metadata().is_ok_and(|m| {
        m.is_file()
            && if text {
                m.len() <= 64 * 1024
            } else {
                (1..=64 * 1024 * 1024).contains(&m.len())
            }
    })
}

#[test]
fn calendar_preflight_reports_dated_yearly_and_timed_overlaps_only_when_armed() {
    use pixel_show::schedule::{CalendarEvent, Timed};
    use pixel_timeline::Days;
    let mut doc = Project::default();
    let id = doc.add_scene(
        Scene {
            name: "Intro".into(),
            layers: vec![],
        },
        60_001,
    );
    let at = |date: &str, yearly| CalendarEvent {
        at: date.into(),
        yearly,
        protect: true,
        enabled: true,
        cue: Cue {
            target: Target::Playlist("Main".into()),
            duration_ms: 0,
        },
    };
    doc.schedule.calendar = vec![
        at("2051-01-01 00:00:00", false),
        at("2025-12-31 23:59:00", true),
    ];
    doc.schedule.timed.push(Timed {
        minute: 1439,
        days: Days::EveryDay,
        enabled: true,
        cue: Cue {
            target: Target::Scene(id),
            duration_ms: 60_001,
        },
    });
    let count = |doc: &Project| {
        Checks::default()
            .run(doc)
            .into_iter()
            .filter(|issue| issue.reason == "calendar-overlap")
            .count()
    };
    assert_eq!(count(&doc), 0);
    doc.schedule.enabled = true;
    assert_eq!(count(&doc), 3);
    doc.schedule.calendar[1].enabled = false;
    assert_eq!(count(&doc), 1);
    doc.schedule.timed[0].cue.duration_ms = 60_000;
    assert_eq!(count(&doc), 0);
}
