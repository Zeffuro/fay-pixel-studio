use std::{
    io::{Read, Write},
    time::{Duration, Instant},
};

use crate::network::{Failure, Result, Socket, Worker};
use serde_json::Value;

// Engine.IO 3 uses client-initiated pings, even when events arrive continuously.
pub(super) struct Heartbeat {
    interval: Duration,
    timeout: Duration,
    pub(super) deadline: Instant,
    pending: bool,
}

impl Heartbeat {
    pub(super) fn open(packet: &str, now: Instant) -> Result<Self> {
        let body = packet.strip_prefix('0').ok_or(Failure::Retry)?;
        let data: Value = serde_json::from_str(body).map_err(|_| Failure::Retry)?;
        let duration = |key: &str| {
            data[key]
                .as_u64()
                .filter(|ms| (1_000..=120_000).contains(ms))
                .map(Duration::from_millis)
                .ok_or(Failure::Retry)
        };
        let interval = duration("pingInterval")?;
        Ok(Self {
            interval,
            timeout: duration("pingTimeout")?,
            deadline: now + interval,
            pending: false,
        })
    }

    pub(super) fn ping(
        &mut self,
        socket: &mut Socket<impl Read + Write>,
        worker: &Worker,
        now: Instant,
    ) -> Result<()> {
        if self.pending {
            return Err(Failure::Retry);
        }
        socket.send(worker, "2".into())?;
        self.pending = true;
        self.deadline = now + self.timeout;
        Ok(())
    }

    pub(super) fn pong(&mut self, now: Instant) {
        if self.pending {
            self.pending = false;
            self.deadline = now + self.interval;
        }
    }

    pub(super) fn expect_server_ping(&mut self, now: Instant) {
        self.deadline = now + self.interval + self.timeout;
    }
}
