use super::{Interrupt, Match, Options, cards};
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

pub(in crate::football::archive) fn fit_live_report(clips: &mut [Interrupt]) {
    use pixel_show::playback::{MAX_REPORT_CARDS, MAX_REPORT_MS};
    if clips.len() > MAX_REPORT_CARDS {
        return;
    }
    let total = clips
        .iter()
        .map(|cue| cue.duration_ms.min(10_000))
        .sum::<u64>();
    for cue in clips {
        let original = cue.duration_ms;
        let duration = original.min(10_000) * MAX_REPORT_MS / total.max(MAX_REPORT_MS);
        if duration == original {
            continue;
        }
        cue.duration_ms = duration;
        if let [layer] = cue.scene.layers.as_mut_slice()
            && layer.kind == cards::ID
        {
            let v = &mut layer.settings;
            v["duration_ms"] = duration.into();
            if let Some(intro) = v["card_ms"].as_u64() {
                v["card_ms"] = (intro * duration / original)
                    .min(duration.saturating_sub(2))
                    .into();
            }
        }
    }
}

fn stat_icon(key: &str) -> Option<&'static str> {
    match key.to_ascii_lowercase().replace([' ', '_'], "").as_str() {
        "foulscommitted" | "fouls" => Some("foul"),
        "yellowcards" => Some("yellow"),
        "redcards" => Some("red"),
        "woncorners" | "corners" | "cornerkicks" => Some("corner"),
        "shotsontarget" | "shotsongoal" => Some("shot"),
        _ => None,
    }
}

impl Options {
    fn space(&self, parts: &mut Vec<Value>) {
        let n = self.presentation.lettering.report_gap.min(80);
        if n > 0 {
            parts.push(json!({"gap": n.min(64)}));
            if n > 64 {
                parts.push(json!({"gap": n - 64}));
            }
        }
    }

    fn line(&self, m: &Match, away: bool, title: &str, body: &str, parts: Vec<Value>) -> Interrupt {
        self.presentation.report_line(
            &self.symbols,
            m,
            cards::info(m, away, title, body, 3600),
            parts,
        )
    }

    pub(super) fn result_line(&self, m: &Match) -> Interrupt {
        let score = format!("{} - {}", m.game.home_score, m.game.away_score);
        let mut parts = vec![
            json!({"art": "home_badge"}),
            json!(format!(" {score} ")),
            json!({"art": "away_badge"}),
        ];
        self.space(&mut parts);
        self.line(
            m,
            false,
            if m.game.finished { "FT" } else { &m.game.clock },
            &score,
            parts,
        )
    }

    pub(super) fn team_line(&self, m: &Match, away: bool, body: &str) -> Interrupt {
        let team = if away { &m.game.away } else { &m.game.home };
        self.line(
            m,
            away,
            team,
            body,
            vec![json!({"art": "badge"}), json!(format!(" {team} · {body}"))],
        )
    }

    fn team_stats(&self, m: &Match, away: bool, clips: &mut Vec<Interrupt>) {
        let team = if away { &m.game.away } else { &m.game.home };
        let header = format!(" {team}  ");
        let mut parts = Vec::new();
        let mut chars = 0;
        for (i, row) in m.stats.iter().enumerate() {
            let value = &row[1 + usize::from(away)];
            if value.is_empty() {
                continue;
            }
            let label = &row[0];
            let icon = stat_icon(m.stat_keys.get(i).unwrap_or(label));
            if !self.presentation.all_stats && icon.is_none() {
                continue;
            }
            let text = format!(" {label}: {value}");
            let length = text.chars().count();
            if !parts.is_empty() && (chars + length > 100 || parts.len() > 20) {
                clips.push(self.line(m, away, team, "Stats", std::mem::take(&mut parts)));
            }
            if parts.is_empty() {
                parts.extend([json!({"art": "badge"}), json!(&header)]);
                chars = header.chars().count();
            } else {
                self.space(&mut parts);
            }
            if let Some(icon) = icon {
                parts.push(json!({"art": format!("icon:{icon}")}));
            }
            parts.push(text.into());
            chars += length;
        }
        if !parts.is_empty() {
            clips.push(self.line(m, away, team, "Stats", parts));
        }
    }

    pub(super) fn report_details(&self, m: &Match, clips: &mut Vec<Interrupt>) {
        let card = |title: &str, body: &str, duration_ms| {
            let mut scene = cards::info(m, false, title, body, duration_ms);
            self.presentation.lettering.apply(&mut scene);
            Interrupt {
                scene,
                duration_ms,
                slot: None,
            }
        };
        let mut times = Vec::new();
        for (period, timing) in m.reported_periods() {
            let mut title = ["1H", "2H", "ET1", "ET2"][period as usize - 1].to_owned();
            let mut body = timing.end_clock.clone();
            if let Some(n) = timing.announced_minutes {
                if body.is_empty() {
                    body = format!("+{n} min");
                } else {
                    title.push_str(&format!(" +{n}m"));
                }
            }
            if !self.presentation.banner_only() {
                clips.push(card(&title, &body, 3200));
            }
            if !times.is_empty() {
                self.space(&mut times);
            }
            times.push(json!(format!("{title}  {body}")));
        }
        if self.presentation.scrolling() && !times.is_empty() {
            clips.push(self.line(m, false, "Time", "1H / 2H", times));
        }
        if !self.presentation.banner_only() {
            let teams = format!("{} {}", m.game.home, m.game.away);
            for [key, h, a] in &m.stats {
                clips.push(card(&teams, &format!("{h} {key} {a}"), 3600));
            }
        }
        if self.presentation.scrolling() {
            self.team_stats(m, false, clips);
            self.team_stats(m, true, clips);
        }
    }
}
