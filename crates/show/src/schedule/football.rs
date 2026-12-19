use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MatchSchedule {
    pub enabled: bool,
    // Older Studio schedules only displayed cards.
    #[serde(default)]
    pub scrolling_lineups: bool,
    pub prematch_lead_seconds: u32,
    pub preboard_lead_seconds: u32,
    pub prematch_seconds: u32,
}

impl Default for MatchSchedule {
    fn default() -> Self {
        Self {
            enabled: false,
            scrolling_lineups: true,
            prematch_lead_seconds: 300,
            preboard_lead_seconds: 120,
            prematch_seconds: 10,
        }
    }
}

impl MatchSchedule {
    pub const MAX_LEAD: u32 = 1000 * 3600 - 1;

    pub fn timing(&self) -> (u32, u32, u32) {
        let lead = self.prematch_lead_seconds.min(Self::MAX_LEAD);
        (
            lead,
            self.preboard_lead_seconds.min(lead),
            self.prematch_seconds.clamp(1, 120),
        )
    }

    pub fn from_legacy(program: &Value) -> Self {
        let read = |key: &str, fallback: f64, upper: u32| {
            let value = &program[key];
            value
                .as_f64()
                .or_else(|| value.as_str()?.trim().parse().ok())
                .filter(|n| n.is_finite())
                .unwrap_or(fallback)
                .clamp(0., f64::from(upper))
        };
        let warmup = read("prematch_minutes", 5., 1440) * 60.;
        let board = read("preboard_minutes", 2., 1440) * 60.;
        let lead = read("prematch_lead_seconds", warmup, Self::MAX_LEAD) as u32;
        Self {
            enabled: program["auto_scoreboard"] == true,
            scrolling_lineups: true,
            prematch_lead_seconds: lead,
            preboard_lead_seconds: read("preboard_lead_seconds", board, lead) as u32,
            prematch_seconds: read("prematch_seconds", 10., 120).max(1.) as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn existing_schedules_keep_cards_and_new_or_imported_schedules_scroll() {
        let mut saved: MatchSchedule = serde_json::from_value(json!({"enabled": true})).unwrap();
        assert!(!saved.scrolling_lineups);
        assert!(MatchSchedule::default().scrolling_lineups);
        assert!(MatchSchedule::from_legacy(&json!({"auto_scoreboard": true})).scrolling_lineups);
        for enabled in [true, false] {
            saved.scrolling_lineups = enabled;
            let restored: MatchSchedule =
                serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
            assert_eq!(restored, saved);
        }
    }

    #[test]
    fn legacy_minutes_and_decimal_announcement_survive_edits_in_seconds() {
        let mut program = json!({
            "prematch_minutes": 900,
            "preboard_minutes": 2,
            "prematch_seconds": 10.0
        });
        let mut settings = MatchSchedule::from_legacy(&program);
        assert_eq!(settings.timing(), (54_000, 120, 10));
        settings.prematch_lead_seconds = 54_198;
        settings.preboard_lead_seconds = 29;
        let saved = serde_json::to_value(&settings).unwrap();
        let restored: MatchSchedule = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.timing(), (54_198, 29, 10));
        program["prematch_lead_seconds"] = json!(54_198);
        program["preboard_lead_seconds"] = json!(29);
        program["prematch_seconds"] = json!("10.0");
        assert_eq!(MatchSchedule::from_legacy(&program), restored);
    }

    #[test]
    fn legacy_timing_accepts_fractional_minutes_and_prefers_seconds() {
        let mut program = json!({
            "auto_scoreboard": true,
            "prematch_minutes": "1.5",
            "preboard_minutes": 3,
            "prematch_seconds": "NaN"
        });
        let settings = MatchSchedule::from_legacy(&program);
        assert!(settings.enabled);
        assert_eq!(settings.timing(), (90, 90, 10));
        program["prematch_lead_seconds"] = json!(4_000_000);
        program["preboard_lead_seconds"] = json!("2");
        program["prematch_seconds"] = json!(0);
        assert_eq!(
            MatchSchedule::from_legacy(&program).timing(),
            (3_599_999, 2, 1)
        );
    }

    #[test]
    fn missing_settings_are_off_and_saved_timing_is_bounded() {
        let defaults: MatchSchedule = serde_json::from_value(json!({})).unwrap();
        assert!(!defaults.enabled);
        assert_eq!(defaults.timing(), (300, 120, 10));
        let raw: MatchSchedule = serde_json::from_value(json!({
            "prematch_lead_seconds": 0, "prematch_seconds": 121
        }))
        .unwrap();
        assert_eq!(raw.timing(), (0, 0, 120));
    }
}
