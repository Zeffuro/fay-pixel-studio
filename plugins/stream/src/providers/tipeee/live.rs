use super::{Poll, Seen, deliver};
use crate::{
    Status,
    network::{Failure, HTTPS, Result, Socket, TipeeeServer, Worker, response},
    providers::engine::Heartbeat,
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    thread,
    time::{Duration, Instant},
};

impl Poll {
    pub(crate) fn start_live(&self, mut worker: Worker, key: String) {
        let seen = self.seen.clone();
        let status = worker.status_handle();
        if thread::Builder::new()
            .name("TipeeeStream".into())
            .spawn(move || {
                let mut preferred = 3;
                while worker.check().is_ok() {
                    let result = connect(&mut worker, &seen, &key, &mut preferred);
                    let seconds = match result {
                        Err(Failure::Rejected) => {
                            worker.set(Status::Rejected);
                            return;
                        }
                        Err(Failure::Stopped) => break,
                        Err(Failure::Backoff(seconds)) => seconds,
                        _ => 25,
                    };
                    worker.set(Status::Retrying);
                    if worker.wait(Duration::from_secs(seconds)).is_err() {
                        break;
                    }
                }
                worker.set(Status::Disconnected);
            })
            .is_err()
        {
            *status.lock().unwrap() = Status::Disconnected;
        }
    }
}

fn username(reply: &Value) -> Result<&str> {
    super::check_reply(reply)?;
    let data = [&reply["data"], &reply["datas"], reply]
        .into_iter()
        .find(|v| v.is_object())
        .ok_or(Failure::Retry)?;
    let user = data.get("user").filter(|v| v.is_object()).unwrap_or(data);
    user["username"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 256 && !s.contains(char::is_control))
        .ok_or(Failure::Retry)
}

fn connect(worker: &mut Worker, seen: &Seen, key: &str, preferred: &mut u8) -> Result<()> {
    let profile = response(
        HTTPS
            .get("https://api.tipeeestream.com/v1.0/me.json")
            .query("apiKey", key)
            .call(),
        200,
    )?;
    let name = username(&profile)?;
    worker.check()?;
    let data = response(
        HTTPS
            .get("https://api.tipeeestream.com/v2.0/site/socket")
            .call(),
        200,
    )?;
    let server = TipeeeServer::parse(&data)?;
    let mut joined = false;
    for engine in [*preferred, 7 - *preferred] {
        worker.check()?;
        let mut socket = match server.open(worker, key, engine) {
            Ok(socket) => socket,
            Err(Failure::Retry) => continue,
            Err(error) => return Err(error),
        };
        let result = session(&mut socket, worker, seen, key, name, engine, &mut joined);
        if joined {
            *preferred = engine;
            return result;
        }
        if !matches!(result, Err(Failure::Retry)) {
            return result;
        }
    }
    Err(Failure::Retry)
}

fn session(
    socket: &mut Socket<impl Read + Write>,
    worker: &mut Worker,
    seen: &Seen,
    key: &str,
    name: &str,
    engine: u8,
    joined: &mut bool,
) -> Result<()> {
    let mut heartbeat = Heartbeat::open(&socket.read(worker, 8)?, Instant::now())?;
    if engine == 4 {
        heartbeat.expect_server_ping(Instant::now());
        socket.send(worker, "40".into())?;
    }
    let join_by = Instant::now() + Duration::from_secs(8);
    loop {
        let deadline = if *joined {
            heartbeat.deadline
        } else {
            heartbeat.deadline.min(join_by)
        };
        let Some(packet) = socket.read_until(worker, deadline)? else {
            if engine == 4 || deadline == join_by {
                return Err(Failure::Retry);
            }
            heartbeat.ping(socket, worker, Instant::now())?;
            continue;
        };
        if let Some(ping) = packet.strip_prefix('2') {
            socket.send(worker, format!("3{ping}"))?;
            if engine == 4 {
                heartbeat.expect_server_ping(Instant::now());
            }
        } else if packet == "3" && engine == 3 {
            heartbeat.pong(Instant::now());
        } else if !*joined
            && (packet == "40"
                || packet.strip_prefix("40").is_some_and(|body| {
                    serde_json::from_str::<Value>(body).is_ok_and(|data| data.is_object())
                }))
        {
            let args = json!(["join-room", {"room": key, "username": name}]);
            socket.send(worker, format!("42{args}"))?;
            *joined = true;
            worker.set(Status::Connected);
        } else if packet.starts_with('1') || packet.starts_with("41") || packet.starts_with("44") {
            return Err(Failure::Retry);
        } else if let Some(data) = packet.strip_prefix("42") {
            let Ok(args) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            if args[0] == "unauthorized" {
                return Err(Failure::Rejected);
            } else if *joined && args[0] == "new-event" {
                worker.check()?;
                deliver(worker, seen, &args[1], None)?;
            } else if matches!(args[0].as_str(), Some("error" | "connect_error")) {
                return Err(Failure::Retry);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Feed, Kind, Provider};

    const OPEN: &str = r#"0{"pingInterval":25000,"pingTimeout":20000}"#;
    const SUB: &str = r#"42["new-event",{"event":{"id":789,"ref":"sub:789","type":"subscription","parameters":{"username":"Ada"}}}]"#;

    #[test]
    fn wrapped_profiles_must_contain_a_valid_name() {
        assert_eq!(
            username(&json!({"code": 403, "message": "private"})),
            Err(Failure::Rejected)
        );
        assert_eq!(username(&json!({"status": 429})), Err(Failure::Backoff(25)));
        for data in [
            json!({"username": "Kai"}),
            json!({"data": {"user": {"username": "Kai"}}}),
            json!({"datas": {"username": "Kai"}}),
        ] {
            assert_eq!(username(&data), Ok("Kai"));
        }
        for data in [
            json!({"username": " "}),
            json!({"user": "Kai"}),
            json!({"username": "a\nb"}),
        ] {
            assert_eq!(username(&data), Err(Failure::Retry));
        }
    }

    #[test]
    fn engine_four_joins_once_and_new_events_share_poll_aliases_after_reconnect() {
        let (feed, mut worker) = Feed::pair();
        let mut poll = Poll::default();
        poll.receive(
            &mut worker,
            &json!({"events": [{"id": "old", "type": "sub"}]}),
        )
        .unwrap();
        let mut socket = Socket::script(&[
            OPEN,
            r#"42["new-event",{"type":"cheer","parameters":{"amount":1}}]"#,
            r#"40{"sid":"s"}"#,
            "40",
            "2probe",
            r#"42["new-event",{"id":"old","type":"subscription"}]"#,
            SUB,
            "41",
        ]);
        let mut joined = false;
        assert_eq!(
            session(
                &mut socket,
                &mut worker,
                &poll.seen,
                "test",
                "Kai",
                4,
                &mut joined
            ),
            Err(Failure::Retry)
        );
        assert!(joined);
        let sent = socket.sent();
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[0], "40");
        assert_eq!(
            serde_json::from_str::<Value>(sent[1].strip_prefix("42").unwrap()).unwrap(),
            json!(["join-room", {"room": "test", "username": "Kai"}])
        );
        assert_eq!(sent[2], "3probe");
        let event = feed.try_recv().unwrap();
        assert_eq!(
            (
                event.provider,
                event.kind,
                event.name.as_str(),
                event.amount
            ),
            (Provider::Tipeee, Kind::Sub, "Ada", 1.)
        );
        let (other, mut polling) = Feed::pair();
        poll.receive(
            &mut polling,
            &json!({"events": [
                {"id": "789", "type": "sub"}, {"ref": "sub:789", "type": "subscription"}
            ]}),
        )
        .unwrap();
        assert!(other.try_recv().is_none());
        let mut socket = Socket::script(&[OPEN, "40", SUB, "1"]);
        assert_eq!(
            session(
                &mut socket,
                &mut worker,
                &poll.seen,
                "test",
                "Kai",
                3,
                &mut false
            ),
            Err(Failure::Retry)
        );
        assert!(feed.try_recv().is_none());
    }

    #[test]
    fn reconnect_skips_the_replayed_subscription_and_delivers_the_next_id() {
        let seen = Seen::default();
        let first = r#"42["new-event",{"event":{"id":"701","type":"subscription","parameters":{"username":"Test"}}}]"#;
        let replay = r#"42["new-event",{"id":"701","type":"subscription","parameters":{"username":"Test"}}]"#;
        let next = r#"42["new-event",{"id":"702","type":"subscription","parameters":{"username":"Test"}}]"#;
        for (packets, id) in [
            (&[OPEN, "40", first, "41"][..], "701"),
            (&[OPEN, "40", replay, next, "41"][..], "702"),
        ] {
            let (feed, mut worker) = Feed::pair();
            let mut socket = Socket::script(packets);
            assert_eq!(
                session(
                    &mut socket,
                    &mut worker,
                    &seen,
                    "test",
                    "Kai",
                    4,
                    &mut false
                ),
                Err(Failure::Retry)
            );
            let event = feed.try_recv().unwrap();
            assert_eq!(
                (event.kind, event.name.as_str(), event.amount),
                (Kind::Sub, "Test", 1.)
            );
            assert_eq!(event.event_id, id);
            assert!(feed.try_recv().is_none());
        }
    }

    #[test]
    fn engine_three_delivers_only_reference_activities_and_skips_invalid_amounts() {
        let (feed, mut worker) = Feed::pair();
        let mut socket = Socket::script(&[
            OPEN,
            "40",
            "2",
            r#"42["other",{"type":"gift"}]"#,
            r#"42["new-event",{"type":"follow"}]"#,
            r#"42["new-event",{"type":"cheer","parameters":{"amount":"NaN"}}]"#,
            r#"42["new-event",{"type":"bits","parameters":{"amount":"bad"}}]"#,
            r#"42["new-event",{"type":"donation","parameters":{"amount":-20}}]"#,
            r#"42["new-event",{"type":"subscription.gift","id":13,"parameters":{"username":"Jo","amount":"5"}}]"#,
            r#"42["new-event",{"type":"gift","id":13,"ref":"batch"}]"#,
            r#"42["new-event",{"type":"subscription","ref":"batch"}]"#,
            r#"42["new-event",{"type":"gift","id":14}]"#,
            r#"42["new-event",{"type":"cheer","id":"ch1","parameters":{"amount":"120"}}]"#,
            r#"42["new-event",{"type":"bits","parameters.amount":12}]"#,
            r#"42["new-event",{"type":"donation","parameters":{"amount":"3.40"}}]"#,
            "41",
        ]);
        assert_eq!(
            session(
                &mut socket,
                &mut worker,
                &Seen::default(),
                "test",
                "Kai",
                3,
                &mut false
            ),
            Err(Failure::Retry)
        );
        assert!(socket.sent()[0].starts_with("42["));
        assert_eq!(socket.sent()[1], "3");
        for (kind, amount) in [
            (Kind::Gift, 5.),
            (Kind::Gift, 1.),
            (Kind::Bits, 120.),
            (Kind::Bits, 12.),
            (Kind::Donation, 3.4),
        ] {
            let event = feed.try_recv().unwrap();
            assert_eq!(
                (event.kind, event.amount, event.currency.as_str()),
                (kind, amount, "EUR")
            );
        }
        assert!(feed.try_recv().is_none());
    }

    #[test]
    fn errors_and_stop_do_not_join_or_process_following_events() {
        let (feed, mut worker) = Feed::pair();
        let denied = r#"42["unauthorized",{"message":"private"}]"#;
        for (packets, sent) in [
            ([OPEN, denied, "40", SUB], 0),
            ([OPEN, "40", denied, SUB], 1),
        ] {
            let mut socket = Socket::script(&packets);
            let mut joined = false;
            assert_eq!(
                session(
                    &mut socket,
                    &mut worker,
                    &Seen::default(),
                    "test",
                    "Kai",
                    3,
                    &mut joined
                ),
                Err(Failure::Rejected)
            );
            assert_eq!(socket.sent().len(), sent);
            assert!(feed.try_recv().is_none());
        }
        let mut socket = Socket::script(&[OPEN, r#"44{"message":"private"}"#, "40", SUB]);
        let mut joined = false;
        assert_eq!(
            session(
                &mut socket,
                &mut worker,
                &Seen::default(),
                "test",
                "Kai",
                3,
                &mut joined
            ),
            Err(Failure::Retry)
        );
        assert!(!joined);
        assert!(socket.sent().is_empty());
        assert!(feed.try_recv().is_none());
        drop(feed);
        let mut socket = Socket::script(&[OPEN, "40", SUB]);
        assert_eq!(
            session(
                &mut socket,
                &mut worker,
                &Seen::default(),
                "test",
                "Kai",
                4,
                &mut joined
            ),
            Err(Failure::Stopped)
        );
        assert!(socket.sent().is_empty());
    }
}
