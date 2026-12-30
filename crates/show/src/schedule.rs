use crate::{Project, playback::Interrupt};
use pixel_timeline::{
    Cue, Days, LocalMinute, Playlist, ScheduleRow, Target, Weekday, compile_program,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod football;
pub use football::MatchSchedule;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sources {
    pub football: bool,
    pub twitch: bool,
    pub tipeee: bool,
    pub streamelements: bool,
    pub youtube: bool,
    pub streamlabs: bool,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            football: true,
            twitch: true,
            tipeee: true,
            streamelements: true,
            youtube: true,
            streamlabs: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timed {
    pub cue: Cue,
    pub days: Days,
    pub minute: u16,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEvent {
    pub at: String,
    pub yearly: bool,
    pub protect: bool,
    pub enabled: bool,
    pub cue: Cue,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calendar: Vec<CalendarEvent>,
    pub base: Vec<Cue>,
    pub timed: Vec<Timed>,
    pub repeat: bool,
    pub enabled: bool,
    pub startup: bool,
    pub sources: Sources,
    pub football: MatchSchedule,
}

impl Schedule {
    pub(crate) fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn cues(&self) -> impl Iterator<Item = &Cue> {
        self.base
            .iter()
            .chain(self.calendar.iter().map(|event| &event.cue))
            .chain(self.timed.iter().map(|r| &r.cue))
    }

    pub fn references(&self, scene: &str) -> bool {
        self.cues()
            .any(|c| matches!(&c.target, Target::Scene(id) if id == scene))
    }

    pub fn forget_scene(&mut self, scene: &str) {
        let keep = |cue: &Cue| !matches!(&cue.target, Target::Scene(id) if id == scene);
        self.base.retain(keep);
        self.calendar.retain(|event| keep(&event.cue));
        self.timed.retain(|row| keep(&row.cue));
    }

    pub fn matching(&self, now: LocalMinute) -> impl Iterator<Item = &Cue> {
        self.timed
            .iter()
            .filter(move |r| {
                r.enabled && r.minute == now.minute_of_day() && r.days.includes(now.weekday())
            })
            .map(|r| &r.cue)
    }

    pub(crate) fn import(
        value: &serde_json::Value,
        lists: &BTreeMap<String, Playlist>,
        warnings: &mut Vec<String>,
    ) -> Self {
        let mut schedule = Self {
            repeat: value["loop"].as_bool().unwrap_or(false),
            sources: serde_json::from_value(value["sources"].clone()).unwrap_or_default(),
            football: MatchSchedule::from_legacy(value),
            ..Default::default()
        };
        let Some(rows) = value["rows"].as_array() else {
            return schedule;
        };
        for (index, row) in rows.iter().enumerate() {
            if let Some((cue, time)) = legacy_row(row, lists) {
                if let Some((minute, days)) = time {
                    schedule.timed.push(Timed {
                        cue,
                        minute,
                        days,
                        enabled: true,
                    });
                } else {
                    schedule.base.push(cue);
                }
            } else {
                warnings.push(format!(
                    "Skipped schedule row {}. Check the playlist, day and time.",
                    index + 1
                ));
            }
        }
        if !rows.is_empty() {
            warnings.push("Schedule imported. Check the times and enable it in Schedule.".into());
        }
        schedule
    }
}

fn legacy_row(
    row: &serde_json::Value,
    lists: &BTreeMap<String, Playlist>,
) -> Option<(Cue, Option<(u16, Days)>)> {
    use Weekday::*;
    let id = row.get("playlist")?.as_str()?;
    if !lists.contains_key(id) {
        return None;
    }
    let cue = Cue {
        target: Target::Playlist(id.into()),
        duration_ms: 0,
    };
    let time = row.get("time").map_or(Some(""), |t| t.as_str())?.trim();
    if time.is_empty() {
        return Some((cue, None));
    }
    let days = match row.get("days").map_or(Some("Elke dag"), |d| d.as_str())? {
        "Elke dag" => Days::EveryDay,
        "Werkdagen" => Days::Weekdays,
        "Weekend" => Days::Weekend,
        "Maandag" => Days::On(Monday),
        "Dinsdag" => Days::On(Tuesday),
        "Woensdag" => Days::On(Wednesday),
        "Donderdag" => Days::On(Thursday),
        "Vrijdag" => Days::On(Friday),
        "Zaterdag" => Days::On(Saturday),
        "Zondag" => Days::On(Sunday),
        _ => return None,
    };
    let parsed = ScheduleRow::new(id, time, days).ok()?.time()?;
    let (h, m) = parsed.split_once(':')?;
    Some((
        cue,
        Some((h.parse::<u16>().ok()? * 60 + m.parse::<u16>().ok()?, days)),
    ))
}

#[derive(Debug, Default)]
pub struct Batch {
    pub items: Vec<Cue>,
    pub errors: Vec<String>,
}

impl Project {
    pub fn compile_rows<'a>(&self, rows: impl IntoIterator<Item = &'a Cue>) -> Batch {
        let mut batch = Batch::default();
        let mut lists = std::borrow::Cow::Borrowed(&self.playlists);
        let mut names = Vec::new();
        for (index, cue) in rows.into_iter().enumerate() {
            if index >= 5000 {
                batch
                    .errors
                    .push(pixel_timeline::CompileError::TooManyCues.to_string());
                break;
            }
            match &cue.target {
                Target::Playlist(id) => names.push(id.clone()),
                Target::Scene(id) => {
                    if !self.scenes.contains_key(id) {
                        batch.errors.push(format!("Missing scene {id}"));
                        continue;
                    }
                    let mut key = format!("\0scene{index}");
                    while lists.contains_key(&key) {
                        key.push('_')
                    }
                    lists.to_mut().insert(
                        key.clone(),
                        Playlist {
                            items: vec![cue.clone()],
                            ..Default::default()
                        },
                    );
                    names.push(key);
                }
            }
        }
        let program = compile_program(&lists, names.iter().map(String::as_str), false);
        for (name, error) in program.failures {
            batch.errors.push(if name.starts_with('\0') {
                error.to_string()
            } else {
                format!("{name}: {error}")
            });
        }
        batch.items = program
            .sequence
            .items()
            .iter()
            .map(|clip| Cue {
                target: Target::Scene(clip.scene_id.clone()),
                duration_ms: clip.duration_ms.max(100),
            })
            .collect();
        batch
    }

    pub fn rotation(&self, label: &str) -> (Option<Self>, Vec<String>) {
        let Batch { items, errors } = self.compile_rows(&self.schedule.base);
        if items.is_empty() {
            return (None, errors);
        }
        let mut project = self.clone();
        project.selected = label.into();
        while project.playlists.contains_key(&project.selected) {
            project.selected.push(' ')
        }
        project.playlists.insert(
            project.selected.clone(),
            Playlist {
                items,
                looped: self.schedule.repeat,
                ..Default::default()
            },
        );
        (Some(project), errors)
    }

    pub fn inserts(&self, batch: Batch) -> anyhow::Result<Vec<Interrupt>> {
        let mut total = 0usize;
        let mut sizes = BTreeMap::new();
        batch
            .items
            .into_iter()
            .map(|cue| {
                let Target::Scene(id) = cue.target else {
                    anyhow::bail!("Expected a compiled scene")
                };
                let scene = self.resolved_scene(&id)?;
                let bytes = *sizes
                    .entry(id)
                    .or_insert_with(|| serde_json::to_vec(&scene).map_or(usize::MAX, |v| v.len()));
                total = total.saturating_add(bytes);
                anyhow::ensure!(total <= 32 * 1024 * 1024, "Scheduled scenes exceed 32 MiB");
                Ok(Interrupt {
                    scene: scene.into_owned(),
                    duration_ms: cue.duration_ms,
                    slot: None,
                })
            })
            .collect()
    }
}
