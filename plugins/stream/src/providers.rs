mod engine;
mod streamlabs;
mod tipeee;
mod twitch;
mod youtube;

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};
use std::time::Duration;

use crate::{
    Config, Event, Kind, Provider, Status,
    event::{first, id, number},
    network::{ASTRO, Failure, Result, Socket, Worker},
};
#[derive(Default)]
pub(crate) struct Poll {
    pub(crate) tipeee: tipeee::Poll,
    youtube: youtube::Poll,
}

fn credential(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 8192
        && !text.contains("://")
        && text.bytes().all(|b| b.is_ascii_graphic())
}

pub(crate) fn prepare(config: &mut Config) -> bool {
    match config {
        Config::YouTube { video, key } => youtube::prepare(video, key),
        Config::Streamlabs { token } => {
            *token = token.trim().to_owned();
            credential(token)
        }
        Config::Chat { channel } => {
            *channel = channel
                .trim()
                .trim_start_matches(['#', '@'])
                .to_ascii_lowercase();
            (1..=25).contains(&channel.len())
                && channel
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        }
        Config::Twitch { client, token } => {
            *client = client.trim().into();
            let raw = token.trim();
            *token = raw.strip_prefix("oauth:").unwrap_or(raw).into();
            credential(client) && credential(token)
        }
        Config::Tipeee { key } => {
            *key = key.trim().trim_matches(['"', '\'']).trim().into();
            credential(key)
        }
        Config::StreamElements {
            room,
            token,
            token_type,
        } => {
            *room = room.trim().into();
            *token = token.trim().into();
            *token_type = token_type.trim().to_ascii_lowercase();
            (6..=80).contains(&room.len())
                && room.bytes().all(|b| b.is_ascii_alphanumeric())
                && credential(token)
                && matches!(token_type.as_str(), "jwt" | "oauth2" | "apikey")
        }
    }
}

pub(crate) fn session(config: &mut Config, worker: &mut Worker, poll: &mut Poll) -> Result<()> {
    match config {
        Config::Chat { channel } => twitch::chat(worker, channel),
        Config::Twitch { client, token } => twitch::eventsub(worker, client, token),
        Config::Tipeee { key } => poll.tipeee.run(worker, key),
        Config::YouTube { video, key } => poll.youtube.run(worker, video, key),
        Config::Streamlabs { token } => streamlabs::run(worker, token),
        Config::StreamElements {
            room,
            token,
            token_type,
        } => astro(worker, room, token, token_type),
    }
}

const ACTIVITIES: &str = "channel.activities";
const TIPS: &str = "channel.tips";
const CHAT: &str = "channel.chat.message";

#[derive(Default)]
struct Topics {
    tips: Option<bool>,
    activities: Option<bool>,
    chat: Option<bool>,
}

impl Topics {
    fn ready(&self) -> bool {
        self.activities == Some(true) || self.chat == Some(true) || self.tips == Some(true)
    }

    fn accepts(&self, frame: &Value) -> bool {
        match frame["topic"].as_str() {
            Some(TIPS) => self.tips == Some(true),
            // A completed tip also appears on the general activities feed.
            Some(ACTIVITIES) if frame["data"]["type"] == "tip" => {
                self.activities == Some(true) && self.tips == Some(false)
            }
            Some(ACTIVITIES) => self.activities == Some(true),
            Some(CHAT) => self.chat == Some(true),
            _ => false,
        }
    }

    fn response(&mut self, frame: &Value, worker: &Worker) -> Result<()> {
        let error = &frame["error"];
        let accepted = Some(error.is_null() || error == false || error == "");
        match frame["nonce"].as_str() {
            Some(TIPS) => self.tips = accepted,
            Some(ACTIVITIES) => self.activities = accepted,
            Some(CHAT) => self.chat = accepted,
            _ => return Ok(()),
        }
        worker.set(match (self.activities, self.chat, self.tips) {
            (Some(false), Some(false), Some(false)) => return Err(Failure::Rejected),
            (Some(true), Some(true), _) => Status::Connected,
            (Some(true), Some(false), _) => Status::ActivitiesOnly,
            (Some(false), Some(true), Some(false)) => Status::ChatOnly,
            (Some(false), Some(true), Some(true)) => Status::ChatAndTips,
            (Some(false), Some(false), Some(true)) => Status::TipsOnly,
            _ => Status::Connecting,
        });
        Ok(())
    }
}

fn astro(worker: &mut Worker, room: &str, token: &str, token_type: &str) -> Result<()> {
    let mut url = ASTRO.to_owned();
    let mut topics = Topics::default();
    loop {
        let mut socket = Socket::open(worker, &url)?;
        url = astro_session(&mut socket, worker, room, token, token_type, &mut topics)?;
        worker.wait(Duration::from_millis(300))?;
    }
}

fn astro_session(
    socket: &mut Socket<impl std::io::Read + std::io::Write>,
    worker: &mut Worker,
    room: &str,
    token: &str,
    token_type: &str,
    topics: &mut Topics,
) -> Result<String> {
    if socket.json(worker, 12)?["type"] != "welcome" {
        return Err(Failure::Retry);
    }
    if !topics.ready() {
        for topic in [TIPS, ACTIVITIES, CHAT] {
            socket.send(
                worker,
                json!({
                    "type": "subscribe", "nonce": topic, "data": {
                        "topic": topic, "room": room, "token": token, "token_type": token_type
                    }
                })
                .to_string(),
            )?;
            worker.wait(Duration::from_millis(130))?;
        }
    }
    loop {
        let frame = socket.json(worker, if topics.ready() { 75 } else { 12 })?;
        match frame["type"].as_str() {
            Some("response") => topics.response(&frame, worker)?,
            Some("message") if topics.accepts(&frame) => {
                if let Some(event) = astro_event(&frame) {
                    worker.emit(event);
                }
            }
            Some("reconnect") => {
                if !topics.ready() {
                    return Err(Failure::Retry);
                }
                let token = frame["data"]["reconnect_token"]
                    .as_str()
                    .filter(|s| credential(s))
                    .ok_or(Failure::Retry)?;
                return Ok(format!(
                    "{ASTRO}?reconnect_token={}",
                    utf8_percent_encode(token, NON_ALPHANUMERIC)
                ));
            }
            _ => (),
        }
    }
}

fn astro_event(frame: &Value) -> Option<Event> {
    let data = &frame["data"];
    let mut event = match frame["topic"].as_str()? {
        TIPS => {
            if data["status"] != "success" || data["approved"] != "allowed" {
                return None;
            }
            let tip = &data["donation"];
            let mut event = Event::new(Provider::StreamElements, Kind::Donation);
            event.event_id = id(&data["_id"]);
            event.name = first(&[&tip["user"]["displayName"], &tip["user"]["username"]]);
            event.message = first(&[&tip["message"]]);
            event.amount = number(&tip["amount"])?;
            event.currency = first(&[&tip["currency"]]);
            event
        }
        CHAT => {
            let data = data.get("data").filter(|v| v.is_object()).unwrap_or(data);
            let mut event = Event::new(Provider::StreamElements, Kind::Chat);
            if data["broadcaster_user_id"].is_string() {
                event.chatter.eventsub(data);
            }
            let sender = ["sender", "user", "author", "authorDetails"]
                .iter()
                .find_map(|k| data.get(k).filter(|v| !v.is_null()))
                .unwrap_or(&Value::Null);
            event.name = first(&[
                &sender["displayName"],
                &sender["username"],
                sender,
                &data["displayName"],
                &data["chatter_user_name"],
                &data["chatter_user_login"],
                &data["username"],
            ]);
            event.message = first(&[
                &data["message"]["text"],
                &data["message"],
                &data["text"],
                &data["content"],
                &data["snippet"]["displayMessage"],
            ]);
            event.chat_id = ["message_id", "messageId", "id"]
                .iter()
                .map(|k| id(&data[k]))
                .find(|v| !v.is_empty())
                .unwrap_or_default();
            event
        }
        ACTIVITIES => {
            let values = &data["data"];
            if !values.is_object() {
                return None;
            }
            let kind = match data["type"].as_str()? {
                "tip" | "charityCampaignDonation" => Kind::Donation,
                "subscriber" if values["gifted"] != true && values["isGift"] != true => Kind::Sub,
                "communityGiftPurchase" => Kind::Gift,
                "cheer" => Kind::Bits,
                _ => return None,
            };
            let mut event = Event::new(Provider::StreamElements, kind);
            event.name = first(&[&values["displayName"], &values["username"]]);
            event.message = first(&[&values["message"]]);
            let amount = ["amount", "total", "bits", "count"].iter().find_map(|key| {
                let field = &values[key];
                let value = number(field).or_else(|| number(&field["value"]))?;
                Some((value, &field["currency"]))
            });
            let (value, currency) = match amount {
                Some(pair) => pair,
                None if kind == Kind::Donation => return None,
                None => (1., &Value::Null),
            };
            event.amount = value;
            let currency = first(&[&values["currency"], currency]);
            if !currency.is_empty() || kind == Kind::Donation {
                event.currency = currency;
            }
            event
        }
        _ => return None,
    };
    if event.event_id.is_empty() {
        event.event_id = id(&frame["id"]);
    }
    event.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Feed;

    #[test]
    fn reject_invalid_input_before_connecting() {
        let mut good = Config::Chat {
            channel: " #FayNominaal ".into(),
        };
        assert!(prepare(&mut good));
        assert!(matches!(good, Config::Chat { channel } if channel == "faynominaal"));
        for mut invalid in [
            Config::Chat {
                channel: "fay\r\nJOIN #other".into(),
            },
            Config::Tipeee {
                key: "https://example.org".into(),
            },
            Config::Twitch {
                client: "client".into(),
                token: "oauth:".into(),
            },
            Config::Twitch {
                client: "client\nX-Header: test".into(),
                token: "test".into(),
            },
            Config::StreamElements {
                room: "abcdef".into(),
                token: "test".into(),
                token_type: "user-input".into(),
            },
        ] {
            assert!(!prepare(&mut invalid));
        }
    }

    #[test]
    fn astro_subscribes_and_resumes_with_encoded_token_without_replaying_messages() {
        let welcome = r#"{"type":"welcome"}"#;
        let chat = r#"{"type":"message","topic":"channel.chat.message","id":"a","data":{"chatter_user_name":"Ada","message_id":"t","message":{"text":"Hello"}}}"#;
        let reconnect = r#"{"type":"reconnect","data":{"reconnect_token":"a+b&c"}}"#;
        let mut socket = Socket::script(&[
            welcome,
            r#"{"type":"response","nonce":"channel.activities"}"#,
            r#"{"type":"response","nonce":"channel.chat.message"}"#,
            chat,
            reconnect,
        ]);
        let (feed, mut worker) = Feed::pair();
        let mut topics = Topics::default();
        let url = astro_session(
            &mut socket,
            &mut worker,
            "a12345",
            "test",
            "jwt",
            &mut topics,
        )
        .unwrap();
        assert_eq!(feed.status(), Status::Connected);
        assert_eq!(
            url,
            "wss://astro.streamelements.com/?reconnect_token=a%2Bb%26c"
        );
        let commands = socket.sent();
        assert_eq!(commands.len(), 3);
        for (command, topic) in commands.iter().zip([TIPS, ACTIVITIES, CHAT]) {
            let frame: Value = serde_json::from_str(command).unwrap();
            assert_eq!(frame["type"], "subscribe");
            assert_eq!(frame["data"]["topic"], topic);
            assert_eq!(frame["data"]["room"], "a12345");
            assert_eq!(frame["data"]["token_type"], "jwt");
        }
        let mut resumed = Socket::script(&[welcome, chat, reconnect]);
        assert!(
            astro_session(
                &mut resumed,
                &mut worker,
                "a12345",
                "test",
                "jwt",
                &mut topics
            )
            .is_ok()
        );
        assert!(resumed.sent().is_empty());
        let event = feed.try_recv().unwrap();
        assert_eq!(event.name, "Ada");
        assert_eq!(event.message, "Hello");
        assert_eq!(event.chat_id, "t");
        assert_eq!(event.event_id, "a");
        assert!(feed.try_recv().is_none());
    }

    #[test]
    fn astro_keeps_the_accepted_topic_after_a_refusal_and_resume() {
        let welcome = r#"{"type":"welcome"}"#;
        let activities = r#"{"type":"response","nonce":"channel.activities"}"#;
        let chat = r#"{"type":"response","nonce":"channel.chat.message"}"#;
        let no_activities = r#"{"type":"response","nonce":"channel.activities","error":"denied"}"#;
        let no_chat = r#"{"type":"response","nonce":"channel.chat.message","error":"denied"}"#;
        let no_tips = r#"{"type":"response","nonce":"channel.tips","error":"denied"}"#;
        let tip = r#"{"type":"message","topic":"channel.activities","data":{"type":"tip","data":{"amount":2}}}"#;
        let message =
            r#"{"type":"message","topic":"channel.chat.message","data":{"message":"Hello"}}"#;
        let reconnect = r#"{"type":"reconnect","data":{"reconnect_token":"resume"}}"#;
        for (first, second, status, kind) in [
            (no_activities, chat, Status::ChatOnly, Kind::Chat),
            (chat, no_activities, Status::ChatOnly, Kind::Chat),
            (activities, no_chat, Status::ActivitiesOnly, Kind::Donation),
            (no_chat, activities, Status::ActivitiesOnly, Kind::Donation),
        ] {
            let (feed, mut worker) = Feed::pair();
            let mut topics = Topics::default();
            let mut socket =
                Socket::script(&[welcome, no_tips, first, second, tip, message, reconnect]);
            astro_session(
                &mut socket,
                &mut worker,
                "a12345",
                "test",
                "jwt",
                &mut topics,
            )
            .unwrap();
            assert_eq!(feed.status(), status);
            assert_eq!(feed.try_recv().unwrap().kind, kind);
            assert!(feed.try_recv().is_none());
            let mut resumed = Socket::script(&[welcome, tip, message, reconnect]);
            astro_session(
                &mut resumed,
                &mut worker,
                "a12345",
                "test",
                "jwt",
                &mut topics,
            )
            .unwrap();
            assert!(resumed.sent().is_empty());
            assert_eq!(feed.status(), status);
            assert_eq!(feed.try_recv().unwrap().kind, kind);
            assert!(feed.try_recv().is_none());
        }
        let (_feed, mut worker) = Feed::pair();
        let mut denied = Socket::script(&[welcome, no_chat, no_activities, no_tips]);
        let result = astro_session(
            &mut denied,
            &mut worker,
            "a12345",
            "test",
            "jwt",
            &mut Topics::default(),
        );
        assert_eq!(result, Err(Failure::Rejected));
    }

    #[test]
    fn completed_tips_use_the_public_donor_and_are_not_repeated_by_activities() {
        let tip = json!({"topic": TIPS, "type": "message", "id": "a", "data": {
            "_id": "tip1", "approved": "allowed", "status": "success",
            "donation": {"user": {"username": "Ada", "email": "unused@example.invalid"},
                "amount": "4.50", "currency": "CAD", "message": "Thanks!"}
        }});
        for (field, value) in [
            ("approved", "pending"),
            ("approved", "blocked"),
            ("status", "failed"),
        ] {
            let mut other = tip.clone();
            other["data"][field] = json!(value);
            assert!(astro_event(&other).is_none());
        }
        let text = tip.to_string();
        let mut socket = Socket::script(&[
            r#"{"type":"welcome"}"#,
            r#"{"type":"response","nonce":"channel.tips"}"#,
            r#"{"type":"response","nonce":"channel.activities"}"#,
            r#"{"type":"response","nonce":"channel.chat.message","error":"denied"}"#,
            r#"{"topic":"channel.activities","type":"message","data":{"type":"tip","data":{"amount":4.5}}}"#,
            &text,
            &text,
            r#"{"type":"reconnect","data":{"reconnect_token":"resume"}}"#,
        ]);
        let (feed, mut worker) = Feed::pair();
        astro_session(
            &mut socket,
            &mut worker,
            "a12345",
            "test",
            "apikey",
            &mut Topics::default(),
        )
        .unwrap();
        let event = feed.try_recv().unwrap();
        assert_eq!((event.kind, event.amount), (Kind::Donation, 4.5));
        assert_eq!(
            (event.name.as_str(), event.message.as_str()),
            ("Ada", "Thanks!")
        );
        assert_eq!(
            (event.currency.as_str(), event.event_id.as_str()),
            ("CAD", "tip1")
        );
        assert!(feed.try_recv().is_none());
    }

    #[test]
    fn astro_forwards_twitch_fragments_and_badges_for_rich_chat() {
        let e = astro_event(&json!({
            "topic": CHAT,
            "data": {
                "broadcaster_user_id": "123",
                "chatter_user_name": "Sam",
                "color": "#0077ff",
                "badges": [{"set_id": "moderator"}],
                "message": {
                    "text": "Hi Kappa",
                    "fragments": [{"type": "emote", "text": "Kappa", "emote": {"id": "25"}}]
                }
            }
        }))
        .unwrap();
        assert!(e.chatter.moderator);
        assert_eq!(e.chatter.channel, "123");
        assert_eq!(e.chatter.emotes, [("Kappa".into(), "25".into())]);
        assert_eq!(e.chatter.color, Some([0, 119, 255]));
    }

    #[test]
    fn astro_gift_keeps_the_activity_envelope_identity_across_replays() {
        let gift = |id| {
            json!({
                "type": "message",
                "id": id,
                "topic": ACTIVITIES,
                "data": {
                    "type": "communityGiftPurchase",
                    "provider": "twitch",
                    "data": {"username": "Kijker", "amount": 5}
                }
            })
            .to_string()
        };
        let mut socket = Socket::script(&[
            r#"{"type":"welcome"}"#,
            r#"{"type":"response","nonce":"channel.activities"}"#,
            &gift("1"),
            &gift("1"),
            &gift("2"),
            r#"{"type":"reconnect","data":{"reconnect_token":"resume"}}"#,
        ]);
        let (feed, mut worker) = Feed::pair();
        astro_session(
            &mut socket,
            &mut worker,
            "a12345",
            "test",
            "jwt",
            &mut Topics::default(),
        )
        .unwrap();
        for id in ["1", "2"] {
            let event = feed.try_recv().unwrap();
            assert_eq!(
                (event.provider, event.kind),
                (Provider::StreamElements, Kind::Gift)
            );
            assert_eq!(
                (event.name.as_str(), event.message.as_str()),
                ("Kijker", "")
            );
            assert_eq!((event.amount, event.currency.as_str()), (5., "EUR"));
            assert_eq!(event.event_id, id);
        }
        assert!(feed.try_recv().is_none());
    }

    #[test]
    fn astro_normalizes_activities_without_gifted_recipient_alerts() {
        let activity = |kind, data| {
            astro_event(&json!({
                "id": "1",
                "topic": ACTIVITIES,
                "data": {"type": kind, "data": data}
            }))
        };
        let gift = activity(
            "communityGiftPurchase",
            json!({"username": "Ada", "amount": 5}),
        )
        .unwrap();
        assert_eq!(
            (gift.kind, gift.name.as_str(), gift.amount),
            (Kind::Gift, "Ada", 5.)
        );
        assert_eq!(gift.currency, "EUR");
        let gift = activity(
            "communityGiftPurchase",
            json!({"amount": {"value": 3, "currency": "CAD"}}),
        )
        .unwrap();
        assert_eq!(gift.currency, "CAD");
        let gift = activity(
            "communityGiftPurchase",
            json!({
                "amount": {"value": "bad", "currency": "GBP"}, "total": {"value": 3, "currency": "CAD"}
            }),
        )
        .unwrap();
        assert_eq!((gift.amount, gift.currency.as_str()), (3., "CAD"));
        let tip = activity(
            "tip",
            json!({"currency": "USD", "total": {"value": 4, "currency": "CAD"}}),
        )
        .unwrap();
        assert_eq!(tip.currency, "USD");
        assert!(
            activity("tip", json!({"amount": 5}))
                .unwrap()
                .currency
                .is_empty()
        );
        assert!(activity("subscriber", json!({"isGift": true})).is_none());
        let tip = activity(
            "tip",
            json!({"displayName": "Ada", "amount": {"value": "2.75"}, "currency": "GBP"}),
        )
        .unwrap();
        assert_eq!(
            (tip.kind, tip.amount, tip.currency.as_str()),
            (Kind::Donation, 2.75, "GBP")
        );
        assert!(activity("tip", json!({"amount": "NaN"})).is_none());
        assert!(activity("tip", json!(null)).is_none());
        assert!(activity("follow", json!({})).is_none());
    }
}
