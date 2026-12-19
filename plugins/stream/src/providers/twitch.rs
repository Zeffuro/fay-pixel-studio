mod chatter;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::{
    Event, Kind, Provider, Status,
    event::{first, id, number},
    network::{CHAT, Failure, HTTPS, Result, Socket, TWITCH, Worker, response},
};

pub(super) fn chat(worker: &mut Worker, channel: &str) -> Result<()> {
    let mut socket = Socket::open(worker, CHAT)?;
    receive_chat(worker, channel, &mut socket)
}

fn receive_chat(
    worker: &mut Worker,
    channel: &str,
    socket: &mut Socket<impl std::io::Read + std::io::Write>,
) -> Result<()> {
    *worker.identity.lock().unwrap() = channel.to_owned();
    // Twitch's read-only IRC guests use a public PASS placeholder and a disposable nickname.
    let guest = rand::random_range(100_000_000..1_000_000_000);
    for command in [
        "CAP REQ :twitch.tv/tags twitch.tv/commands".into(),
        "PASS SCHMOOPIIE".into(),
        format!("NICK justinfan{guest}"),
        format!("JOIN #{channel}"),
    ] {
        socket.send(worker, format!("{command}\r\n"))?;
    }
    let mut joined = false;
    loop {
        for line in socket.read(worker, if joined { 360 } else { 12 })?.lines() {
            worker.check()?;
            if let Some(ping) = line.strip_prefix("PING ") {
                if ping.contains('\r') {
                    return Err(Failure::Retry);
                }
                socket.send(worker, format!("PONG {ping}\r\n"))?;
                continue;
            }
            if let Some((tags, rest)) = line.strip_prefix('@').and_then(|line| line.split_once(' '))
                && let Some((_, room)) = rest.split_once(" ROOMSTATE #")
                && room.eq_ignore_ascii_case(channel)
                && let Some(id) = tags.split(';').find_map(|s| s.strip_prefix("room-id="))
                && id.len() <= 20
                && id.bytes().all(|b| b.is_ascii_digit())
            {
                *worker.room.lock().unwrap() = id.to_owned();
            }
            if let Some(event) = irc(line, channel, &mut joined)? {
                if !event.chatter.channel.is_empty() {
                    worker
                        .room
                        .lock()
                        .unwrap()
                        .clone_from(&event.chatter.channel);
                }
                worker.emit(event);
            }
            if joined {
                worker.set(Status::Connected);
            }
        }
    }
}

fn display_name(raw: &str) -> String {
    let mut name = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        name.push(if c == '\\' {
            match chars.next() {
                Some('s') => ' ',
                Some(':') => ';',
                Some('r' | 'n') => continue,
                Some(c) => c,
                None => break,
            }
        } else {
            c
        });
    }
    name
}

fn irc(line: &str, channel: &str, joined: &mut bool) -> Result<Option<Event>> {
    let (tags, line) = line
        .strip_prefix('@')
        .and_then(|s| s.split_once(' '))
        .unwrap_or(("", line));
    let Some((prefix, rest)) = line.strip_prefix(':').and_then(|s| s.split_once(' ')) else {
        return Ok(None);
    };
    if rest == "RECONNECT" {
        return Err(Failure::Retry);
    }
    let Some((command, rest)) = rest.split_once(" #") else {
        return Ok(None);
    };
    let (room, message) = rest.split_once(" :").unwrap_or((rest, ""));
    if !room.eq_ignore_ascii_case(channel) || !matches!(command, "PRIVMSG" | "ROOMSTATE" | "JOIN") {
        return Ok(None);
    }
    *joined = true;
    if command != "PRIVMSG" {
        return Ok(None);
    }
    let mut event = Event::new(Provider::Chat, Kind::Chat);
    for (tag, value) in tags.split(';').filter_map(|s| s.split_once('=')) {
        match tag {
            "bits" if !matches!(value, "" | "0") => return Ok(None),
            "display-name" => event.name = display_name(value),
            "id" if value.len() <= 256 => event.chat_id = value.into(),
            _ => event.chatter.tag(tag, value, message),
        }
    }
    if event.name.is_empty() {
        event.name = prefix.split('!').next().unwrap_or_default().into();
    }
    event.message = message.into();
    Ok(event.finish())
}

const CHAT_TOPIC: &str = "channel.chat.message";
const TOPICS: [&str; 5] = [
    CHAT_TOPIC,
    "channel.subscribe",
    "channel.subscription.message",
    "channel.subscription.gift",
    "channel.cheer",
];

fn user_id<'a>(info: &'a Value, client: &str) -> Result<&'a str> {
    let scopes = info["scopes"].as_array().ok_or(Failure::Rejected)?;
    if info["client_id"] != client
        || !crate::SCOPES
            .iter()
            .all(|scope| scopes.iter().any(|v| v == scope))
    {
        return Err(Failure::Rejected);
    }
    info["user_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Failure::Rejected)
}

fn validate(worker: &mut Worker, client: &str, token: &mut String) -> Result<(String, Duration)> {
    for attempt in 0..=1 {
        worker.check()?;
        let reply = HTTPS
            .get("https://id.twitch.tv/oauth2/validate")
            .header("Authorization", format!("OAuth {token}"))
            .call()
            .map_err(|_| Failure::Retry)?;
        if attempt == 0 && reply.status().as_u16() == 401 && worker.oauth.is_some() {
            crate::oauth::refresh(worker, client, token)?;
            continue;
        }
        let info = response(Ok(reply), 200)?;
        let uid = user_id(&info, client)?.to_owned();
        let ttl = info["expires_in"].as_u64().unwrap_or(3600);
        if attempt == 0 && ttl < 120 && worker.oauth.is_some() {
            crate::oauth::refresh(worker, client, token)?;
            continue;
        }
        crate::oauth::persist(worker, client, token);
        *worker.identity.lock().unwrap() = info["login"].as_str().unwrap_or_default().into();
        worker.room.lock().unwrap().clone_from(&uid);
        return Ok((
            uid,
            Duration::from_secs(ttl.saturating_sub(90).clamp(20, 3450)),
        ));
    }
    Err(Failure::Rejected)
}

fn subscription(topic: &str, uid: &str, session: &str) -> Value {
    let mut condition = json!({"broadcaster_user_id": uid});
    if topic == CHAT_TOPIC {
        condition["user_id"] = uid.into();
    }
    json!({
        "type": topic, "version": "1", "condition": condition,
        "transport": {"method": "websocket", "session_id": session}
    })
}

fn welcome(worker: &Worker, url: &str) -> Result<(Socket, String, u64)> {
    if url != TWITCH
        && !url.starts_with(&format!("{TWITCH}?"))
        && !url.starts_with("wss://eventsub.wss.twitch.tv?")
    {
        return Err(Failure::Rejected);
    }
    let mut socket = Socket::open(worker, url)?;
    let frame = socket.json(worker, 12)?;
    if frame["metadata"]["message_type"] != "session_welcome" {
        return Err(Failure::Retry);
    }
    let session = &frame["payload"]["session"];
    let ident = session["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Failure::Retry)?;
    let timeout = session["keepalive_timeout_seconds"]
        .as_u64()
        .unwrap_or(10)
        .clamp(5, 120);
    Ok((socket, ident.into(), timeout + 5))
}

pub(super) fn eventsub(worker: &mut Worker, client: &str, token: &mut String) -> Result<()> {
    let (uid, mut interval) = validate(worker, client, token)?;
    let mut validated = Instant::now();
    let (mut socket, session, mut timeout) = welcome(worker, TWITCH)?;
    for topic in TOPICS {
        worker.check()?;
        let body = subscription(topic, &uid, &session);
        response(
            HTTPS
                .post("https://api.twitch.tv/helix/eventsub/subscriptions")
                .header("Authorization", format!("Bearer {token}"))
                .header("Client-Id", client)
                .header("Content-Type", "application/json")
                .send(body.to_string()),
            202,
        )?;
    }
    worker.set(Status::Connected);
    loop {
        worker.stats.update(&uid, client, token);
        let frame = socket.json(worker, timeout)?;
        match frame["metadata"]["message_type"].as_str() {
            Some("notification") => {
                if let Some(event) = notification(&frame) {
                    worker.emit(event);
                }
            }
            Some("session_reconnect") => {
                let url = frame["payload"]["session"]["reconnect_url"]
                    .as_str()
                    .ok_or(Failure::Retry)?;
                let (replacement, _, next_timeout) = welcome(worker, url)?;
                drain_old(worker, &mut socket)?;
                socket = replacement;
                timeout = next_timeout;
            }
            Some("revocation") => return Err(Failure::Rejected),
            _ => (),
        }
        if validated.elapsed() >= interval {
            let (current, next) = validate(worker, client, token)?;
            interval = next;
            if current != uid {
                return Err(Failure::Rejected);
            }
            validated = Instant::now();
        }
    }
}

fn drain_old(
    worker: &mut Worker,
    socket: &mut Socket<impl std::io::Read + std::io::Write>,
) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        let Ok(frame) = socket.json(worker, 1) else {
            break;
        };
        match frame["metadata"]["message_type"].as_str() {
            Some("notification") => {
                if let Some(event) = notification(&frame) {
                    worker.emit(event);
                }
            }
            Some("revocation") => return Err(Failure::Rejected),
            _ => (),
        }
    }
    worker.check()
}

fn notification(frame: &Value) -> Option<Event> {
    let payload = &frame["payload"];
    let data = &payload["event"];
    let (kind, amount) = match payload["subscription"]["type"].as_str()? {
        CHAT_TOPIC if data["cheer"].is_null() => (Kind::Chat, 0.),
        "channel.subscribe" if data["is_gift"] != true => (Kind::Sub, 1.),
        "channel.subscription.message" => {
            (Kind::Sub, number(&data["cumulative_months"]).unwrap_or(1.))
        }
        "channel.subscription.gift" => (Kind::Gift, number(&data["total"]).unwrap_or(1.)),
        "channel.cheer" => (Kind::Bits, number(&data["bits"])?),
        _ => return None,
    };
    let mut event = Event::new(Provider::Twitch, kind);
    event.amount = amount;
    event.name = first(&[&data["chatter_user_name"], &data["user_name"]]);
    event.message = first(&[&data["message"]["text"], &data["message"]]);
    event.event_id = id(&frame["metadata"]["message_id"]);
    if kind == Kind::Chat {
        event.chat_id = id(&data["message_id"]);
        event.chatter.eventsub(data);
    }
    if kind == Kind::Sub {
        event.resub = number(&data["cumulative_months"]).unwrap_or_default() as u32;
    }
    event.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Feed, Router};

    #[test]
    fn reconnect_drains_pending_notifications_once_and_honors_revocation() {
        let (feed, mut worker) = Feed::pair();
        let message = json!({
            "metadata": {"message_type": "notification", "message_id": "old"},
            "payload": {"subscription": {"type": "channel.cheer"}, "event": {"bits": 5}}
        })
        .to_string();
        let mut old = Socket::script(&[&message, &message]);
        drain_old(&mut worker, &mut old).unwrap();
        assert_eq!(feed.try_recv().unwrap().amount, 5.);
        assert!(feed.try_recv().is_none());
        let mut revoked = Socket::script(&[r#"{"metadata":{"message_type":"revocation"}}"#]);
        assert_eq!(drain_old(&mut worker, &mut revoked), Err(Failure::Rejected));
    }

    #[test]
    fn guest_session_joins_one_room_pongs_and_only_reads_regular_chat() {
        let mut socket = Socket::script(&[
            "PING :tmi.twitch.tv\r\n@room-id=987 :tmi.twitch.tv ROOMSTATE #fay\r\n",
            "@id=other :person!x PRIVMSG #someone :hi\r\n@bits=100 :viewer!x PRIVMSG #fay :cheer100\r\n",
            "@id=first;display-name=A\\sB :ab!x PRIVMSG #fay :hi RECONNECT\r\n",
            "@id=first :ab!x PRIVMSG #fay :hi RECONNECT\r\n",
            ":tmi.twitch.tv RECONNECT\r\n",
        ]);
        let (feed, mut worker) = Feed::pair();
        assert_eq!(
            receive_chat(&mut worker, "fay", &mut socket),
            Err(Failure::Retry)
        );
        assert_eq!(feed.status(), Status::Connected);
        assert_eq!(feed.room(), "987");
        assert_eq!(feed.identity(), "fay");
        let sent = socket.sent();
        assert_eq!(sent.len(), 5);
        assert_eq!(sent[0], "CAP REQ :twitch.tv/tags twitch.tv/commands\r\n");
        assert_eq!(sent[1], "PASS SCHMOOPIIE\r\n");
        assert!(sent[2].starts_with("NICK justinfan"));
        assert_eq!(sent[3], "JOIN #fay\r\n");
        assert_eq!(sent[4], "PONG :tmi.twitch.tv\r\n");
        let event = feed.try_recv().unwrap();
        assert_eq!(event.name, "A B");
        assert_eq!(event.message, "hi RECONNECT");
        assert_eq!(event.chat_id, "first");
        assert!(feed.try_recv().is_none());

        let mut router = Router::default();
        assert!(router.accept(&event));
        let same = alert(
            CHAT_TOPIC,
            json!({"message_id": "first", "message": {"text": "hi RECONNECT"}}),
        )
        .unwrap();
        assert!(!router.accept(&same));
    }

    fn alert(topic: &str, data: Value) -> Option<Event> {
        notification(&json!({
            "metadata": {"message_id": "id"},
            "payload": {"subscription": {"type": topic}, "event": data}
        }))
    }

    #[test]
    fn eventsub_filters_individual_gifts_and_chat_cheers_and_preserves_totals() {
        let chat = alert(
            CHAT_TOPIC,
            json!({"chatter_user_name": "Lee", "message": {"text": "hello"}}),
        )
        .unwrap();
        assert_eq!(
            (chat.kind, chat.name.as_str(), chat.message.as_str()),
            (Kind::Chat, "Lee", "hello")
        );
        assert!(
            alert(
                CHAT_TOPIC,
                json!({"cheer": {"bits": 5}, "message": {"text": "hi"}})
            )
            .is_none()
        );
        assert!(alert("channel.subscribe", json!({"is_gift": true})).is_none());
        let gift = alert("channel.subscription.gift", json!({"total": 5})).unwrap();
        assert_eq!((gift.kind, gift.amount), (Kind::Gift, 5.));
        let bits = alert("channel.cheer", json!({"bits": 100, "message": "Cheer100"})).unwrap();
        assert_eq!(
            (bits.kind, bits.amount, bits.message.as_str()),
            (Kind::Bits, 100., "Cheer100")
        );
        let sub = alert(
            "channel.subscription.message",
            json!({"cumulative_months": 12, "user_name": "Ada"}),
        )
        .unwrap();
        assert_eq!(
            (sub.kind, sub.amount, sub.resub, sub.name.as_str()),
            (Kind::Sub, 12., 12, "Ada")
        );
    }

    #[test]
    fn eventsub_requires_matching_client_and_scopes_and_chat_user_id() {
        let mut info = json!({
            "client_id": "test",
            "user_id": "123",
            "scopes": ["user:read:chat", "bits:read", "channel:read:subscriptions"]
        });
        assert_eq!(user_id(&info, "other"), Err(Failure::Rejected));
        assert_eq!(user_id(&info, "test"), Ok("123"));
        info["scopes"].as_array_mut().unwrap().pop();
        assert_eq!(user_id(&info, "test"), Err(Failure::Rejected));
        for topic in TOPICS {
            let body = subscription(topic, "123", "session");
            assert_eq!(body["transport"]["method"], "websocket");
            assert_eq!(body["transport"]["session_id"], "session");
            assert_eq!(body["condition"]["broadcaster_user_id"], "123");
            assert_eq!(
                body["condition"].get("user_id").is_some(),
                topic == CHAT_TOPIC
            );
        }
    }
}
