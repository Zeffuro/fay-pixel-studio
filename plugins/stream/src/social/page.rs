use super::{Count, Error, Metric, Platform, Profile, Result};
use serde_json::Value;

#[derive(Default)]
struct Page<'a> {
    canonical: String,
    description: String,
    tracker: String,
    scripts: Vec<&'a str>,
    embed: Option<&'a str>,
    stat: Option<u64>,
}

fn attr(mut tag: &str, key: &str) -> String {
    while !tag.is_empty() {
        let end = tag.find(['=', ' ', '\n', '\t', '\r']).unwrap_or(tag.len());
        let name = &tag[..end];
        tag = tag[end..].trim_start();
        let Some(rest) = tag.strip_prefix('=') else {
            continue;
        };
        tag = rest.trim_start();
        let value;
        if let Some(q @ ('\'' | '"')) = tag.chars().next() {
            let Some((v, rest)) = tag[1..].split_once(q) else {
                break;
            };
            value = v;
            tag = rest.trim_start();
        } else {
            let end = tag.find(char::is_whitespace).unwrap_or(tag.len());
            value = &tag[..end];
            tag = tag[end..].trim_start();
        }
        if name.eq_ignore_ascii_case(key) {
            return value
                .replace("&quot;", "\"")
                .replace("&#34;", "\"")
                .replace("&#x22;", "\"")
                .replace("&nbsp;", " ")
                .replace("&#160;", " ")
                .replace("&amp;", "&");
        }
    }
    String::new()
}

fn integer(raw: &str) -> Option<u64> {
    let mut groups = raw
        .trim()
        .split([',', '.', ' ', '\u{a0}', '\u{202f}'])
        .peekable();
    let first = groups.next()?;
    if first.is_empty()
        || (groups.peek().is_some() && first.len() > 3)
        || !first.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let mut n: u64 = first.parse().ok()?;
    for group in groups {
        if group.len() != 3 || !group.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        n = n.checked_mul(1000)?.checked_add(group.parse().ok()?)?;
    }
    Some(n)
}

fn page<'a>(p: &Profile, mut html: &'a str) -> Page<'a> {
    let mut page = Page::default();
    let stat = match p.metric {
        Metric::Followers => format!("/{}/followers", p.username),
        Metric::Following => format!("/{}/following", p.username),
        _ => String::new(),
    };
    let mut matched = false;
    while let Some((_, rest)) = html.split_once('<') {
        if let Some(comment) = rest.strip_prefix("!--") {
            let Some((_, rest)) = comment.split_once("-->") else {
                break;
            };
            html = rest;
            continue;
        }
        let Some((tag, rest)) = rest.split_once('>') else {
            break;
        };
        html = rest;
        let (tag, attrs) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
        if p.platform == Platform::YouTube && attrs.contains("data-channel-evidence") {
            page.tracker = attr(attrs, "data-channel-evidence");
        }
        match tag.to_ascii_lowercase().as_str() {
            "script" => {
                let Some((script, rest)) = html.split_once("</script>") else {
                    break;
                };
                html = rest;
                if attr(attrs, "id") == "__FRONTITY_CONNECT_STATE__" {
                    page.embed = Some(script);
                } else if script.contains("totalCount")
                    || script.contains("ProfilePage")
                    || script.contains("_count")
                {
                    page.scripts.push(script);
                }
            }
            "meta"
                if attr(attrs, "property") == "og:description"
                    || (page.description.is_empty() && attr(attrs, "name") == "description") =>
            {
                page.description = attr(attrs, "content");
            }
            "link" if attr(attrs, "rel") == "canonical" => page.canonical = attr(attrs, "href"),
            "a" => {
                let href = attr(attrs, "href").to_ascii_lowercase();
                let href = href
                    .split(['?', '#'])
                    .next()
                    .unwrap_or("")
                    .trim_end_matches('/');
                let path = href
                    .strip_prefix("https://www.instagram.com")
                    .or_else(|| href.strip_prefix("https://instagram.com"))
                    .unwrap_or(href);
                matched = !stat.is_empty() && path == stat;
                if matched && let Some(n) = integer(&attr(attrs, "title")) {
                    page.stat = Some(n);
                }
            }
            "span" if matched => {
                if let Some(n) = integer(&attr(attrs, "title")) {
                    page.stat = Some(n);
                }
            }
            "/a" => matched = false,
            _ => {}
        }
    }
    page
}

fn youtube(p: &Profile, page: &Page<'_>) -> Option<u64> {
    let canonical = page.canonical.trim_end_matches('/').to_ascii_lowercase();
    if canonical == format!("https://vidiq.com/youtube-stats/channel/@{}", p.username) {
        let field = match p.metric {
            Metric::Subscribers => "subscribers",
            Metric::Videos => "videos",
            Metric::Views => "views",
            _ => return None,
        };
        let data: Value = serde_json::from_str(&page.tracker).ok()?;
        return data[field].as_u64();
    }
    let handle = format!("@{}", p.username);
    let by_handle = canonical == format!("https://www.youtube.com/{handle}");
    let by_id = page
        .canonical
        .trim_end_matches('/')
        .strip_prefix("https://www.youtube.com/channel/UC")
        .is_some_and(|id| {
            id.len() == 22
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        });
    if p.metric != Metric::Subscribers || !(by_handle || by_id) {
        return None;
    }
    for script in &page.scripts {
        let Ok(data) = serde_json::from_str::<Value>(script) else {
            continue;
        };
        if data["@type"] != "ProfilePage" || data["url"] != page.canonical {
            continue;
        }
        let entity = &data["mainEntity"];
        let owner = if by_handle && entity.is_null() {
            &data
        } else if entity["url"] == page.canonical
            && entity["alternateName"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(&handle))
        {
            entity
        } else {
            continue;
        };
        for item in owner["interactionStatistic"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if item["interactionType"]["@type"] == "FollowAction" {
                let count = &item["userInteractionCount"];
                return count.as_u64().or_else(|| integer(count.as_str()?));
            }
        }
    }
    None
}

fn tiktok(p: &Profile, page: &Page<'_>) -> Option<u64> {
    if p.metric == Metric::Followers {
        let description = page.description.to_ascii_lowercase();
        let marker = format!("@{}", p.username);
        if let Some((_, tail)) = description.split_once(&marker)
            && let Some(after) = tail.trim_start_matches(')').strip_prefix(" has ")
            && let Some((number, _)) = after.split_once(" tiktok followers")
            && let Some(value) = integer(number)
        {
            return Some(value);
        }
    }
    let data: Value = serde_json::from_str(page.embed?).ok()?;
    let key = format!("/embed/@{}", p.username);
    let (_, entry) = data["source"]["data"]
        .as_object()?
        .iter()
        .find(|(k, _)| k.trim_end_matches('/').eq_ignore_ascii_case(&key))?;
    let info = &entry["userInfo"];
    if !p.matches(&info["uniqueId"]) {
        return None;
    }
    let field = match p.metric {
        Metric::Followers => "followerCount",
        Metric::Following => "followingCount",
        Metric::Likes => "heartCount",
        Metric::Videos => "videoCount",
        _ => return None,
    };
    info[field].as_u64()
}

fn twitch_user(p: &Profile, data: &Value) -> Option<u64> {
    match data {
        Value::Object(map) if p.matches(&data["login"]) && map.contains_key("followers") => {
            data["followers"]["totalCount"].as_u64()
        }
        Value::Object(map) => map.values().find_map(|v| twitch_user(p, v)),
        Value::Array(values) => values.iter().find_map(|v| twitch_user(p, v)),
        _ => None,
    }
}

fn script_count(p: &Profile, script: &str) -> Option<u64> {
    if p.platform == Platform::Twitch {
        let mut rest = script;
        for _ in 0..512 {
            let begin = rest.find('{')?;
            rest = &rest[begin..];
            let mut reader = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
            if let Some(Ok(data)) = reader.next() {
                if let Some(n) = twitch_user(p, &data) {
                    return Some(n);
                }
                rest = &rest[reader.byte_offset()..];
            } else {
                rest = &rest[1..];
            }
        }
    } else {
        let data: Value = serde_json::from_str(script).ok()?;
        let user = &data["context"];
        if !p.matches(&user["username"]) {
            return None;
        }
        let field = match p.metric {
            Metric::Followers => "followers_count",
            Metric::Following => "following_count",
            Metric::Posts => "posts_count",
            _ => return None,
        };
        return user[field].as_u64();
    }
    None
}

fn scripts(p: &Profile, page: &Page<'_>) -> Option<u64> {
    for &script in &page.scripts {
        if let Some(n) = script_count(p, script) {
            return Some(n);
        }
        let mut rest = script;
        while let Some(index) = rest.find('"') {
            rest = &rest[index..];
            let mut reader = serde_json::Deserializer::from_str(rest).into_iter::<String>();
            let Some(Ok(chunk)) = reader.next() else {
                break;
            };
            rest = &rest[reader.byte_offset()..];
            if (chunk.contains("totalCount") || chunk.contains("_count"))
                && let Some(n) = script_count(p, &chunk)
            {
                return Some(n);
            }
        }
    }
    None
}

fn instagram_number(raw: &str) -> Option<Count> {
    let raw = raw.trim();
    let places = match raw.as_bytes().last() {
        Some(b'k') => 3,
        Some(b'm') => 6,
        Some(b'b') => 9,
        _ => {
            return Some(Count {
                value: integer(raw)?,
                approximate: false,
            });
        }
    };
    let digits = &raw[..raw.len() - 1];
    let (whole, fraction) = digits.split_once(['.', ',']).unwrap_or((digits, ""));
    if whole.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mut value: u64 = whole.parse().ok()?;
    for digit in fraction.bytes().chain(std::iter::repeat(b'0')).take(places) {
        value = value
            .checked_mul(10)?
            .checked_add(u64::from(digit - b'0'))?;
    }
    Some(Count {
        value,
        approximate: true,
    })
}

fn instagram(p: &Profile, page: &Page<'_>) -> Result<Count> {
    if let Some(n) = page.stat.or_else(|| scripts(p, page)) {
        return Ok(Count {
            value: n,
            approximate: false,
        });
    }
    let desc = page.description.to_ascii_lowercase();
    let canonical = page.canonical.trim_end_matches('/').to_ascii_lowercase();
    if !canonical.is_empty()
        && !["https://www.instagram.com/", "https://instagram.com/"]
            .iter()
            .any(|base| canonical.strip_prefix(base) == Some(p.username.as_str()))
    {
        return Err(Error::Unavailable);
    }
    if desc
        .split_once(" - ")
        .and_then(|(_, name)| name.split_once("(@"))
        .and_then(|(_, handle)| handle.split_once(')'))
        .is_some_and(|(handle, _)| handle == p.username)
        && let Some((a, tail)) = desc.split_once(" follower")
        && let Some((b, tail)) = tail
            .trim_start_matches('s')
            .strip_prefix(',')
            .and_then(|s| s.split_once(" following,"))
        && let Some((c, _)) = tail.split_once(" post")
    {
        let raw = match p.metric {
            Metric::Followers => a,
            Metric::Following => b,
            Metric::Posts => c,
            _ => return Err(Error::Unavailable),
        };
        return instagram_number(raw).ok_or(Error::Unavailable);
    }
    Err(Error::Unavailable)
}

pub(super) fn parse(p: &Profile, html: &str) -> Result<Count> {
    let page = page(p, html);
    let value = match p.platform {
        Platform::YouTube => youtube(p, &page),
        Platform::Twitch => scripts(p, &page),
        Platform::Instagram => return instagram(p, &page),
        Platform::TikTok => tiktok(p, &page),
    }
    .ok_or(Error::Unavailable)?;
    Ok(Count {
        value,
        approximate: p.metric == Metric::Subscribers && value >= 1000,
    })
}
