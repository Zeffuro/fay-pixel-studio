use super::engine::Heartbeat;
use std::{
    io::{Read, Write},
    time::{Duration, Instant},
};

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

use crate::{
    Event, Kind, Provider, Status,
    event::{first, id, number},
    network::{Failure, Result, STREAMLABS, Socket, Worker},
};

pub(super) fn run(worker: &mut Worker, token: &str) -> Result<()> {
    let mut socket = Socket::open(worker, &endpoint(token))?;
    session(&mut socket, worker)
}

fn endpoint(token: &str) -> String {
    format!(
        "{STREAMLABS}?EIO=3&transport=websocket&token={}",
        utf8_percent_encode(token, NON_ALPHANUMERIC)
    )
}

fn session(socket: &mut Socket<impl Read + Write>, worker: &mut Worker) -> Result<()> {
    let mut heartbeat = Heartbeat::open(&socket.read(worker, 12)?, Instant::now())?;
    let mut connecting = Some(Instant::now() + Duration::from_secs(12));
    loop {
        let deadline = connecting.map_or(heartbeat.deadline, |at| at.min(heartbeat.deadline));
        let Some(packet) = socket.read_until(worker, deadline)? else {
            if connecting == Some(deadline) {
                return Err(Failure::Retry);
            }
            heartbeat.ping(socket, worker, Instant::now())?;
            continue;
        };
        match packet.as_str() {
            "1" | "41" => return Err(Failure::Retry),
            "2" => socket.send(worker, "3".into())?,
            "3" => heartbeat.pong(Instant::now()),
            "40" => {
                connecting = None;
                worker.set(Status::Connected);
            }
            text if text.starts_with("44") => return Err(Failure::Rejected),
            text if text.starts_with("42") => {
                let Ok(payload) = serde_json::from_str::<Value>(&text[2..]) else {
                    continue;
                };
                match payload[0].as_str() {
                    Some("unauthorized" | "connect_error") => return Err(Failure::Rejected),
                    Some("error") => {
                        let error =
                            first(&[&payload[1]["message"], &payload[1]]).to_ascii_lowercase();
                        if error.contains("token") || error.contains("unauthorized") {
                            return Err(Failure::Rejected);
                        }
                        return Err(Failure::Retry);
                    }
                    Some("event") if connecting.is_none() => receive(worker, &payload[1])?,
                    _ => (),
                }
            }
            _ => (),
        }
    }
}

fn gifter(row: &Value) -> Option<&str> {
    row["gifter"].as_str().filter(|s| !s.trim().is_empty())
}

fn receive(worker: &mut Worker, data: &Value) -> Result<()> {
    let Some(rows) = data["message"].as_array() else {
        return Ok(());
    };
    let service = match &data["for"] {
        Value::String(value) => Some(value.as_str()),
        Value::Null => None,
        _ => return Ok(()),
    };
    let kind = match (data["type"].as_str(), service) {
        (Some("donation"), None | Some("" | "streamlabs")) => Kind::Donation,
        (Some("superchat"), Some("youtube_account")) => Kind::Donation,
        (Some("bits"), Some("twitch_account")) => Kind::Bits,
        (Some("subscription"), Some("twitch_account" | "youtube_account")) => Kind::Sub,
        _ => return Ok(()),
    };
    let batch = id(&data["event_id"]);
    // A Twitch gift bundle can contain one row per recipient.
    let groups =
        rows.chunk_by(|a, b| kind == Kind::Sub && gifter(a).is_some() && gifter(a) == gifter(b));
    for (index, group) in groups.enumerate() {
        worker.check()?;
        let row = &group[0];
        let Some(mut event) = normalize(kind, row, service, group.len()) else {
            continue;
        };
        // A membership's id may be its channel id across multiple renewals.
        if kind != Kind::Sub {
            event.event_id = id(&row["id"]);
        }
        if event.event_id.is_empty() {
            event.event_id = id(&row["_id"]);
        }
        if event.event_id.is_empty() && !batch.is_empty() {
            event.event_id = format!("{batch}:{index}");
        }
        worker.emit(event);
    }
    Ok(())
}

fn normalize(kind: Kind, row: &Value, service: Option<&str>, count: usize) -> Option<Event> {
    let mut event = Event::new(Provider::Streamlabs, kind);
    event.name = first(&[&row["name"], &row["from"]]);
    event.message = first(&[&row["message"], &row["comment"]]);
    event.currency = first(&[&row["currency"]]);
    event.amount = match kind {
        Kind::Donation if service == Some("youtube_account") => {
            number(&row["amount"])? / 1_000_000.
        }
        Kind::Donation | Kind::Bits => number(&row["amount"])?,
        Kind::Sub if gifter(row).is_some() || row["gifted"] == true => {
            event.kind = Kind::Gift;
            event.name = gifter(row).unwrap_or_default().into();
            count as f64
        }
        Kind::Sub if !event.name.is_empty() => {
            let months = number(&row["months"]).unwrap_or(1.);
            if months > 1. {
                event.resub = months as u32;
            }
            months
        }
        _ => return None,
    };
    event.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, Feed, providers::prepare};

    const OPEN: &str = r#"0{"sid":"s","pingInterval":25000,"pingTimeout":5000}"#;
    const TIPS: &str = r#"42["event",{"type":"donation","event_id":"batch","message":[
        {"name":"Ada","amount":"13.37","currency":"USD","message":"Thanks","id":9},
        {"name":"Bob","amount":3,"currency":"EUR"},
        {"from":"Cy","amount":"2.00","currency":"GBP"}
    ]}]"#;

    #[test]
    fn token_is_one_query_parameter_on_the_fixed_socket_endpoint() {
        assert_eq!(
            endpoint("a/b+c?&token=#"),
            "wss://sockets.streamlabs.com/socket.io/?EIO=3&transport=websocket&token=a%2Fb%2Bc%3F%26token%3D%23"
        );
        for token in ["", "http://example.org", "line\r\nbreak"] {
            assert!(!prepare(&mut Config::Streamlabs {
                token: token.into()
            }));
        }
    }

    #[test]
    fn receive_after_connect_and_skip_replays_across_reconnects() {
        let (feed, mut worker) = Feed::pair();
        let early = r#"42["event",{"type":"donation","message":[{"amount":1}]}]"#;
        let mut socket = Socket::script(&[OPEN, early, "40", "2", "42bad", TIPS, "41"]);
        assert_eq!(session(&mut socket, &mut worker), Err(Failure::Retry));
        assert_eq!(socket.sent(), ["3"]);
        assert_eq!(feed.status(), Status::Connected);
        let tip = feed.try_recv().unwrap();
        assert_eq!(
            (tip.provider, tip.kind),
            (Provider::Streamlabs, Kind::Donation)
        );
        assert_eq!((tip.name.as_str(), tip.message.as_str()), ("Ada", "Thanks"));
        assert_eq!((tip.amount, tip.currency.as_str()), (13.37, "USD"));
        assert_eq!(feed.try_recv().unwrap().name, "Bob");
        assert_eq!(feed.try_recv().unwrap().name, "Cy");
        let mut reconnect = Socket::script(&[OPEN, "40", TIPS, "1"]);
        assert_eq!(session(&mut reconnect, &mut worker), Err(Failure::Retry));
        assert!(feed.try_recv().is_none());
    }

    #[test]
    fn deliver_resubs_cheers_and_gift_bundles_once_per_gifter() {
        let (feed, mut worker) = Feed::pair();
        let mut socket = Socket::script(&[
            OPEN,
            "40",
            r#"42["event",{"type":"subscription","for":"twitch_account","message":[
                {"name":"Ada","months":7,"sub_type":"resub","message":"Hi","_id":"a"},
                {"name":"Ben","gifter":"Cy","months":3,"_id":"b"},
                {"name":"Dee","gifter":"Cy","months":3,"_id":"c"},
                {"name":"Eva","gifter":"Fay","_id":"d"}
            ]}]"#,
            r#"42["event",{"type":"bits","for":"twitch_account","message":[{"name":"Cy","amount":"42"}]}]"#,
            "1",
        ]);
        assert_eq!(session(&mut socket, &mut worker), Err(Failure::Retry));
        let sub = feed.try_recv().unwrap();
        assert_eq!(
            (sub.kind, sub.amount, sub.resub, sub.message.as_str()),
            (Kind::Sub, 7., 7, "Hi")
        );
        for (name, count) in [("Cy", 2.), ("Fay", 1.)] {
            let gift = feed.try_recv().unwrap();
            assert_eq!(
                (gift.kind, gift.name.as_str(), gift.amount),
                (Kind::Gift, name, count)
            );
        }
        let bits = feed.try_recv().unwrap();
        assert_eq!((bits.kind, bits.amount), (Kind::Bits, 42.));
        assert!(feed.try_recv().is_none());
    }

    #[test]
    fn convert_superchat_micros_and_ignore_non_member_follows_and_invalid_tips() {
        let (feed, mut worker) = Feed::pair();
        let mut socket = Socket::script(&[
            OPEN,
            "40",
            r#"42["event",{"type":"follow","for":"youtube_account","message":[{"name":"Ada"}]}]"#,
            r#"42["event",{"type":"donation","for":"streamlabs","message":[{},{"amount":-2},{"amount":"NaN"}]}]"#,
            r#"42["event",{"type":"donation","for":"unknown","message":[{"amount":1}]}]"#,
            r#"42["event",{"type":"superchat","for":"youtube_account","message":[
                {"name":"Ada","comment":"Hey","currency":"USD","amount":"2500000"}
            ]}]"#,
            r#"42["event",{"type":"subscription","for":"youtube_account","message":[{"name":"Bill","months":1}]}]"#,
            "1",
        ]);
        assert_eq!(session(&mut socket, &mut worker), Err(Failure::Retry));
        let tip = feed.try_recv().unwrap();
        assert_eq!(
            (tip.kind, tip.amount, tip.message.as_str()),
            (Kind::Donation, 2.5, "Hey")
        );
        let member = feed.try_recv().unwrap();
        assert_eq!((member.kind, member.resub), (Kind::Sub, 0));
        assert!(feed.try_recv().is_none());
    }

    #[test]
    fn heartbeat_timers_are_bounded_and_only_matching_pongs_extend_deadlines() {
        let (_feed, worker) = Feed::pair();
        let mut socket = Socket::script(&[]);
        let now = Instant::now();
        for packet in [
            "40",
            "0{}",
            r#"0{"pingInterval":1,"pingTimeout":5000}"#,
            r#"0{"pingInterval":25000,"pingTimeout":18446744073709551615}"#,
        ] {
            assert!(matches!(Heartbeat::open(packet, now), Err(Failure::Retry)));
        }
        let mut heartbeat = Heartbeat::open(OPEN, now).unwrap();
        let at = |seconds| now + Duration::from_secs(seconds);
        heartbeat.pong(at(4));
        assert_eq!(heartbeat.deadline, at(25));
        heartbeat.ping(&mut socket, &worker, at(25)).unwrap();
        assert_eq!(heartbeat.deadline, at(30));
        heartbeat.pong(at(26));
        assert_eq!(heartbeat.deadline, at(51));
        heartbeat.ping(&mut socket, &worker, at(51)).unwrap();
        assert_eq!(
            heartbeat.ping(&mut socket, &worker, at(56)),
            Err(Failure::Retry)
        );
        assert_eq!(socket.sent(), ["2", "2"]);
    }

    #[test]
    fn authentication_errors_stop_retries_and_dropped_feed_stops_reads() {
        let (feed, mut worker) = Feed::pair();
        let mut socket = Socket::script(&[OPEN, r#"44{"message":"private"}"#, "40", TIPS]);
        assert_eq!(session(&mut socket, &mut worker), Err(Failure::Rejected));
        let mut socket = Socket::script(&[
            OPEN,
            "40",
            r#"42["error",{"message":"Invalid token"}]"#,
            TIPS,
        ]);
        assert_eq!(session(&mut socket, &mut worker), Err(Failure::Rejected));
        assert!(feed.try_recv().is_none());
        drop(feed);
        let mut socket = Socket::script(&[OPEN, "40", TIPS]);
        assert_eq!(session(&mut socket, &mut worker), Err(Failure::Stopped));
    }
}
