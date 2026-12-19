use anyhow::{Context, Result, bail, ensure};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Clock(u8, u8);

impl Clock {
    fn parse(value: &str) -> Result<Self> {
        let value = value.trim_end_matches(['\'', '′']);
        let (minute, extra) = value.split_once('+').unwrap_or((value, "0"));
        let time = Self(minute.parse()?, extra.parse()?);
        ensure!(time.0 <= 120 && time.1 <= 99, "Invalid match time");
        Ok(time)
    }

    fn label(self) -> String {
        match self {
            Self(m, 0) => m.to_string(),
            Self(m, a) => format!("{m}+{a}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Goal,
    Penalty,
    Var,
    NoGoal,
    Cancelled,
    Ignore,
}

struct Play {
    time: Clock,
    side: usize,
    kind: Kind,
    name: String,
    identity: String,
    score: Option<[u8; 2]>,
}

impl Play {
    fn parse(input: &str) -> Result<Self> {
        let mut words = input.split_whitespace();
        let time = Clock::parse(words.next().context("Missing minute")?)?;
        let side = match words.next() {
            Some("H" | "h") => 0,
            Some("A" | "a") => 1,
            _ => bail!("Expected H or A"),
        };
        let code = words
            .next()
            .context("Missing event type")?
            .to_ascii_lowercase();
        let kind = match code.as_str() {
            "goal" | "own-goal" => Kind::Goal,
            "penalty-scored" => Kind::Penalty,
            "var" => Kind::Var,
            "var-no-goal" => Kind::NoGoal,
            "penalty" | "penalty-missed" | "penalty-saved" | "shootout" => Kind::Ignore,
            _ if [
                "deleted",
                "cancelled",
                "canceled",
                "disallowed",
                "overturned",
            ]
            .iter()
            .any(|marker| code.contains(marker)) =>
            {
                Kind::Cancelled
            }
            _ => bail!("Unknown event type"),
        };
        let mut player: Vec<_> = words.collect();
        let mut score = None;
        if let Some((home, away)) = player.last().and_then(|s| s.split_once('-'))
            && home.starts_with(|c: char| c.is_ascii_digit())
        {
            let pair = [home.parse::<u8>()?, away.parse::<u8>()?];
            ensure!(pair.iter().all(|n| *n <= 99), "Invalid score");
            score = Some(pair);
            player.pop();
        }
        let name = player.join(" ");
        ensure!(name.chars().count() <= 80, "Player name too long");
        Ok(Self {
            time,
            side,
            kind,
            identity: name.to_lowercase(),
            name,
            score,
        })
    }

    fn same_side_and_time(&self, other: &Self) -> bool {
        self.time == other.time && self.side == other.side
    }

    fn alias(&self, other: &Self) -> bool {
        self.same_side_and_time(other)
            && !self.identity.is_empty()
            && self.identity == other.identity
            && (self.score.is_none() || other.score.is_none() || self.score == other.score)
    }
}

pub(super) struct Event {
    pub clock: String,
    pub side: usize,
    pub name: String,
    pub score: Option<String>,
    pub standing: [u8; 2],
    pub no_goal: bool,
}

pub fn event_line(minute: &str, away: bool, kind: &str, player: &str) -> Result<String> {
    let time = Clock::parse(minute.trim())?;
    let side = if away { 'A' } else { 'H' };
    ensure!(
        matches!(kind, "goal" | "penalty-scored" | "var" | "var-no-goal"),
        "Unknown event type"
    );
    ensure!(!player.contains([';', '\n']), "Expected a single player");
    let input = format!("{} {side} {kind} {}", time.label(), player.trim());
    ensure!(
        Play::parse(&input)?.score.is_none(),
        "Expected a player without a score"
    );
    Ok(input.trim_end().to_owned())
}

pub(super) fn read(input: &str, show_var: bool) -> Result<Vec<Event>> {
    ensure!(input.len() <= 16_384, "Replay exceeds 16 KiB");
    let mut plays = Vec::new();
    for row in input.split([';', '\n']).filter(|s| !s.trim().is_empty()) {
        ensure!(plays.len() < 256, "Too many replay events");
        plays
            .push(Play::parse(row).with_context(|| format!("Football event {}", plays.len() + 1))?);
    }
    plays.sort_by_key(|p| p.time);
    let mut unique: Vec<&Play> = Vec::new();
    for play in &plays {
        match play.kind {
            Kind::Var | Kind::NoGoal => {
                if show_var {
                    unique.push(play);
                }
                continue;
            }
            Kind::Ignore | Kind::Cancelled => continue,
            Kind::Goal | Kind::Penalty => {}
        }
        if plays.iter().any(|other| {
            matches!(other.kind, Kind::NoGoal | Kind::Cancelled)
                && play.same_side_and_time(other)
                && (other.name.is_empty() || play.identity == other.identity)
        }) {
            continue;
        }
        if let Some(previous) = unique
            .iter_mut()
            .find(|p| matches!(p.kind, Kind::Goal | Kind::Penalty) && play.alias(p))
        {
            if play.score.is_some() {
                *previous = play;
            }
            continue;
        }
        unique.push(play);
    }

    let mut score = [0u8; 2];
    let mut scores = Vec::new();
    let mut result = Vec::new();
    for play in unique {
        let mut side = play.side;
        let label = if matches!(play.kind, Kind::Var | Kind::NoGoal) {
            None
        } else {
            if let Some(next) = play.score {
                if next == [0, 0] || scores.contains(&next) {
                    continue;
                }
                ensure!(
                    next[0] >= score[0] && next[1] >= score[1],
                    "Score goes backwards"
                );
                if next[0] == score[0] {
                    side = 1;
                } else if next[1] == score[1] {
                    side = 0;
                }
                score = next;
            } else {
                ensure!(score[side] < 99, "Score exceeds 99");
                score[side] += 1;
            }
            scores.push(score);
            Some(format!("{}-{}", score[0], score[1]))
        };
        result.push(Event {
            clock: play.time.label(),
            side,
            name: play.name.clone(),
            score: label,
            standing: score,
            no_goal: play.kind == Kind::NoGoal,
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_entry_cannot_add_a_score_or_a_second_event_in_the_player_field() {
        assert_eq!(
            event_line("45+2′", true, "goal", "Max").unwrap(),
            "45+2 A goal Max"
        );
        assert_eq!(event_line("5", false, "var", "").unwrap(), "5 H var");
        for player in ["Sky 2-1", "Sky; 4 H goal", "Sky\n4 H goal", "Sky 1-xxx"] {
            assert!(event_line("3", false, "goal", player).is_err());
        }
        assert!(event_line("1 H goal", false, "goal", "Sky").is_err());
    }

    #[test]
    fn penalty_and_goal_share_one_score_in_either_order() {
        for first in [
            "24 H penalty-scored R. Jansen; 24' H goal R. JANSEN 1-0",
            "24 H goal R. Jansen 1-0; 24 H penalty-scored R. Jansen",
            "24 H goal R. Jansen; 24 H penalty-scored R. Jansen",
            "24 H penalty-scored R. Jansen; 24 H goal R. Jansen",
            "24 H penalty-scored R. Jansen; 24 H goal R. Jansen 1-0; 24 H goal R. Jansen",
        ] {
            let plays = read(&format!("{first}; 38 H goal R. Jansen"), true).unwrap();
            assert_eq!(plays.len(), 2);
            assert_eq!(plays[0].score.as_deref(), Some("1-0"));
            assert_eq!(plays[1].score.as_deref(), Some("2-0"));
        }
    }

    #[test]
    fn reported_score_survives_aliases_and_can_identify_own_goals() {
        let plays = read(
            "24 H penalty-scored Sky; 24 H var; 24 H goal Sky 3-1; 25 H goal Other 3-1; \
             26 H own-goal Sky 3-2; 27 A goal Fox; 28 H goal Sky 3-1",
            true,
        )
        .unwrap();
        assert_eq!(plays.len(), 4);
        assert_eq!(plays[0].score.as_deref(), Some("3-1"));
        assert_eq!(plays[1].score, None);
        assert_eq!(plays[2].score.as_deref(), Some("3-2"));
        assert_eq!(plays[2].side, 1);
        assert_eq!(plays[3].score.as_deref(), Some("3-3"));
    }

    #[test]
    fn distinct_teams_players_and_scores_at_the_same_time_are_kept() {
        let plays = read(
            "45+2 H penalty-scored Max 1-0; 45+2 H goal Max 2-0; 45+2 A penalty-scored Max; \
             45+2 A goal Sky; 46 H goal Max; 45+3 A goal Sky",
            true,
        )
        .unwrap();
        assert_eq!(plays.len(), 6);
        assert_eq!(plays[4].clock, "45+3");
        assert_eq!(plays[5].clock, "46");
        assert_eq!(plays[5].score.as_deref(), Some("3-3"));
    }

    #[test]
    fn overturned_aliases_do_not_return_when_var_is_hidden() {
        for marker in [
            "deleted-after-review",
            "cancelled",
            "goal-disallowed",
            "OVERTURNED",
            "var-no-goal",
        ] {
            let input = format!(
                "24 H penalty-scored Max; 24 H goal Max; 24 H {marker} MAX; \
                24 H goal Sky; 37 H goal Max"
            );
            let plays = read(&input, false).unwrap();
            assert_eq!(plays.len(), 2);
            assert_eq!(plays[0].name, "Sky");
            assert_eq!(plays[1].score.as_deref(), Some("2-0"));
        }
        let plays = read(
            "1 H penalty; 2 A penalty-missed; 3 H penalty-saved; 120 A shootout",
            true,
        )
        .unwrap();
        assert!(plays.is_empty());
    }

    #[test]
    fn malformed_or_oversized_input_is_rejected_without_partial_scores() {
        for input in [
            "24",
            "x H goal",
            "24 X goal",
            "24 H invalid",
            "121 H goal",
            "24 H goal 1-x",
            "24 H goal 2-1; 38 A goal 1-2",
            "24 H goal 99-2; 38 H goal",
        ] {
            assert!(read(input, true).is_err(), "{input}");
        }
        assert!(read(&"24 H goal Max;".repeat(257), true).is_err());
        assert!(read(&" ".repeat(16_385), true).is_err());
    }
}
