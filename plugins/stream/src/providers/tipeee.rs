mod live;

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use serde_json::Value;

use crate::{
    Event, Kind, Provider, Status,
    event::{History, Scope, first, id, number},
    network::{Failure, HTTPS, Result, Worker, response},
};

pub(crate) struct Poll {
    started: i64,
    baseline: bool,
    seen: Seen,
}

type Seen = Arc<Mutex<Identities>>;

#[derive(Default)]
struct Identities {
    recent: History,
    // Live-only gifts and cheers must never evict the last REST page.
    page: HashSet<(Scope, String)>,
}

impl Identities {
    fn remember(&mut self, row: &Value) -> bool {
        let mut fresh = true;
        for alias in aliases(row) {
            fresh &= self.recent.remember(alias.0, &alias.1) && !self.page.contains(&alias);
        }
        fresh
    }
}

fn aliases(row: &Value) -> [(Scope, String); 2] {
    let raw = row.get("event").unwrap_or(row);
    [
        (Scope::TipeeeId, id(&raw["id"])),
        (Scope::TipeeeRef, id(&raw["ref"])),
    ]
}

impl Default for Poll {
    fn default() -> Self {
        Self {
            started: Utc::now().timestamp(),
            baseline: true,
            seen: Seen::default(),
        }
    }
}

impl Poll {
    pub(super) fn run(&mut self, worker: &mut Worker, key: &str) -> Result<()> {
        loop {
            self.fetch(worker, key, &HTTPS)?;
            worker.set(Status::Connected);
            worker.wait(Duration::from_secs(5))?;
        }
    }

    fn fetch(&mut self, worker: &mut Worker, key: &str, agent: &ureq::Agent) -> Result<()> {
        worker.check()?;
        let body = response(
            agent
                .get("https://api.tipeeestream.com/v1.0/events.json")
                .query("apiKey", key)
                .query("type[]", "donation")
                .query("type[]", "subscription")
                .query("limit", "50")
                .query("order", "desc")
                .header("Accept", "application/json")
                .call(),
            200,
        )?;
        self.receive(worker, &body)
    }

    fn receive(&mut self, worker: &mut Worker, body: &Value) -> Result<()> {
        let rows = rows(body)?;
        for row in rows.iter().take(50).rev() {
            worker.check()?;
            deliver(worker, &self.seen, row, Some(self))?;
        }
        let mut seen = self.seen.lock().unwrap();
        // A fresh incomplete tip can be filled in by the socket or a later poll.
        seen.page = rows
            .iter()
            .take(50)
            .flat_map(aliases)
            .filter(|key| seen.page.contains(key) || seen.recent.contains(key))
            .collect();
        self.baseline = false;
        Ok(())
    }
}

fn deliver(worker: &mut Worker, seen: &Seen, row: &Value, poll: Option<&Poll>) -> Result<()> {
    let raw = row.get("event").unwrap_or(row);
    if poll.is_some_and(|p| p.baseline && created(raw).is_none_or(|t| t < p.started)) {
        // Historical tips may only acquire an amount on a later page.
        seen.lock().unwrap().remember(row);
        return Ok(());
    }
    let Some(event) = normalize(raw) else {
        return Ok(());
    };
    if poll.is_some() && event.event_id.is_empty() {
        return Ok(());
    }
    let fresh = seen.lock().unwrap().remember(row);
    if fresh {
        worker.emit_polled(event)?;
    }
    Ok(())
}

fn created(raw: &Value) -> Option<i64> {
    let time = raw["created_at"].as_str()?;
    if let Ok(date) = DateTime::parse_from_rfc3339(time) {
        return Some(date.timestamp());
    }
    let naive = NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S%.f").ok()?;
    Local
        .from_local_datetime(&naive)
        .single()
        .map(|date| date.timestamp())
}

fn check_reply(data: &Value) -> Result<()> {
    let code = id(data.get("code").unwrap_or(&data["status"]));
    match code.as_str() {
        "400" | "401" | "403" => Err(Failure::Rejected),
        "429" => Err(Failure::Backoff(25)),
        "404" | "500" | "503" => Err(Failure::Retry),
        _ if data["success"] == false => Err(Failure::Retry),
        _ => Ok(()),
    }
}

fn rows(mut data: &Value) -> Result<&[Value]> {
    for _ in 0..5 {
        check_reply(data)?;
        if let Some(list) = data.as_array() {
            return Ok(list);
        }
        if data.get("events").is_some_and(Value::is_null)
            && number(&data["total_count"]) == Some(0.)
        {
            return Ok(&[]);
        }
        data = ["events", "data", "datas", "items", "results"]
            .iter()
            .find_map(|key| data.get(key).filter(|v| v.is_array() || v.is_object()))
            .ok_or(Failure::Retry)?;
    }
    Err(Failure::Retry)
}

fn normalize(raw: &Value) -> Option<Event> {
    let kind = match raw["type"].as_str()?.to_ascii_lowercase().as_str() {
        "donation" => Kind::Donation,
        "subscription" | "sub" | "resub" => Kind::Sub,
        "subscription.gift" | "gift" => Kind::Gift,
        "bits" | "cheer" => Kind::Bits,
        _ => return None,
    };
    let p = &raw["parameters"];
    let mut event = Event::new(Provider::Tipeee, kind);
    event.name = first(&[&p["username"], &raw["user"]["username"]]);
    event.message = first(&[&p["message"], &p["formattedMessage"]]);
    let currency = first(&[
        &p["currency"],
        &raw["parameters.currency"],
        &raw["currency"],
    ]);
    if !currency.is_empty() {
        event.currency = currency;
    }
    event.amount = number(&p["amount"])
        .or_else(|| number(&raw["parameters.amount"]))
        .unwrap_or_default();
    if matches!(kind, Kind::Bits | Kind::Donation) && event.amount <= 0. {
        return None;
    }
    event.resub = number(&p["resub"]).unwrap_or_default() as u32;
    event.event_id = id(&raw["ref"]);
    if event.event_id.is_empty() {
        event.event_id = id(&raw["id"]);
    }
    event.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Feed;
    use serde_json::json;
    use ureq::{
        Body, SendBody,
        http::{Request, Response},
        middleware::MiddlewareNext,
    };

    const KEY: &str = "secret-for-test&query=+#";

    fn reply(status: u16, body: Value) -> ureq::Agent {
        ureq::Agent::config_builder()
            .middleware(move |request: Request<SendBody>, _: MiddlewareNext| {
                let uri = request.uri();
                assert_eq!(request.method(), "GET");
                assert_eq!(uri.scheme_str(), Some("https"));
                assert_eq!(uri.host(), Some("api.tipeeestream.com"));
                assert_eq!(uri.path(), "/v1.0/events.json");
                assert_eq!(request.headers()["accept"], "application/json");
                let query = form_urlencoded::parse(uri.query().unwrap().as_bytes());
                assert!(query.eq([
                    ("apiKey".into(), KEY.into()),
                    ("type[]".into(), "donation".into()),
                    ("type[]".into(), "subscription".into()),
                    ("limit".into(), "50".into()),
                    ("order".into(), "desc".into()),
                ]));
                Ok(Response::builder()
                    .status(status)
                    .header("Location", "https://example.invalid/")
                    .body(Body::builder().data(body.to_string()))
                    .unwrap())
            })
            .build()
            .new_agent()
    }

    #[test]
    fn rejected_polls_never_follow_redirects_or_expose_the_key_or_body() {
        assert!(HTTPS.config().https_only());
        assert_eq!(HTTPS.config().max_redirects(), 0);
        assert!(!HTTPS.config().http_status_as_error());
        let (feed, mut worker) = Feed::pair();
        let mut poll = Poll::default();
        for status in [403, 302, 307] {
            let agent = reply(status, json!({"message": "private response", "key": KEY}));
            let error = poll.fetch(&mut worker, KEY, &agent).unwrap_err();
            assert_eq!(error, Failure::Rejected);
            assert_eq!(format!("{error:?}"), "Rejected");
            assert!(poll.baseline);
            assert!(feed.try_recv().is_none());
        }
    }

    #[test]
    fn poll_requests_donations_and_subscriptions_and_only_emits_a_new_tip_once() {
        let (feed, mut worker) = Feed::pair();
        let mut poll = Poll::default();
        let mut old = json!({"id": 3, "type": "donation", "parameters": {"username": "old"}});
        let new = json!({
            "id": 4,
            "type": "donation",
            "parameters": {"username": "new", "amount": 5}
        });
        for body in [
            json!({"events": [old]}),
            json!({"data": {"events": [new, old]}}),
            json!({"events": [new, old]}),
            json!({"events": []}),
        ] {
            poll.fetch(&mut worker, KEY, &reply(200, body)).unwrap();
        }
        let event = feed.try_recv().unwrap();
        assert_eq!(
            (event.kind, event.name.as_str(), event.amount),
            (Kind::Donation, "new", 5.)
        );
        assert_eq!(event.event_id, "4");
        old["parameters"]["amount"] = json!(7);
        poll.fetch(&mut worker, KEY, &reply(200, json!({"events": [new, old]})))
            .unwrap();
        assert!(feed.try_recv().is_none());
    }

    #[test]
    fn new_incomplete_tips_can_be_completed_once_by_either_transport() {
        for socket_first in [true, false] {
            let (feed, mut worker) = Feed::pair();
            let mut poll = Poll::default();
            poll.receive(&mut worker, &json!([])).unwrap();
            let partial = json!({"id": 4, "type": "donation"});
            let tip = json!({
                "id": 4,
                "type": "donation",
                "parameters": {"amount": 5, "username": "Lee"}
            });
            poll.receive(&mut worker, &json!([partial])).unwrap();
            assert!(feed.try_recv().is_none());
            if socket_first {
                deliver(&mut worker, &poll.seen, &tip, None).unwrap();
            }
            poll.receive(&mut worker, &json!([tip])).unwrap();
            deliver(&mut worker, &poll.seen, &tip, None).unwrap();
            assert_eq!(feed.try_recv().unwrap().amount, 5.);
            assert!(feed.try_recv().is_none());
        }
    }

    #[test]
    fn historical_tips_stay_suppressed_after_a_busy_live_session() {
        let (feed, mut worker) = Feed::pair();
        let mut poll = Poll::default();
        let history = json!({
            "events": [{"id": "before", "type": "donation", "parameters": {"amount": 5}}]
        });
        poll.receive(&mut worker, &history).unwrap();
        for n in 1..=2010 {
            deliver(
                &mut worker,
                &poll.seen,
                &json!({"id": n, "ref": n, "type": "bits", "parameters": {"amount": 1}}),
                None,
            )
            .unwrap();
            assert_eq!(feed.try_recv().unwrap().kind, Kind::Bits);
        }
        poll.receive(&mut worker, &history).unwrap();
        assert!(feed.try_recv().is_none());
    }

    #[test]
    fn a_full_queue_delays_tips_until_the_consumer_catches_up() {
        let (feed, mut worker) = Feed::pair();
        let seen = Seen::default();
        let tip = |n| json!({"id": n, "type": "donation", "parameters": {"amount": n}});
        for n in 1..=128 {
            deliver(&mut worker, &seen, &tip(n), None).unwrap();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let job = std::thread::spawn(move || {
            tx.send(deliver(&mut worker, &seen, &tip(129), None))
                .unwrap();
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(50)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        );
        assert_eq!(feed.try_recv().unwrap().amount, 1.);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(Ok(())));
        job.join().unwrap();
        assert_eq!(
            std::iter::from_fn(|| feed.try_recv())
                .last()
                .unwrap()
                .amount,
            129.
        );
    }

    #[test]
    fn missing_history_does_not_finish_baseline_and_errors_do_not_expose_payloads() {
        let (_feed, mut worker) = Feed::pair();
        let mut poll = Poll::default();
        for (body, error) in [
            (
                json!({"code": 403, "message": "private"}),
                Failure::Rejected,
            ),
            (json!({"status": "401"}), Failure::Rejected),
            (json!({"success": false}), Failure::Retry),
            (json!({"message": "success"}), Failure::Retry),
            (json!({"code": 429}), Failure::Backoff(25)),
        ] {
            assert_eq!(poll.receive(&mut worker, &body), Err(error));
            assert!(poll.baseline);
        }
        poll.receive(&mut worker, &json!({"events": null, "total_count": "0"}))
            .unwrap();
        assert!(!poll.baseline);
    }

    #[test]
    fn skip_past_rows_and_keep_new_donations_in_time_order_after_retry() {
        let (feed, mut worker) = Feed::pair();
        let mut poll = Poll {
            started: 1_000,
            ..Poll::default()
        };
        let old = json!({"id": 3, "type": "donation", "parameters": {"username": "earlier"}});
        let fresh = json!({
            "id": 4,
            "ref": "d:4",
            "type": "donation",
            "created_at": "1970-01-01T00:16:40Z",
            "parameters": {"amount": "12.50", "formattedMessage": "Thanks"},
            "parameters.currency": "GBP",
            "user": {"username": "Ada"}
        });
        poll.receive(&mut worker, &json!({"datas": {"events": [fresh, old]}}))
            .unwrap();
        let event = feed.try_recv().unwrap();
        assert_eq!(event.name, "Ada");
        assert_eq!(event.message, "Thanks");
        assert_eq!(event.amount, 12.5);
        assert_eq!(event.currency, "GBP");
        assert_eq!(event.event_id, "d:4");
        assert!(feed.try_recv().is_none());
        assert_eq!(
            poll.receive(&mut worker, &json!({"code": 503})),
            Err(Failure::Retry)
        );
        let replies = json!({"data": {"events": [
            {"id": 6, "type": "subscription", "parameters": {"resub": "2"}},
            {"event": {"id": 5, "type": "donation", "parameters.amount": 4}},
            {"id": 4, "type": "donation"},
            {"ref": "d:4", "type": "donation"},
            {"type": "donation"}, old
        ]}});
        poll.receive(&mut worker, &replies).unwrap();
        poll.receive(&mut worker, &replies).unwrap();
        let tip = feed.try_recv().unwrap();
        assert_eq!((tip.kind, tip.amount), (Kind::Donation, 4.));
        let sub = feed.try_recv().unwrap();
        assert_eq!((sub.kind, sub.amount, sub.resub), (Kind::Sub, 1., 2));
        assert!(feed.try_recv().is_none());
    }
}
