use super::FIELDS;
use crate::alert_template::{Issue, Token, Value as Argument, tokens};
use serde_json::{Value, json};
use std::borrow::Cow;

pub(in crate::football::feed::symbols) fn example(event: &str, dutch: bool) -> String {
    let score = "{home_badge} {home_score} - {away_score} {away_badge}";
    match event {
        "goal" | "scored_penalty" | "own_goal" => {
            let scorer = if dutch { "Doelpuntenmaker" } else { "Scorer" };
            format!(
                "{{badge}} {{team}} - {{event}}{{gap:10}}{{portrait}} {scorer} {{player}} {{number}}{{gap:10}}"
            )
        }
        "substitution" => {
            let out = if dutch { "UIT" } else { "OUT" };
            format!(
                "{{icon}} {{badge}} {{team}}{{gap:5}}{out} {{other_number}} {{second}}{{gap:5}}IN {{number}} {{player}} {{clock}}"
            )
        }
        "kickoff" => "{icon} {event}{gap:5}{home_badge} {home} - {away_badge} {away}".into(),
        "half" | "final" => format!("{{icon}} {{event}}{{gap:5}}{score}"),
        "added_time" | "extra_time" | "shootout" => {
            format!("{{icon}} {{event}} {{clock}} {{added}}{{gap:5}}{score}")
        }
        "foul" => "{icon} {clock} {event}{gap:5}{number} {player}{gap:5}{fouled}".into(),
        _ => "{icon} {event}{gap:5}{badge} {team} {player} {clock}".into(),
    }
}

pub(super) const ART: [&str; 6] = [
    "badge",
    "home_badge",
    "away_badge",
    "portrait",
    "second_portrait",
    "icon",
];

fn field(key: &str) -> &str {
    match key {
        "clublogo" => "badge",
        "thuislogo" => "home_badge",
        "uitlogo" => "away_badge",
        "spelerfoto" | "spelersfoto" => "portrait",
        "clubnaam" | "name" | "naam" => "team",
        "message" | "bericht" => "score",
        "thuisclub" => "home",
        "uitclub" => "away",
        "scorethuis" => "home_score",
        "scoreuit" => "away_score",
        "minuut" => "clock",
        "rugnummer" => "number",
        "rugnummer_uit" => "other_number",
        "speler" => "player",
        "speler_uit" => "second",
        "overtreding_op" => "fouled",
        "details" => "detail",
        "situatie" => "event",
        "periode" => "period",
        "extra_minuten" => "added",
        "extratekst" => "extra",
        v => v,
    }
}

pub(super) fn with_partner<'a>(
    message: &'a str,
    event: &str,
    name: &str,
) -> std::borrow::Cow<'a, str> {
    if message.trim().is_empty()
        || name.trim().is_empty()
        || !matches!(event, "substitution" | "foul" | "goal")
    {
        return message.into();
    }
    let has = |token| uses(message, token);
    if has("second") || (event == "foul" && has("fouled")) || (event == "goal" && has("assist")) {
        return message.into();
    }
    let partner = if has("other_number") {
        "{second}"
    } else if event == "goal" {
        "AST {other_number} {assist}"
    } else if event == "foul" {
        "{fouled}"
    } else {
        "{other_number} {second}"
    };
    format!("{message}{{gap:5}}{partner}").into()
}

pub(super) fn uses(message: &str, name: &str) -> bool {
    tokens(message).any(|t| matches!(t, Ok(Token::Field(f)) if field(f.name) == name))
}

enum Content<'a> {
    Text(Cow<'a, str>),
    Art(Cow<'a, str>),
    Gap(u8),
}

fn resolve<'a>(token: Token<'a>, values: &[&str; FIELDS.len()]) -> Result<Content<'a>, Issue<'a>> {
    Ok(match token {
        Token::Text(text) => Content::Text(text.into()),
        Token::Icon(key) => Content::Art(format!("icon:{key}").into()),
        Token::Gap(count) => Content::Gap(count),
        Token::Field(f) => {
            let key = field(f.name);
            if ART.contains(&key) {
                if !f.plain() {
                    return Err(Issue::Format(f.raw));
                }
                Content::Art(key.into())
            } else {
                let value = match key {
                    "kind" | "soort" => Argument::Text("football"),
                    _ => {
                        let i = FIELDS
                            .iter()
                            .position(|k| *k == key)
                            .ok_or(Issue::Unknown(f.raw))?;
                        let value = if f.name == "extra_minuten" {
                            values[i].trim_start_matches('+')
                        } else {
                            values[i]
                        };
                        if matches!(key, "period" | "home_score" | "away_score") && !f.plain() {
                            if value.is_empty() {
                                return Ok(Content::Text("".into()));
                            }
                            Argument::Count(value.parse().map_err(|_| Issue::Format(f.raw))?)
                        } else {
                            Argument::Text(value)
                        }
                    }
                };
                Content::Text(f.render(value)?.into())
            }
        }
    })
}

pub(super) fn validate(message: &str) -> Result<(), Issue<'_>> {
    let mut parts = 0;
    let mut chars = 0;
    let mut in_text = false;
    let mut visible = false;
    for token in tokens(message) {
        match resolve(token?, &["1"; FIELDS.len()])? {
            Content::Gap(0) => continue,
            Content::Text(value) => {
                if !value.is_empty() {
                    chars += value.chars().count();
                    parts += usize::from(!in_text);
                    in_text = true;
                    visible |= !value.trim().is_empty();
                }
            }
            part => {
                visible |= matches!(part, Content::Art(_));
                parts += 1;
                in_text = false;
            }
        }
        if chars > 280 || parts > 64 {
            return Err(Issue::Limit);
        }
    }
    if !message.is_empty() && !visible {
        return Err(Issue::Empty);
    }
    Ok(())
}

pub(super) fn expand(
    template: &str,
    values: &[&str; FIELDS.len()],
) -> (String, Option<Vec<Value>>) {
    let mut parts = Vec::new();
    let mut label = String::new();
    let mut line = String::new();
    let mut art = false;
    let mut remaining = 280;
    for token in tokens(template) {
        let content = token
            .and_then(|t| resolve(t, values))
            .unwrap_or_else(|issue| Content::Text(issue.raw().into()));
        let part = match content {
            Content::Gap(0) => continue,
            Content::Gap(px) => json!({"gap": px}),
            Content::Art(name) => {
                art = true;
                json!({"art": name})
            }
            Content::Text(s) => {
                for ch in s.chars() {
                    if remaining == 0 {
                        break;
                    }
                    line.push(ch);
                    label.push(ch);
                    remaining -= 1;
                }
                continue;
            }
        };
        if !line.is_empty() {
            parts.push(Value::String(std::mem::take(&mut line)));
            if parts.len() == 64 {
                break;
            }
        }
        parts.push(part);
        label.push(' ');
        if parts.len() == 64 {
            break;
        }
    }
    if !line.is_empty() {
        parts.push(line.into());
    }
    let inline = art || !label.trim().is_empty();
    (label, inline.then_some(parts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_fields_cannot_hide_a_partner_or_inject_artwork() {
        let mut values = [""; FIELDS.len()];
        values[8] = "Zoë {icoon:goal}";
        values[13] = "+4";
        values[14] = "3";
        let template =
            "{{second}} +{extra_minuten} {added} {scorethuis:02d} {{icon}}{leeg}{gap:80}";
        assert!(validate(template).is_ok());
        let expanded = with_partner(template, "substitution", values[8]);
        let (_, parts) = expand(&expanded, &values);
        assert_eq!(
            json!(parts),
            json!([
                "{second} +4 +4 03 {icon}",
                {"gap": 20},
                {"gap": 80},
                {"gap": 5},
                " Zoë {icoon:goal}"
            ])
        );
        assert!(!uses("{{extra}}", "extra"));
        assert!(uses("{extratekst:.8}", "extra"));
        assert_eq!(
            with_partner("{speler_uit:.5}", "substitution", "Rob"),
            "{speler_uit:.5}"
        );
        for bad in [
            "{nope}",
            "{scorethuis:1000d}",
            "{player:.2f}",
            "{portrait:5}",
            "{icon:missing}",
            "{}",
            "{gap:80}",
        ] {
            assert!(validate(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn full_length_messages_keep_the_last_valid_component() {
        let values = [""; FIELDS.len()];
        for template in [
            format!("{}X", "{gap:1}".repeat(63)),
            "{icon}".repeat(64),
            "X{gap:1}".repeat(32),
        ] {
            assert!(validate(&template).is_ok());
            assert_eq!(expand(&template, &values).1.unwrap().len(), 64);
            assert_eq!(validate(&format!("{template}{{icon}}")), Err(Issue::Limit));
        }
        let limit = format!("{}{{icon}}", "é".repeat(280));
        assert_eq!(expand(&limit, &values).1.unwrap()[1]["art"], "icon");
        assert_eq!(validate(&format!("{limit}X")), Err(Issue::Limit));
    }

    #[test]
    fn legacy_aliases_keep_gaps_and_remote_names_stay_literal() {
        let mut values = [""; FIELDS.len()];
        values[6] = "Kim {icon}";
        let (_, parts) = expand("{icoon:goal}{leeg:5}{spelerfoto} {speler}{gap:10}", &values);
        assert_eq!(
            json!(parts),
            json!([{"art": "icon:goal"}, {"gap": 5}, {"art": "portrait"}, " Kim {icon}", {"gap": 10}])
        );
        assert!(expand("{gap:5}", &values).1.is_none());
        assert_eq!(
            json!(expand("A{gap:0}{gap:65}B", &values).1),
            json!(["A", {"gap": 65}, "B"])
        );
        assert_eq!(expand("{gap:-1}{gap:81}", &values).0, "{gap:-1}{gap:81}");
        assert!(expand(&"a{icon}".repeat(70), &values).1.unwrap().len() <= 64);
        let name = "ü".repeat(512);
        values[6] = &name;
        let (_, parts) = expand("{portrait}{player}", &values);
        assert_eq!(parts.unwrap()[1].as_str().unwrap().chars().count(), 280);
    }
}
