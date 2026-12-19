use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Days {
    EveryDay,
    Weekdays,
    Weekend,
    On(Weekday),
}

impl Days {
    pub fn includes(self, day: Weekday) -> bool {
        let weekend = matches!(day, Weekday::Saturday | Weekday::Sunday);
        match self {
            Self::EveryDay => true,
            Self::Weekdays => !weekend,
            Self::Weekend => weekend,
            Self::On(weekday) => weekday == day,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct Clock(u16);

impl Clock {
    fn new(hour: u8, minute: u8) -> Option<Self> {
        (hour < 24 && minute < 60).then_some(Self(u16::from(hour) * 60 + u16::from(minute)))
    }
}

impl TryFrom<String> for Clock {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let invalid = "Expected a local time in HH:MM format";
        let [a, b, b':', c, d] = *value.trim().as_bytes() else {
            return Err(invalid);
        };
        if ![a, b, c, d].iter().all(u8::is_ascii_digit) {
            return Err(invalid);
        }
        Self::new((a - b'0') * 10 + (b - b'0'), (c - b'0') * 10 + (d - b'0')).ok_or(invalid)
    }
}

impl From<Clock> for String {
    fn from(clock: Clock) -> Self {
        format!("{:02}:{:02}", clock.0 / 60, clock.0 % 60)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalMinute {
    day: i32,
    clock: Clock,
}

impl LocalMinute {
    /// Day zero is 1970-01-01 on the host's local calendar.
    pub fn new(day: i32, hour: u8, minute: u8) -> Option<Self> {
        Some(Self {
            day,
            clock: Clock::new(hour, minute)?,
        })
    }

    pub fn weekday(self) -> Weekday {
        use Weekday::*;
        [
            Thursday, Friday, Saturday, Sunday, Monday, Tuesday, Wednesday,
        ][self.day.rem_euclid(7) as usize]
    }

    pub fn minute_of_day(self) -> u16 {
        self.clock.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRow {
    pub playlist: String,
    pub days: Days,
    time: Option<Clock>,
}

impl ScheduleRow {
    pub fn new(playlist: impl Into<String>, time: &str, days: Days) -> Result<Self, &'static str> {
        let time = if time.trim().is_empty() {
            None
        } else {
            Some(Clock::try_from(time.to_owned())?)
        };
        Ok(Self {
            playlist: playlist.into(),
            days,
            time,
        })
    }

    pub fn time(&self) -> Option<String> {
        self.time.map(String::from)
    }

    pub fn is_base(&self) -> bool {
        self.time.is_none()
    }

    pub fn matches(&self, moment: LocalMinute) -> bool {
        self.time == Some(moment.clock) && self.days.includes(moment.weekday())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scheduler {
    day: Option<i32>,
    fired: BTreeSet<u16>,
}

impl Scheduler {
    pub fn fired(&self, moment: LocalMinute) -> bool {
        self.day == Some(moment.day) && self.fired.contains(&moment.clock.0)
    }

    pub fn claim(&mut self, moment: LocalMinute) -> bool {
        if self.day != Some(moment.day) {
            self.day = Some(moment.day);
            self.fired.clear();
        }
        self.fired.insert(moment.clock.0)
    }

    /// A repeated wall-clock minute during a daylight saving transition fires once.
    pub fn due<'a>(&mut self, rows: &'a [ScheduleRow], moment: LocalMinute) -> Vec<&'a str> {
        if self.fired(moment) {
            return Vec::new();
        }
        let due: Vec<_> = rows
            .iter()
            .filter(|row| row.matches(moment))
            .map(|row| row.playlist.as_str())
            .collect();
        if !due.is_empty() {
            self.claim(moment);
        }
        due
    }
}
