use super::Fixture;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Whistle {
    pub period: u8,
    pub clock: String,
}

impl Whistle {
    pub(crate) fn read(phase: &str, period: u8, display: &str) -> Option<Self> {
        if display.is_empty() || !matches!(phase, "HT" | "FT") {
            return None;
        }
        let (clock, minute, _) = crate::archive::clock(display);
        let period = match (phase, period, minute) {
            ("HT", 0, 45) | ("HT", 1, 45..=89) => 1,
            ("FT", 0, 90) | ("FT", 2, 90..=119) => 2,
            ("HT", 3, 105..=119) => 3,
            ("FT", 4, 120..) => 4,
            _ => return None,
        };
        Some(Self { period, clock })
    }
}

impl Fixture {
    pub fn whistle_time(&self) -> Option<&Whistle> {
        let time = self.whistle.as_ref()?;
        if self.period != 0 && self.period != time.period {
            return None;
        }
        match (self.clock.as_str(), time.period) {
            ("HT", 1 | 3) if self.live && !self.finished => Some(time),
            ("FT", 2 | 4) if self.finished => Some(time),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MatchEvent, Summary, Tracker, fixture, tests::row};
    use super::*;
    use serde_json::json;

    fn game(name: &str, period: u8, clock: &str) -> Fixture {
        let mut event = row();
        event["status"] = json!({
            "type": {"name": name, "completed": name=="STATUS_FULL_TIME",
                "state": if name=="STATUS_SCHEDULED" {"pre"} else {"in"}},
            "period": period, "displayClock": clock
        });
        fixture(&event, "20:45".into()).unwrap()
    }

    #[test]
    fn whistle_time_does_not_change_phase_transitions_or_the_kickoff_display() {
        let mut tracker = Tracker::default();
        let pre = game("STATUS_SCHEDULED", 0, "90'");
        assert_eq!(pre.clock, "20:45");
        assert!(pre.whistle.is_none());
        assert!(tracker.observe(&pre).is_empty());
        let live = game("STATUS_IN_PROGRESS", 1, "45'+1'");
        assert_eq!(live.clock, "45+1'");
        assert!(live.whistle.is_none());
        assert!(tracker.observe(&live).contains(&MatchEvent::Kickoff));
        let half = game("STATUS_HALFTIME", 1, "45’+3’");
        assert_eq!(half.clock, "HT");
        assert_eq!(half.whistle_time().unwrap().clock, "45+3'");
        assert_eq!(tracker.observe(&half), [MatchEvent::HalfTime]);
        assert!(
            tracker
                .observe(&game("STATUS_HALFTIME", 1, "45+4'"))
                .is_empty()
        );
        let end = game("STATUS_FULL_TIME", 2, "90'+6'");
        assert_eq!(end.clock, "FT");
        assert_eq!(end.whistle_time().unwrap().clock, "90+6'");
        assert_eq!(tracker.observe(&end), [MatchEvent::Final]);
        assert!(tracker.observe(&end).is_empty());
    }

    #[test]
    fn summary_can_infer_the_period_from_the_end_of_regulation() {
        let report = Summary {
            game: game("STATUS_FULL_TIME", 0, "90+6'"),
            ..Default::default()
        };
        for period in [2, 4] {
            let mut end = game("STATUS_FULL_TIME", period, "");
            end.recover_clock(Some(&report), &end.clone());
            assert_eq!(
                end.whistle_time().map(|t| t.clock.as_str()),
                (period == 2).then_some("90+6'")
            );
        }
    }

    #[test]
    fn whistle_time_recovery_requires_matching_phase_period_teams_and_score() {
        let source = game("STATUS_FULL_TIME", 4, "120+2'");
        let blank = game("STATUS_FULL_TIME", 4, "0:00");
        let data = Summary {
            game: source.clone(),
            ..Default::default()
        };
        for mut other in [
            game("STATUS_FULL_TIME", 5, "120'"),
            game("STATUS_FULL_TIME", 2, "20:45"),
            game("STATUS_END_OF_PERIOD", 3, ""),
            Fixture {
                away_id: "000".into(),
                ..blank.clone()
            },
            Fixture {
                home_score: 9,
                ..blank.clone()
            },
        ] {
            other.recover_clock(Some(&data), &source);
            assert!(other.whistle_time().is_none());
        }
        let mut end = blank.clone();
        end.recover_clock(Some(&data), &blank);
        assert_eq!(end.whistle_time(), source.whistle_time());
        assert_eq!(end.whistle_time().unwrap().clock, "120+2'");
        let mut next = blank;
        next.recover_clock(None, &end);
        assert_eq!(next.whistle_time(), source.whistle_time());
        next.clock = "72'".into();
        assert!(next.whistle_time().is_none());
    }
}
