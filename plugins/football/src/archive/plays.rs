use super::{Event, Kind, Match, Player, field, id, list, side, text};
use anyhow::{Result, ensure};
use icu_normalizer::{DecomposingNormalizer, properties::CanonicalCombiningClassMap};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

mod phases;

struct Play {
    event: Event,
    team: Option<bool>,
    cancelled: bool,
    time: (u8, u16, u8),
}

fn play_id(row: &Value) -> Option<String> {
    let raw = &row["id"];
    if let Some(value) = text(raw) {
        return (value.len() <= 80
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_:.".contains(&b)))
        .then(|| value.to_owned());
    }
    id(raw)
}

pub(crate) fn clock(input: &str) -> (String, u16, u8) {
    let value = input.replace(['’', '′'], "'").replace("'+", "+");
    let clean = value.trim_end_matches('\'');
    let (main, extra) = clean.split_once('+').unwrap_or((clean, "0"));
    let (minute, seconds) = main.split_once(':').unwrap_or((main, "0"));
    if let (Ok(m @ 0..=180), Ok(0..=59), Ok(a @ 0..=99)) = (
        minute.parse::<u16>(),
        seconds.parse::<u8>(),
        extra.parse::<u8>(),
    ) {
        return (value, m, a);
    }
    Default::default()
}

fn infer_period(minute: u16) -> u8 {
    match minute {
        0..=45 => 1,
        46..=90 => 2,
        91..=105 => 3,
        _ => 4,
    }
}

fn classify(raw: &Value, code: &str, detail: &str, period: u8) -> Kind {
    if code.split('-').any(|part| part == "var") || detail.starts_with("var decision") {
        return Kind::Var;
    }
    if period == 5 || raw["shootout"] == true || code.contains("shootout") {
        return Kind::Other;
    }
    if code.contains("red-card")
        || code.contains("second-yellow")
        || raw["redCard"] == true
        || detail.contains("shown the red card")
        || detail.contains("shown a red card")
        || detail.contains("shown the second yellow")
        || detail.contains("shown a second yellow")
    {
        return Kind::Red;
    }
    if code.contains("yellow-card")
        || raw["yellowCard"] == true
        || detail.contains("shown the yellow card")
        || detail.contains("shown a yellow card")
    {
        return Kind::Yellow;
    }
    if code.contains("substitution") || detail.starts_with("substitution,") {
        return Kind::Substitution;
    }
    if raw["ownGoal"] == true || code.contains("own-goal") || detail.starts_with("own goal by ") {
        return Kind::OwnGoal;
    }
    let scored = raw["scoringPlay"] == true || detail.starts_with("goal!");
    if code.contains("penalty")
        || raw["penaltyKick"] == true
        || detail.contains("converts the penalty")
        || detail.starts_with("penalty ")
    {
        if ["missed", "saved", "woodwork"]
            .iter()
            .any(|marker| code.contains(marker))
            || detail.starts_with("penalty saved")
            || detail.starts_with("penalty missed")
        {
            return Kind::Miss;
        }
        if scored || code.contains("scored") || detail.contains("converts the penalty") {
            return Kind::Penalty;
        }
    }
    if scored || matches!(code, "goal" | "goal-scored") || code.starts_with("goal---") {
        return Kind::Goal;
    }
    Kind::Other
}

fn reported_score(detail: &str) -> Option<[u8; 2]> {
    let prefix = detail.to_ascii_lowercase();
    if !prefix.starts_with("own goal by ") && !prefix.starts_with("goal!") {
        return None;
    }
    detail.match_indices(',').find_map(|(comma, _)| {
        let home = detail[..comma]
            .split_whitespace()
            .next_back()?
            .parse::<u8>()
            .ok()?;
        let away = detail[comma + 1..]
            .split_whitespace()
            .find_map(|s| s.strip_suffix('.')?.parse::<u8>().ok())?;
        Some([home, away])
    })
}

fn participant(
    data: &Match,
    raw: &Value,
    key: &Value,
    index: usize,
    fallback: &str,
) -> (String, String, Option<bool>) {
    let athlete = &raw["participants"][index]["athlete"];
    let richer = &key["participants"][index]["athlete"];
    let involved = &raw["athletesInvolved"][index];
    let ident = id(&richer["id"])
        .or_else(|| id(&athlete["id"]))
        .or_else(|| id(&involved["id"]));
    let mut name = field(
        &[
            &richer["displayName"],
            &athlete["displayName"],
            &involved["displayName"],
        ],
        80,
    );
    if name.is_empty() {
        name = fallback.chars().take(80).collect();
    }
    if let Some(i) = super::identify(&data.players, ident.as_deref().unwrap_or_default(), &name) {
        let person = &data.players[i];
        return (person.name.clone(), person.id.clone(), Some(person.away));
    }
    (name, ident.unwrap_or_default(), None)
}

fn substitution(detail: &str) -> (&str, &str) {
    fn split_word<'a>(text: &'a str, word: &str) -> Option<(&'a str, &'a str)> {
        let token = text
            .split_whitespace()
            .find(|s| s.eq_ignore_ascii_case(word))?;
        text.split_once(token).map(|(a, b)| (a.trim(), b.trim()))
    }
    let Some((new, old)) = split_word(detail, "replaces") else {
        return ("", "");
    };
    let new = new.split_once('.').map_or(new, |(_, name)| name.trim());
    let old = split_word(old, "because").map_or(old, |(name, _)| name);
    (new, old.trim_end_matches('.'))
}

pub(super) fn usable(data: &Match, row: &Value) -> bool {
    let raw = row.get("play").filter(|p| p.is_object()).unwrap_or(row);
    parse_play(data, row, raw, &Value::Null).is_some()
}

fn parse_play(data: &Match, row: &Value, raw: &Value, key: &Value) -> Option<Play> {
    let ty = &raw["type"];
    let mut label = field(&[&ty["text"], &ty["name"], &key["type"]["text"]], 64);
    let code = field(
        &[&ty["type"], &key["type"]["type"], &ty["name"], &ty["text"]],
        80,
    )
    .to_ascii_lowercase()
    .replace([' ', '_'], "-");
    let mut detail = field(&[&row["text"], &raw["text"], &key["text"]], 1024);
    // Paired foul rows can name the victim as the offender in the first commentary line.
    if code == "foul"
        && detail.starts_with("Foul by ")
        && let Some(offender) = text(&raw["participants"][0]["athlete"]["displayName"])
        && let Some(embedded) = text(&raw["text"])
        && embedded
            .strip_prefix("Foul by ")
            .is_some_and(|s| s.starts_with(offender))
    {
        detail = field(&[&raw["text"]], 1024);
    }
    let lower = detail.to_ascii_lowercase();
    let code = phases::normalize(code, &lower);
    let (clock, minute, extra) = clock(&field(
        &[
            &row["time"]["displayValue"],
            &raw["clock"]["displayValue"],
            &key["clock"]["displayValue"],
        ],
        16,
    ));
    let period = if raw["shootout"] == true || key["shootout"] == true || code.contains("shootout")
    {
        5
    } else {
        raw["period"]["number"]
            .as_u64()
            .or_else(|| key["period"]["number"].as_u64())
            .filter(|n| (1..=5).contains(n))
            .map(|n| n as u8)
            .unwrap_or_else(|| match code.as_str() {
                "start-2nd-half" | "end-regular-time" => 2,
                _ if clock.is_empty() && super::timing::announcement(&lower).is_some() => 0,
                _ => infer_period(minute),
            })
    };
    let kind = classify(raw, &code, &lower, period);
    let cancelled = kind != Kind::Var
        && ([
            "deleted",
            "cancelled",
            "canceled",
            "overturned",
            "disallowed",
        ]
        .iter()
        .any(|mark| code.contains(mark))
            || lower.starts_with("goal overturned")
            || lower.contains("goal is ruled out"));
    if detail.is_empty() && code.is_empty() && kind == Kind::Other {
        return None;
    }
    if label.is_empty() {
        label = if code.is_empty() {
            "Commentary".into()
        } else {
            code.replace('-', " ")
        };
    }
    let (first, other) = match kind {
        Kind::Substitution => substitution(&detail),
        Kind::OwnGoal if lower.starts_with("own goal by ") => (
            detail["own goal by ".len()..]
                .split(',')
                .next()
                .unwrap_or(""),
            "",
        ),
        Kind::Yellow | Kind::Red => {
            let player = detail
                .split_once(" (")
                .map(|(name, _)| name)
                .or_else(|| detail.split_once(" is shown ").map(|(name, _)| name));
            (player.unwrap_or(""), "")
        }
        Kind::Goal | Kind::Penalty => {
            let scorer = detail
                .split_once(" (")
                .map(|(before, _)| before.split_once(". ").map_or(before, |(_, name)| name))
                .unwrap_or("");
            (scorer, "")
        }
        _ => ("", ""),
    };
    let (player, player_id, player_team) = participant(data, raw, key, 0, first);
    let (second, second_id, _) = participant(data, raw, key, 1, other);
    let reported_team = side(&data.game, &key["team"]).or_else(|| side(&data.game, &raw["team"]));
    let team = if kind == Kind::OwnGoal {
        player_team.map(|away| !away).or(reported_team)
    } else {
        reported_team.or(player_team)
    };
    let goal = matches!(kind, Kind::Goal | Kind::OwnGoal | Kind::Penalty);
    let score = if goal {
        reported_score(&detail).or_else(|| {
            Some([
                id(&raw["homeScore"])?.parse().ok()?,
                id(&raw["awayScore"])?.parse().ok()?,
            ])
        })
    } else {
        None
    };
    let assist = if kind == Kind::Goal {
        second.clone()
    } else {
        String::new()
    };
    let time = (
        period,
        match code.as_str() {
            "halftime" | "end-regular-time" => 999,
            _ => minute,
        },
        extra,
    );
    Some(Play {
        time,
        team,
        cancelled,
        event: Event {
            id: play_id(raw)
                .or_else(|| id(&row["sequence"]).map(|n| format!("seq:{n}")))
                .unwrap_or_default(),
            code,
            kind,
            label,
            clock,
            period,
            player,
            player_id,
            second,
            second_id,
            detail,
            score,
            assist,
            away: team.unwrap_or(false),
        },
    })
}

fn same_actor(a: &Event, b: &Event) -> bool {
    if !a.player_id.is_empty() && !b.player_id.is_empty() {
        a.player_id == b.player_id
    } else {
        !a.player.is_empty() && a.player.eq_ignore_ascii_case(&b.player)
    }
}

fn scoring(play: &Play) -> bool {
    matches!(play.event.kind, Kind::Goal | Kind::OwnGoal | Kind::Penalty)
}

fn veto(play: &Play) -> bool {
    play.cancelled
        || (play.event.kind == Kind::Var
            && (play.event.code.contains("no-goal")
                || play.event.detail.to_ascii_lowercase().contains("no goal")))
}

fn reconcile(mut plays: Vec<Play>) -> Vec<Play> {
    plays.sort_by_key(|p| p.time);
    // Delayed reviews can leave a provisional scorer with the same score as a later valid goal.
    for i in 0..plays.len() {
        let review = &plays[i];
        if review.event.kind != Kind::Var || !veto(review) || review.event.clock.is_empty() {
            continue;
        }
        let Some(j) = plays[..i].iter().rposition(scoring) else {
            continue;
        };
        let goal = &plays[j];
        let elapsed = (review.time.1 + u16::from(review.time.2))
            .saturating_sub(goal.time.1 + u16::from(goal.time.2));
        if goal.time.0 != review.time.0
            || elapsed > 5
            || goal.cancelled
            || goal.time == review.time
            || (review.team.is_some() && goal.team.is_some() && goal.team != review.team)
            || (!review.event.player.is_empty() && !same_actor(&goal.event, &review.event))
        {
            continue;
        }
        if same_actor(&goal.event, &review.event)
            || goal.event.score.is_some()
                && plays[i + 1..]
                    .iter()
                    .any(|p| scoring(p) && p.event.score == goal.event.score)
        {
            plays[j].cancelled = true;
        }
    }
    let vetoes: Vec<_> = plays
        .iter()
        .filter(|p| veto(p))
        .map(|p| (p.time, p.team, p.event.clone()))
        .collect();
    let mut result: Vec<Play> = Vec::new();
    for mut play in plays {
        if play.cancelled {
            continue;
        }
        if scoring(&play) {
            if vetoes.iter().any(|(time, team, e)| {
                *time == play.time
                    && !e.clock.is_empty()
                    && (team.is_none() || play.team.is_none() || *team == play.team)
                    && (e.player.is_empty() || same_actor(&play.event, e))
            }) {
                continue;
            }
            if let Some(alias) = result
                .iter_mut()
                .rev()
                .take_while(|p| p.time == play.time)
                .find(|p| {
                    scoring(p)
                        && !play.event.clock.is_empty()
                        && same_actor(&p.event, &play.event)
                        && (p.team.is_none() || play.team.is_none() || p.team == play.team)
                        && (p.event.score.is_none()
                            || play.event.score.is_none()
                            || p.event.score == play.event.score)
                })
            {
                if alias.event.kind == Kind::Penalty || play.event.kind == Kind::Penalty {
                    play.event.kind = Kind::Penalty;
                    alias.event.kind = Kind::Penalty;
                }
                if play.event.score.is_some() && alias.event.score.is_none() {
                    std::mem::swap(alias, &mut play);
                }
                alias.team = alias.team.or(play.team);
                if alias.event.player_id.is_empty() {
                    alias.event.player_id = play.event.player_id;
                }
                if alias.event.player.is_empty() {
                    alias.event.player = play.event.player;
                }
                continue;
            }
        }
        result.push(play);
    }
    result
}

fn normalized(value: &str) -> String {
    if value.is_ascii() {
        return value.to_ascii_lowercase();
    }
    let classes = CanonicalCombiningClassMap::new();
    DecomposingNormalizer::new_nfkd()
        .normalize_iter(value.chars().flat_map(char::to_lowercase))
        .filter(|&ch| classes.get_u8(ch) == 0)
        .collect()
}

fn enrich(play: &mut Play, names: &[(String, &Player)]) {
    let e = &mut play.event;
    let kind = crate::live::category(e);
    if names.is_empty() || kind.is_empty() {
        return;
    }
    let lookup = |id: &str, name: &str| {
        if !id.is_empty() {
            return names.iter().find(|(_, p)| p.id == id).map(|(_, p)| *p);
        }
        let key = normalized(name);
        names.iter().find(|(n, _)| *n == key).map(|(_, p)| *p)
    };
    let mut first = lookup(&e.player_id, &e.player);
    let mut second = lookup(&e.second_id, e.partner());
    let detail = normalized(&e.detail);
    let assist = ["assisted by ", "assist:"].iter().find_map(|mark| {
        detail
            .split_once(mark)
            .map(|(_, tail)| detail.len() - tail.trim_start().len())
    });
    let word = |ch: char| ch == '_' || ch.is_alphanumeric();
    let mut end = 0;
    let mut mentions = detail
        .char_indices()
        .filter_map(|(i, _)| {
            if i < end || detail[..i].ends_with(word) {
                return None;
            }
            let (name, p) = names.iter().find(|(n, _)| {
                detail[i..]
                    .strip_prefix(n)
                    .is_some_and(|rest| !rest.starts_with(word))
            })?;
            end = i + name.len();
            Some((i, *p))
        })
        .peekable();
    let mut infer_first = e.player.is_empty() && e.player_id.is_empty();
    let mut infer_second = e.partner().is_empty() && e.second_id.is_empty();
    if kind == "foul"
        && let Some(&(i, named)) = mentions.peek()
    {
        if detail.starts_with("foul by ") && i == "foul by ".len() {
            if second.is_some_and(|p| p.id == named.id) {
                second = first;
                infer_second = second.is_none();
                e.second.clear();
                e.second_id.clear();
            } else if first.is_some_and(|p| p.id != named.id) {
                // Conflicting participants do not identify a reliable victim.
                second = None;
                infer_second = false;
                e.second.clear();
                e.second_id.clear();
            }
            first = Some(named);
        } else if i == 0 && detail.contains(" wins a free kick") {
            if first.is_some_and(|p| p.id == named.id) {
                first = second;
            }
            if first.is_none() {
                infer_first = false;
                e.player.clear();
                e.player_id.clear();
            }
            second = Some(named);
        }
    }
    if first.is_none() && infer_first {
        first = mentions
            .next_if(|(i, p)| {
                second.is_none_or(|other| other.id != p.id)
                    && !(kind == "goal" && assist.is_some_and(|start| *i >= start))
            })
            .map(|(_, p)| p);
    }
    if let Some(player) = first {
        if (play.team.is_none() && e.score.is_none()) || kind == "foul" {
            e.away = player.away;
        }
        e.player.clone_from(&player.name);
        e.player_id.clone_from(&player.id);
        if second.is_none()
            && infer_second
            && matches!(
                kind,
                "goal"
                    | "foul"
                    | "free_kick"
                    | "save"
                    | "shot"
                    | "penalty"
                    | "offside"
                    | "substitution"
                    | "var"
            )
        {
            second = mentions
                .find(|(i, p)| p.id != player.id && (kind != "goal" || Some(*i) == assist))
                .map(|(_, p)| p);
        }
    }
    if let Some(player) = second {
        e.second.clone_from(&player.name);
        e.second_id.clone_from(&player.id);
        if e.kind == Kind::Goal {
            e.assist.clone_from(&player.name);
        }
    }
}

fn standings(data: &Match, plays: Vec<Play>, report: &Value) -> Vec<Event> {
    let mut names: Vec<_> = data
        .players
        .iter()
        .map(|p| (normalized(&p.name), p))
        .filter(|(n, _)| !n.is_empty())
        .collect();
    let mut counts = HashMap::new();
    for (name, _) in &names {
        *counts.entry(name.clone()).or_insert(0) += 1;
    }
    names.retain(|(name, _)| counts[name] == 1);
    names.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    let mut score = [0, 0];
    let mut known = true;
    let mut output = Vec::new();
    for mut play in reconcile(plays) {
        if scoring(&play) {
            let event = &mut play.event;
            let next = if let Some(reported) = event.score {
                reported
            } else if let Some(away) = play.team {
                let mut next = score;
                next[usize::from(away)] += 1;
                next
            } else {
                known = false;
                enrich(&mut play, &names);
                output.push(play.event);
                continue;
            };
            if next == score
                || next[0] < score[0]
                || next[1] < score[1]
                || next[0] > data.game.home_score
                || next[1] > data.game.away_score
            {
                continue;
            }
            event.away = if next[0] == score[0] {
                true
            } else if next[1] == score[1] {
                false
            } else {
                play.team.unwrap_or(false)
            };
            score = next;
            known |= event.score.is_some();
            event.score = known.then_some(score);
            if event.assist.is_empty() {
                event.assist = field(&[&report["assists"][&event.clock]], 80);
            }
        }
        enrich(&mut play, &names);
        output.push(play.event);
    }
    output
}

pub(super) fn read(
    data: &Match,
    payload: &Value,
    competition: &Value,
    report: &Value,
) -> Result<Vec<Event>> {
    let comments = list(&payload["commentary"]);
    let keys = list(&payload["keyEvents"]);
    let details = list(&competition["details"]);
    ensure!(
        comments.len() + keys.len() <= 2048 && details.len() <= 512,
        "Too many match events"
    );
    let by_id: HashMap<_, _> = keys
        .iter()
        .filter_map(|row| play_id(row).map(|id| (id, row)))
        .collect();
    let mut seen = HashSet::new();
    let mut plays = Vec::new();
    let fallback = if !comments.iter().chain(keys).any(|row| usable(data, row)) {
        details
    } else {
        &[]
    };
    for row in comments.iter().chain(keys).chain(fallback) {
        let raw = row.get("play").filter(|p| p.is_object()).unwrap_or(row);
        let ident = play_id(raw);
        let key = ident
            .as_ref()
            .and_then(|id| by_id.get(id))
            .copied()
            .unwrap_or(&Value::Null);
        let Some(play) = parse_play(data, row, raw, key) else {
            continue;
        };
        if let Some(id) = ident
            && !seen.insert((id, play.event.kind, play.cancelled))
        {
            continue;
        }
        plays.push(play);
    }
    phases::complete(&mut plays, data, report);
    Ok(standings(data, plays, report))
}
