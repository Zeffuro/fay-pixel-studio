use crate::archive::{Event, Kind};

pub fn category(event: &Event) -> &'static str {
    match event.kind {
        Kind::Goal | Kind::OwnGoal | Kind::Penalty => "goal",
        Kind::Yellow => "yellow",
        Kind::Red => "red",
        Kind::Miss => "miss",
        Kind::Var => "var",
        Kind::Substitution => "substitution",
        Kind::Other => other(event),
    }
}

fn other(event: &Event) -> &'static str {
    let code = event.code.as_str();
    let text = event.detail.to_ascii_lowercase();
    if matches!(code, "start-shootout" | "penalty-shootout-start")
        || text.contains("penalty shootout begins")
    {
        return "shootout";
    }
    if event.period == 5
        || code.contains("shootout")
        || matches!(code, "kickoff" | "halftime" | "end-regular-time")
        || text.starts_with("match ends")
        || text.starts_with("second half ends")
        || text.starts_with("first half ends")
        || text.starts_with("first half begins")
    {
        return "";
    }
    if code.contains("added-time")
        || code.contains("stoppage-time")
        || text.contains("minutes of added time")
        || text.contains("minutes of stoppage time")
        || text.contains("minute of added time")
        || text.contains("minute of stoppage time")
    {
        return "added_time";
    }
    if code.starts_with("start-extra")
        || code.starts_with("extra-time-start")
        || code.contains("start-2nd-half-extra")
        || text.contains("extra time begins")
        || matches!(event.period, 3 | 4) && (text.contains("begins") || code.contains("start"))
    {
        return "extra_time";
    }
    if code.contains("penalty") || text.starts_with("penalty ") || text.starts_with("penalty!") {
        return "penalty";
    }
    if code.contains("corner-awarded") || text.starts_with("corner,") {
        return "corner";
    }
    if code.contains("offside") {
        return "offside";
    }
    if code.contains("foul") || text.starts_with("foul by") {
        return "foul";
    }
    if code.contains("free-kick") || text.contains("wins a free kick") {
        return "free_kick";
    }
    if code.contains("save") || text.starts_with("attempt saved") {
        return "save";
    }
    if code.contains("shot-") || code.contains("attempt") {
        return "shot";
    }
    if code.contains("delay") || code.contains("injury") {
        return "injury";
    }
    "other"
}
