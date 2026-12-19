use crate::network::{HTTPS, response};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub viewers: Option<u64>,
    pub started: Option<i64>,
    pub live: Option<bool>,
    pub title: String,
    pub game: String,
    pub language: String,
    pub followers: Option<u64>,
    pub subscribers: Option<u64>,
    pub points: Option<u64>,
}

impl Channel {
    fn parse(streams: &Value, followers: &Value, subs: &Value) -> Self {
        let list = streams["data"].as_array().map(Vec::as_slice);
        let stream = &streams["data"][0];
        let field = |key: &str| {
            stream[key]
                .as_str()
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_control())
                .take(200)
                .collect()
        };
        Self {
            viewers: match list {
                Some([]) => Some(0),
                _ => stream["viewer_count"].as_u64(),
            },
            live: list.map(|l| !l.is_empty()),
            started: stream["started_at"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp()),
            title: field("title"),
            game: field("game_name"),
            language: field("language"),
            followers: followers["total"].as_u64(),
            subscribers: subs["total"].as_u64(),
            points: subs["points"].as_u64(),
        }
    }
}

#[derive(Default)]
struct State {
    last: Option<Instant>,
    data: Option<Channel>,
}

#[derive(Clone, Default)]
pub(crate) struct Poll(Arc<Mutex<State>>);

impl Poll {
    pub fn read(&self) -> Option<Channel> {
        let state = self.0.lock().unwrap();
        state.last.filter(|t| t.elapsed().as_secs() < 150)?;
        state.data.clone()
    }

    pub fn update(&self, uid: &str, client: &str, token: &str) {
        let mut state = self.0.lock().unwrap();
        if state
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
            || !uid.bytes().all(|b| b.is_ascii_digit())
        {
            return;
        }
        state.last = Some(Instant::now());
        let target = Arc::downgrade(&self.0);
        let (uid, client, token) = (uid.to_owned(), client.to_owned(), token.to_owned());
        let _ = std::thread::Builder::new()
            .name("Twitch channel".into())
            .spawn(move || {
                let fetch = |path: &str| {
                    if target.strong_count() == 0 {
                        return Value::Null;
                    }
                    response(
                        HTTPS
                            .get(format!("https://api.twitch.tv/helix/{path}={uid}&first=1"))
                            .header("Client-Id", &client)
                            .header("Authorization", format!("Bearer {token}"))
                            .call(),
                        200,
                    )
                    .unwrap_or_default()
                };
                let data = Channel::parse(
                    &fetch("streams?user_id"),
                    &fetch("channels/followers?broadcaster_id"),
                    &fetch("subscriptions?broadcaster_id"),
                );
                if let Some(state) = target.upgrade() {
                    state.lock().unwrap().data = Some(data);
                }
            });
    }
}

#[test]
fn unavailable_counts_are_distinct_from_offline() {
    use serde_json::json;
    let offline = Channel::parse(&json!({"data": []}), &json!({"total": 92}), &Value::Null);
    assert_eq!(
        (
            offline.live,
            offline.viewers,
            offline.followers,
            offline.subscribers
        ),
        (Some(false), Some(0), Some(92), None)
    );
    let live = Channel::parse(
        &json!({
            "data": [
                {
                    "viewer_count": 31,
                    "title": "Playing",
                    "game_name": "Chess",
                    "started_at": "2026-03-20T14:00:00Z"
                }
            ]
        }),
        &Value::Null,
        &json!({"total": 7, "points": 10}),
    );
    assert!(live.started.is_some());
    assert_eq!(
        (live.live, live.viewers, live.subscribers, live.points),
        (Some(true), Some(31), Some(7), Some(10))
    );
    assert_eq!(live.game, "Chess");
    assert_eq!(
        Channel::parse(&Value::Null, &Value::Null, &Value::Null),
        Channel::default()
    );
}
