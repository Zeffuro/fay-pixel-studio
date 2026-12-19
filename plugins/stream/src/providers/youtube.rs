use std::{collections::HashSet, time::Duration};

use serde_json::Value;
use ureq::http::{HeaderValue, Request, Response};

use crate::{
    Event, Kind, Provider, Status,
    event::{first, id},
    network::{Failure, HTTPS, Result, Worker, response},
};

fn identifier(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn video_id(input: &str) -> Option<String> {
    if input.len() > 4096 || input.chars().any(char::is_control) {
        return None;
    }
    if identifier(input) {
        return Some(input.into());
    }
    let url = input
        .strip_prefix("https://")
        .or_else(|| input.strip_prefix("http://"))
        .unwrap_or(input);
    let (host, rest) = url.split_once('/')?;
    let rest = rest.split('#').next()?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = path.trim_end_matches('/');
    match host.to_ascii_lowercase().as_str() {
        "youtu.be" | "www.youtu.be" => Some(path.into()),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" => {
            if matches!(path, "watch" | "live_chat") {
                form_urlencoded::parse(query.as_bytes())
                    .find(|(k, _)| k == "v")
                    .map(|(_, v)| v.into_owned())
            } else {
                let (kind, video) = path.split_once('/')?;
                matches!(kind, "live" | "embed" | "shorts").then(|| video.into())
            }
        }
        _ => None,
    }
}

pub(super) fn prepare(video: &mut String, key: &mut String) -> bool {
    let Some(value) = video_id(video.trim()) else {
        return false;
    };
    *key = key.trim().into();
    if value.len() != 11 || !identifier(&value) || authorization(key).is_err() {
        return false;
    }
    *video = value;
    true
}

fn authorization(key: &str) -> Result<(&'static str, HeaderValue)> {
    let bearer = key
        .strip_prefix("Bearer ")
        .or_else(|| key.starts_with("ya29.").then_some(key));
    let (name, value) = match bearer {
        Some(token) if token != "ya29." && super::credential(token) => (
            "authorization",
            HeaderValue::from_str(&format!("Bearer {token}")),
        ),
        None if key != "Bearer" && (1..=256).contains(&key.len()) && identifier(key) => {
            ("x-goog-api-key", HeaderValue::from_str(key))
        }
        _ => return Err(Failure::Rejected),
    };
    let mut value = value.map_err(|_| Failure::Rejected)?;
    value.set_sensitive(true);
    Ok((name, value))
}

#[derive(Default)]
pub(super) struct Poll {
    chat: String,
    token: String,
    backlog: HashSet<String>,
}

impl Poll {
    pub(super) fn run(&mut self, worker: &mut Worker, video: &str, key: &str) -> Result<()> {
        loop {
            worker.check()?;
            let reply = HTTPS
                .run(self.request(video, key)?)
                .map_err(|_| Failure::Retry)?;
            worker.check()?;
            let Some(delay) = self.receive(worker, reply)? else {
                return Ok(());
            };
            worker.wait(delay)?;
        }
    }

    fn request(&self, video: &str, key: &str) -> Result<Request<()>> {
        let mut query = form_urlencoded::Serializer::new(String::new());
        let path = if self.chat.is_empty() {
            query
                .append_pair("part", "liveStreamingDetails")
                .append_pair("id", video);
            "videos"
        } else {
            query
                .append_pair("part", "id,snippet,authorDetails")
                .append_pair("liveChatId", &self.chat)
                .append_pair("maxResults", "200");
            if !self.token.is_empty() {
                query.append_pair("pageToken", &self.token);
            }
            "liveChat/messages"
        };
        let (name, header) = authorization(key)?;
        Request::get(format!(
            "https://youtube.googleapis.com/youtube/v3/{path}?{}",
            query.finish()
        ))
        .header(name, header)
        .body(())
        .map_err(|_| Failure::Rejected)
    }

    fn receive(
        &mut self,
        worker: &mut Worker,
        reply: Response<ureq::Body>,
    ) -> Result<Option<Duration>> {
        let status = reply.status().as_u16();
        if matches!(status, 400 | 403) {
            let body = response(Ok(reply), status).map_err(|_| Failure::Rejected)?;
            return match body["error"]["errors"][0]["reason"].as_str() {
                Some("liveChatEnded") => Ok(None),
                Some("rateLimitExceeded" | "userRateLimitExceeded") => Err(Failure::Backoff(30)),
                Some("pageTokenInvalid" | "invalidPageToken") if !self.token.is_empty() => {
                    self.token.clear();
                    Err(Failure::Retry)
                }
                _ => Err(Failure::Rejected),
            };
        }
        if status == 404 {
            return Err(Failure::Rejected);
        }
        let body = response(Ok(reply), 200)?;
        if self.chat.is_empty() {
            let details = &body["items"][0]["liveStreamingDetails"];
            if let Some(chat) = opaque(&details["activeLiveChatId"]) {
                self.chat = chat.into();
                return Ok(Some(Duration::ZERO));
            }
            if details["scheduledStartTime"].is_string()
                && details["actualStartTime"].is_null()
                && details["actualEndTime"].is_null()
            {
                return Err(Failure::Backoff(60));
            }
            return Err(Failure::Rejected);
        }
        let delay = body["pollingIntervalMillis"]
            .as_u64()
            .filter(|&v| u32::try_from(v).is_ok())
            .unwrap_or(5000)
            .max(2000);
        let retry = || Failure::Backoff(delay.div_ceil(1000));
        let offline = body["offlineAt"].is_string();
        let next = if offline {
            ""
        } else {
            opaque(&body["nextPageToken"]).ok_or_else(retry)?
        };
        let rows = match body.get("items") {
            Some(Value::Array(rows)) if rows.len() <= 200 => rows.as_slice(),
            None if body["pageInfo"]["totalResults"] == 0 || offline => &[],
            _ => return Err(retry()),
        };
        // The first page is recent history, including paid events that could overlap a later page.
        if self.token.is_empty() {
            self.backlog = rows.iter().map(|row| id(&row["id"])).collect();
        } else {
            for row in rows {
                worker.check()?;
                if let Some(event) = normalize(row)
                    && !self.backlog.contains(&event.event_id)
                {
                    worker.emit_polled(event)?;
                }
            }
        }
        self.token = next.into();
        worker.set(Status::Connected);
        Ok((!offline).then(|| Duration::from_millis(delay)))
    }
}

fn opaque(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| (1..=4096).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic()))
}

fn normalize(row: &Value) -> Option<Event> {
    let snippet = &row["snippet"];
    let author = &row["authorDetails"];
    let mut event = match snippet["type"].as_str()? {
        "textMessageEvent" => {
            let mut event = Event::new(Provider::YouTube, Kind::Chat);
            event.message = first(&[
                &snippet["textMessageDetails"]["messageText"],
                &snippet["displayMessage"],
            ]);
            event.chat_id = id(&row["id"]);
            event.chatter.user = id(&author["channelId"]);
            event.chatter.moderator =
                author["isChatModerator"] == true || author["isChatOwner"] == true;
            event.chatter.subscriber = author["isChatSponsor"] == true;
            event
        }
        "superChatEvent" | "superStickerEvent" => {
            let mut event = Event::new(Provider::YouTube, Kind::Donation);
            let paid = if snippet["type"] == "superChatEvent" {
                &snippet["superChatDetails"]
            } else {
                &snippet["superStickerDetails"]
            };
            let amount = &paid["amountMicros"];
            let micros = amount
                .as_u64()
                .or_else(|| amount.as_str()?.parse::<u64>().ok())?;
            let currency = paid["currency"].as_str()?;
            if micros == 0
                || currency.len() != 3
                || !currency.bytes().all(|b| b.is_ascii_alphabetic())
            {
                return None;
            }
            event.amount = micros as f64 / 1_000_000.;
            event.currency = currency.to_ascii_uppercase();
            event.message = first(&[
                &paid["userComment"],
                &paid["superStickerMetadata"]["altText"],
            ]);
            event
        }
        "newSponsorEvent" => Event::new(Provider::YouTube, Kind::Sub),
        "memberMilestoneChatEvent" => {
            let mut event = Event::new(Provider::YouTube, Kind::Sub);
            let details = &snippet["memberMilestoneChatDetails"];
            event.message = first(&[&details["userComment"]]);
            event.resub = u32::try_from(details["memberMonth"].as_u64()?).ok()?;
            event
        }
        "membershipGiftingEvent" => {
            let mut event = Event::new(Provider::YouTube, Kind::Gift);
            let count = snippet["membershipGiftingDetails"]["giftMembershipsCount"].as_u64()?;
            if count == 0 {
                return None;
            }
            event.amount = count as f64;
            event
        }
        _ => return None,
    };
    event.event_id = id(&row["id"]);
    if event.event_id.is_empty() {
        return None;
    }
    event.name = first(&[&author["displayName"]]);
    if let Some(published) = snippet["publishedAt"].as_str()
        && let Ok(time) = chrono::DateTime::parse_from_rfc3339(published)
        && let Ok(age) = chrono::Utc::now().signed_duration_since(time).to_std()
    {
        event.received_at = event
            .received_at
            .checked_sub(age.min(Duration::from_secs(86400)))?;
    }
    event.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Feed;
    use serde_json::json;

    fn reply(status: u16, body: Value) -> Response<ureq::Body> {
        Response::builder()
            .status(status)
            .body(ureq::Body::builder().data(body.to_string()))
            .unwrap()
    }

    #[test]
    fn a_full_page_survives_backpressure_and_keeps_publication_age() {
        let (feed, mut worker) = Feed::pair();
        let rows: Vec<_> = (0..200)
            .map(|id| {
                json!({"id": format!("tip{id}"),
            "snippet": {"type": "superChatEvent", "publishedAt": "2020-01-02T00:00:00Z",
            "superChatDetails": {"amountMicros": "1500000", "currency": "CAD"}}})
            })
            .collect();
        let send = std::thread::spawn(move || {
            let mut poll = Poll {
                chat: "chat".into(),
                token: "before".into(),
                ..Poll::default()
            };
            poll.receive(
                &mut worker,
                reply(200, json!({"items": rows, "nextPageToken": "after"})),
            )
            .unwrap();
            assert_eq!(poll.token, "after");
        });
        let until = std::time::Instant::now() + Duration::from_secs(5);
        for id in 0..200 {
            loop {
                if let Some(e) = feed.try_recv() {
                    assert_eq!(e.event_id, format!("tip{id}"));
                    assert!(e.received_at.elapsed() > Duration::from_secs(300));
                    break;
                }
                assert!(std::time::Instant::now() < until, "missing event {id}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        send.join().unwrap();
    }

    #[test]
    fn only_video_ids_and_recognized_youtube_links_are_accepted() {
        for value in [
            " aB1_3-56789 ",
            "https://youtu.be/aB1_3-56789?si=123",
            "https://m.youtube.com/watch?list=z&v=aB1_3-56789#t=1",
            "www.youtube.com/live/aB1_3-56789/",
            "https://youtube.com/shorts/aB1_3-56789",
            "https://youtube.com/embed/aB1_3-56789",
            "https://www.youtube.com/live_chat?v=aB1_3-56789",
        ] {
            let (mut video, mut key) = (value.to_owned(), String::from(" sample_key-123 "));
            assert!(prepare(&mut video, &mut key));
            assert_eq!(video, "aB1_3-56789");
            assert_eq!(key, "sample_key-123");
        }
        for bad in [
            "short",
            "https://youtube.com.example.org/watch?v=aB1_3-56789",
            "https://youtube.com@evil.org/watch?v=aB1_3-56789",
            "https://youtube.com/watch?v=aB1_3%2656789",
            "https://youtu.be/aB1_3-56789/other",
            "https://youtube.com/@channel/live",
        ] {
            assert!(!prepare(&mut bad.into(), &mut "sample".into()));
        }
        for key in ["", "a\r\nX: test", "https://invalid.org", "foo&key=bar"] {
            assert!(!prepare(&mut "aB1_3-56789".into(), &mut key.into()));
        }
    }

    #[test]
    fn bearer_tokens_are_sensitive_exclusive_headers_for_discovery_and_messages() {
        let mut poll = Poll::default();
        for (input, expected) in [
            (" ya29.sample_01-xy ", "Bearer ya29.sample_01-xy"),
            ("Bearer opaque+/token==", "Bearer opaque+/token=="),
        ] {
            let (mut video, mut key) = (String::from("aB1_3-56789"), input.to_owned());
            assert!(prepare(&mut video, &mut key));
            for chat in ["", "chat"] {
                poll.chat = chat.into();
                let request = poll.request(&video, &key).unwrap();
                assert_eq!(request.headers()["authorization"], expected);
                assert!(request.headers()["authorization"].is_sensitive());
                assert!(!request.headers().contains_key("x-goog-api-key"));
                assert!(!request.uri().to_string().contains("token"));
                assert!(!format!("{request:?}").contains(&expected[7..]));
                assert_eq!(request.uri().host(), Some("youtube.googleapis.com"));
            }
        }
        for bad in [
            "Bearer ",
            "ya29.",
            "Bearer https://example.org",
            "Bearer token\nfoo",
            "ya29.x y",
        ] {
            assert!(!prepare(&mut "aB1_3-56789".into(), &mut bad.into()));
        }
        let (_feed, mut worker) = Feed::pair();
        assert_eq!(
            poll.receive(&mut worker, reply(401, json!({}))),
            Err(Failure::Rejected)
        );
    }

    #[test]
    fn discover_chat_skip_history_and_resume_after_retry_without_repeating_alerts() {
        let (feed, mut worker) = Feed::pair();
        let mut poll = Poll::default();
        let request = poll.request("aB1_3-56789", "sample").unwrap();
        assert_eq!(
            request.uri().to_string(),
            "https://youtube.googleapis.com/youtube/v3/videos?part=liveStreamingDetails&id=aB1_3-56789"
        );
        assert!(request.headers()["x-goog-api-key"].is_sensitive());
        let video = json!({
            "items": [{"liveStreamingDetails": {"activeLiveChatId": "chat+a&b"}}]
        });
        assert_eq!(
            poll.receive(&mut worker, reply(200, video)),
            Ok(Some(Duration::ZERO))
        );
        let chat = json!({
            "id": "c",
            "snippet": {
                "type": "textMessageEvent",
                "textMessageDetails": {"messageText": "Hi!"}
            },
            "authorDetails": {
                "displayName": "Ada",
                "channelId": "channel",
                "isChatModerator": true,
                "isChatSponsor": true
            }
        });
        let mut tip = json!({
            "id": "old",
            "snippet": {
                "type": "superChatEvent",
                "superChatDetails": {
                    "amountMicros": "1750000",
                    "currency": "CAD",
                    "userComment": "Thanks!"
                }
            }
        });
        let baseline =
            json!({"items": [tip], "nextPageToken": "a+b=c&x", "pollingIntervalMillis": 13001});
        assert_eq!(
            poll.receive(&mut worker, reply(200, baseline)),
            Ok(Some(Duration::from_millis(13001)))
        );
        assert_eq!(feed.status(), Status::Connected);
        assert!(feed.try_recv().is_none());
        assert_eq!(
            poll.receive(&mut worker, reply(503, json!({}))),
            Err(Failure::Retry)
        );
        let request = poll.request("aB1_3-56789", "sample").unwrap();
        assert_eq!(request.uri().host(), Some("youtube.googleapis.com"));
        assert_eq!(request.uri().path(), "/youtube/v3/liveChat/messages");
        assert_eq!(
            request.uri().query(),
            Some(
                "part=id%2Csnippet%2CauthorDetails&liveChatId=chat%2Ba%26b&maxResults=200&pageToken=a%2Bb%3Dc%26x"
            )
        );
        let old = tip.clone();
        tip["id"] = json!("fresh");
        let page = json!({
            "items": [old, chat, tip, tip],
            "nextPageToken": "after",
            "pollingIntervalMillis": 0
        });
        assert_eq!(
            poll.receive(&mut worker, reply(200, page)),
            Ok(Some(Duration::from_secs(2)))
        );
        let alert = feed.try_recv().unwrap();
        assert_eq!(
            (alert.provider, alert.kind, alert.amount),
            (Provider::YouTube, Kind::Donation, 1.75)
        );
        assert_eq!(
            (
                alert.currency.as_str(),
                alert.message.as_str(),
                alert.event_id.as_str()
            ),
            ("CAD", "Thanks!", "fresh")
        );
        let chat = feed.try_recv().unwrap();
        assert_eq!(
            (chat.kind, chat.name.as_str(), chat.message.as_str()),
            (Kind::Chat, "Ada", "Hi!")
        );
        assert!(chat.chatter.moderator && chat.chatter.subscriber);
        assert_eq!(
            (chat.chat_id.as_str(), chat.chatter.user.as_str()),
            ("c", "channel")
        );
        assert!(feed.try_recv().is_none());
        drop(feed);
        assert_eq!(
            poll.run(&mut worker, "aB1_3-56789", "sample"),
            Err(Failure::Stopped)
        );
    }

    #[test]
    fn wait_for_scheduled_broadcast_and_stop_on_disabled_or_ended_chat() {
        let (_feed, mut worker) = Feed::pair();
        let mut poll = Poll::default();
        let planned = json!({
            "items": [{"liveStreamingDetails": {"scheduledStartTime": "2026-03-01T10:00:00Z"}}]
        });
        assert_eq!(
            poll.receive(&mut worker, reply(200, planned)),
            Err(Failure::Backoff(60))
        );
        assert_eq!(
            poll.receive(&mut worker, reply(200, json!({"items": []}))),
            Err(Failure::Rejected)
        );
        let error = |reason| reply(403, json!({"error": {"errors": [{"reason": reason}]}}));
        assert_eq!(
            poll.receive(&mut worker, error("liveChatDisabled")),
            Err(Failure::Rejected)
        );
        assert_eq!(
            poll.receive(&mut worker, error("quotaExceeded")),
            Err(Failure::Rejected)
        );
        assert_eq!(
            poll.receive(&mut worker, error("rateLimitExceeded")),
            Err(Failure::Backoff(30))
        );
        assert_eq!(poll.receive(&mut worker, error("liveChatEnded")), Ok(None));
        assert_eq!(
            poll.receive(&mut worker, reply(404, json!({}))),
            Err(Failure::Rejected)
        );
    }

    #[test]
    fn invalid_cursor_restarts_silently_and_offline_page_delivers_final_event() {
        let (feed, mut worker) = Feed::pair();
        let mut poll = Poll {
            chat: "chat".into(),
            token: "expired".into(),
            ..Poll::default()
        };
        let error = json!({"error": {"errors": [{"reason": "pageTokenInvalid"}]}});
        assert_eq!(
            poll.receive(&mut worker, reply(400, error)),
            Err(Failure::Retry)
        );
        assert!(poll.token.is_empty());
        let broken = json!({"pollingIntervalMillis": 43001, "items": []});
        assert_eq!(
            poll.receive(&mut worker, reply(200, broken)),
            Err(Failure::Backoff(44))
        );
        let join = json!({"id": "1", "snippet": {"type": "newSponsorEvent"}});
        let first = json!({"items": [join], "nextPageToken": "new"});
        poll.receive(&mut worker, reply(200, first)).unwrap();
        assert!(feed.try_recv().is_none());
        let last = json!({
            "offlineAt": "2026-03-01T11:00:00Z",
            "items": [join, {"id": "2", "snippet": {"type": "newSponsorEvent"}}]
        });
        assert_eq!(poll.receive(&mut worker, reply(200, last)), Ok(None));
        let event = feed.try_recv().unwrap();
        assert_eq!(
            (event.kind, event.amount, event.event_id.as_str()),
            (Kind::Sub, 1., "2")
        );
        assert!(feed.try_recv().is_none());
    }

    #[test]
    fn paid_stickers_and_memberships_preserve_amounts_without_duplicate_gift_recipients() {
        let event = |snippet: Value| normalize(&json!({"id": "id", "snippet": snippet}));
        let sticker = event(json!({"type": "superStickerEvent", "superStickerDetails": {
            "amountMicros": 3500000, "currency": "usd", "superStickerMetadata": {"altText": "Waving"}}}))
        .unwrap();
        assert_eq!(
            (
                sticker.kind,
                sticker.amount,
                sticker.currency.as_str(),
                sticker.message.as_str()
            ),
            (Kind::Donation, 3.5, "USD", "Waving")
        );
        let milestone = event(json!({
            "type": "memberMilestoneChatEvent",
            "memberMilestoneChatDetails": {"memberMonth": 12, "userComment": "One year"}
        }))
        .unwrap();
        assert_eq!(
            (milestone.kind, milestone.resub, milestone.message.as_str()),
            (Kind::Sub, 12, "One year")
        );
        let gift = event(
            json!({"type": "membershipGiftingEvent", "membershipGiftingDetails": {
            "giftMembershipsCount": 5}}),
        )
        .unwrap();
        assert_eq!((gift.kind, gift.amount), (Kind::Gift, 5.));
        for bad in [
            json!({"type": "giftMembershipReceivedEvent"}),
            json!({"type": "tombstone"}),
            json!({
                "type": "membershipGiftingEvent",
                "membershipGiftingDetails": {"giftMembershipsCount": 0}
            }),
            json!({
                "type": "superChatEvent",
                "superChatDetails": {"amountMicros": "-1", "currency": "USD"}
            }),
            json!({"type": "superChatEvent", "superChatDetails": {"amountMicros": "1000"}}),
        ] {
            assert!(event(bad).is_none());
        }
    }
}
