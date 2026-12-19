use super::{Failure, Result, Socket, Worker};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

pub(crate) struct TipeeeServer<'a> {
    host: &'a str,
    port: u16,
}

impl<'a> TipeeeServer<'a> {
    pub(crate) fn parse(reply: &'a Value) -> Result<Self> {
        let data = &reply["datas"];
        let domain = data["host"]
            .as_str()
            .and_then(|host| host.strip_prefix("https://"))
            .ok_or(Failure::Retry)?;
        let host = domain.strip_suffix('/').unwrap_or(domain);
        if host.len() > 253
            || !host.ends_with(".tipeeestream.com")
            || !host.split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return Err(Failure::Retry);
        }
        let port = crate::event::id(&data["port"])
            .parse::<u16>()
            .ok()
            .filter(|&p| p != 0)
            .ok_or(Failure::Retry)?;
        Ok(Self { host, port })
    }

    fn endpoint(&self, key: &str, engine: u8) -> String {
        format!(
            "wss://{}:{}/socket.io/?EIO={engine}&transport=websocket&access_token={}",
            self.host,
            self.port,
            utf8_percent_encode(key, NON_ALPHANUMERIC)
        )
    }

    pub(crate) fn open(&self, worker: &Worker, key: &str, engine: u8) -> Result<Socket> {
        Socket::connect(worker, &self.endpoint(key, engine), self.host, self.port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Feed, Kind, Provider, Status, sample};
    use serde_json::json;

    #[test]
    fn discovery_only_accepts_tipeee_tls_servers_and_an_explicit_port() {
        let server = "https://ws-1.tipeeestream.com/";
        for host in [
            "http://ws.tipeeestream.com",
            "https://ws.tipeeestream.com:443",
            "https://ws.tipeeestream.com.example.org",
            "https://evil.org/ws.tipeeestream.com",
            "https://evil.org\\ws.tipeeestream.com",
            "https://evil.org?.tipeeestream.com",
            "https://evil.org#.tipeeestream.com",
            "https://user@ws.tipeeestream.com",
            "https://ws%2F.tipeeestream.com",
            "https://.tipeeestream.com",
            "https://ws..tipeeestream.com",
            "https://ws.tipeeestream.com//",
        ] {
            assert!(TipeeeServer::parse(&json!({"datas": {"host": host, "port": 443}})).is_err());
        }
        for port in [
            json!(0),
            json!(-1),
            json!(65536),
            json!("443@evil.org"),
            Value::Null,
        ] {
            assert!(
                TipeeeServer::parse(&json!({"datas": {"host": server, "port": port}})).is_err()
            );
        }
        let data = json!({"datas": {"host": server, "port": "8443"}});
        let endpoint = TipeeeServer::parse(&data).unwrap();
        assert_eq!(
            endpoint.endpoint("a&k=+/?#", 4),
            "wss://ws-1.tipeeestream.com:8443/socket.io/?EIO=4&transport=websocket&access_token=a%26k%3D%2B%2F%3F%23"
        );
    }

    #[test]
    fn live_and_poll_share_one_queue_and_stop_together() {
        let (mut feed, mut poll) = Feed::pair();
        let mut live = feed.add_live(&poll);
        poll.set(Status::Rejected);
        assert_eq!(feed.status(), Status::Connecting);
        live.set(Status::Retrying);
        assert_eq!(feed.status(), Status::Retrying);
        live.set(Status::Disconnected);
        assert_eq!(feed.status(), Status::Rejected);
        poll.set(Status::Connected);
        assert_eq!(feed.status(), Status::PollingOnly);
        live.set(Status::Connected);
        poll.set(Status::Retrying);
        assert_eq!(feed.status(), Status::Connected);
        poll.emit(sample(Provider::Tipeee, Kind::Donation));
        live.emit(sample(Provider::Tipeee, Kind::Gift));
        assert_eq!(feed.try_recv().unwrap().kind, Kind::Donation);
        assert_eq!(feed.try_recv().unwrap().kind, Kind::Gift);
        live.set(Status::Retrying);
        assert_eq!(feed.status(), Status::Retrying);
        drop(feed);
        assert_eq!(poll.check(), Err(Failure::Stopped));
        assert_eq!(live.check(), Err(Failure::Stopped));
    }
}
