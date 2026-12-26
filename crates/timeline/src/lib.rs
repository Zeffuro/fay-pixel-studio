#![forbid(unsafe_code)]

mod schedule;
mod transport;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub use schedule::{Days, LocalMinute, ScheduleRow, Scheduler, Weekday};
pub use transport::{AlertPolicy, PlaybackKind, Position, Transport};

const MAX_DEPTH: usize = 12;
pub const MAX_CUES: usize = 5000;
const MAX_MS: u64 = 3_600_000;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Playlist {
    pub items: Vec<Cue>,
    #[serde(default)]
    pub looped: bool,
    #[serde(default)]
    pub limit_ms: u64,
    #[serde(default, skip_serializing_if = "pixel_core::Transition::is_default")]
    pub transition: pixel_core::Transition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cue {
    pub target: Target,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Scene(String),
    Playlist(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub scene_id: String,
    pub duration_ms: u64,
    capped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sequence {
    items: Vec<Clip>,
    duration_ms: u64,
    looped: bool,
}

impl Sequence {
    pub fn items(&self) -> &[Clip] {
        &self.items
    }

    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    pub fn looped(&self) -> bool {
        self.looped
    }

    pub fn with_looped(mut self, looped: bool) -> Self {
        self.looped = looped;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileError {
    MissingPlaylist(String),
    Cycle(Vec<String>),
    TooDeep,
    TooManyCues,
    ExpansionLimit,
    EmptyPlaylist,
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingPlaylist(id) => write!(f, "Missing playlist: {id}"),
            Self::Cycle(path) => write!(f, "Circular playlist: {}", path.join(" → ")),
            Self::TooDeep => write!(f, "At most {MAX_DEPTH} playlist levels are allowed"),
            Self::TooManyCues => write!(f, "At most {MAX_CUES} cues are allowed"),
            Self::ExpansionLimit => f.write_str("Playlist expansion exceeds the processing budget"),
            Self::EmptyPlaylist => f.write_str("Empty playlist"),
        }
    }
}

impl std::error::Error for CompileError {}

pub fn compile(lists: &BTreeMap<String, Playlist>, id: &str) -> Result<Sequence, CompileError> {
    let looped = lists.get(id).is_some_and(|p| p.looped);
    Compiler::new(lists).compile(id, looped)
}

pub fn compile_once(
    lists: &BTreeMap<String, Playlist>,
    id: &str,
) -> Result<Sequence, CompileError> {
    Compiler::new(lists).compile(id, false)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub sequence: Sequence,
    pub failures: Vec<(String, CompileError)>,
}

pub fn compile_program<'a>(
    lists: &BTreeMap<String, Playlist>,
    ids: impl IntoIterator<Item = &'a str>,
    looped: bool,
) -> Program {
    let mut compiler = Compiler::new(lists);
    let mut sequence = Sequence {
        items: Vec::new(),
        duration_ms: 0,
        looped,
    };
    let mut failures = Vec::new();
    for (index, id) in ids.into_iter().enumerate() {
        if index >= MAX_CUES {
            failures.push((id.to_owned(), CompileError::TooManyCues));
            break;
        }
        let repeat = lists.get(id).is_some_and(|p| p.looped);
        match compiler.compile(id, repeat) {
            Err(CompileError::ExpansionLimit) => {
                failures.push((id.to_owned(), CompileError::ExpansionLimit));
                break;
            }
            Err(error) => failures.push((id.to_owned(), error)),
            Ok(row) if row.items.is_empty() => {
                failures.push((id.to_owned(), CompileError::EmptyPlaylist))
            }
            Ok(row) if sequence.items.len() + row.items.len() > MAX_CUES => {
                failures.push((id.to_owned(), CompileError::TooManyCues));
            }
            Ok(row) => {
                sequence.duration_ms += row.duration_ms;
                sequence.items.extend(row.items);
            }
        }
    }
    Program { sequence, failures }
}

struct Compiler<'a> {
    lists: &'a BTreeMap<String, Playlist>,
    work_left: usize,
    id_bytes_left: usize,
}

#[derive(Clone, Copy)]
struct PendingClip<'a> {
    id: &'a str,
    duration_ms: u64,
    capped: bool,
}

impl<'a> Compiler<'a> {
    fn new(lists: &'a BTreeMap<String, Playlist>) -> Self {
        Self {
            lists,
            work_left: MAX_DEPTH * MAX_CUES * 3,
            id_bytes_left: 8 * 1024 * 1024,
        }
    }

    fn compile(&mut self, id: &str, looped: bool) -> Result<Sequence, CompileError> {
        let clips = self.expand(id, None, looped, &mut Vec::new())?;
        let mut items = Vec::with_capacity(clips.len());
        let mut duration_ms = 0;
        for clip in clips {
            self.spend_id(clip.id)?;
            duration_ms += clip.duration_ms;
            items.push(Clip {
                scene_id: clip.id.to_owned(),
                duration_ms: clip.duration_ms,
                capped: clip.capped,
            });
        }
        Ok(Sequence {
            items,
            duration_ms,
            looped,
        })
    }

    fn spend(&mut self, work: usize) -> Result<(), CompileError> {
        self.work_left = self
            .work_left
            .checked_sub(work)
            .ok_or(CompileError::ExpansionLimit)?;
        Ok(())
    }

    fn spend_id(&mut self, id: &str) -> Result<(), CompileError> {
        self.id_bytes_left = self
            .id_bytes_left
            .checked_sub(id.len())
            .ok_or(CompileError::ExpansionLimit)?;
        Ok(())
    }

    fn expand(
        &mut self,
        id: &str,
        cap: Option<u64>,
        repeat: bool,
        path: &mut Vec<&'a str>,
    ) -> Result<Vec<PendingClip<'a>>, CompileError> {
        self.spend_id(id)?;
        if path.contains(&id) {
            let mut cycle: Vec<_> = path.iter().map(|name| (*name).to_owned()).collect();
            cycle.push(id.to_owned());
            return Err(CompileError::Cycle(cycle));
        }
        let (key, playlist) = self
            .lists
            .get_key_value(id)
            .ok_or_else(|| CompileError::MissingPlaylist(id.to_owned()))?;
        if path.len() == MAX_DEPTH {
            return Err(CompileError::TooDeep);
        }
        path.push(key);
        // Even a graph of empty playlists can branch exponentially without emitting any cues.
        self.spend(playlist.items.len())?;
        let mut clips = Vec::new();
        for cue in &playlist.items {
            let duration_ms = cue.duration_ms.clamp(100, MAX_MS);
            match &cue.target {
                Target::Scene(id) => clips.push(PendingClip {
                    id,
                    duration_ms,
                    capped: cap.is_some() || playlist.limit_ms > 0,
                }),
                Target::Playlist(child) => {
                    let nested = self.expand(child, Some(duration_ms), repeat, path)?;
                    self.spend(nested.len())?;
                    clips.extend(nested);
                }
            }
            if clips.len() > MAX_CUES {
                return Err(CompileError::TooManyCues);
            }
        }
        path.pop();
        let mut left = cap.unwrap_or(playlist.limit_ms.min(MAX_MS));
        if left == 0 || clips.is_empty() {
            return Ok(clips);
        }
        let mut result = Vec::new();
        for mut clip in clips.iter().copied().cycle() {
            if result.len() == MAX_CUES {
                return Err(CompileError::TooManyCues);
            }
            self.spend(1)?;
            clip.duration_ms = clip.duration_ms.min(left);
            left -= clip.duration_ms;
            result.push(clip);
            if left == 0 || (!repeat && result.len() == clips.len()) {
                break;
            }
        }
        Ok(result)
    }
}
