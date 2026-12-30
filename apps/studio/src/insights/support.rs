use super::{Editor, I18n, Snapshot, Ui, egui};
use pixel_bk_light::ble::{PanelInfo, UploadState, Writes};
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

mod log;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Panel {
    family: u8,
    dimensions: Option<(u32, u32)>,
    firmware: Option<[u8; 4]>,
    mtu: Option<u16>,
    max_chunk: usize,
    png: usize,
    gif: usize,
    stored: usize,
    confirmed: bool,
    confirmed_slots: bool,
}

impl From<(PanelInfo, Writes, bool)> for Panel {
    fn from((info, writes, fallback): (PanelInfo, Writes, bool)) -> Self {
        Self {
            family: info.family,
            dimensions: info.dimensions(),
            firmware: info.firmware,
            mtu: info.mtu,
            max_chunk: info.max_chunk(),
            png: writes.png,
            gif: writes.gif,
            stored: writes.stored,
            confirmed: writes.confirmed,
            confirmed_slots: fallback || writes.confirmed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    slot: u8,
    sent: usize,
    total: usize,
    waiting: bool,
}

impl From<UploadState> for Upload {
    fn from(value: UploadState) -> Self {
        Self {
            slot: value.slot,
            sent: value.sent,
            total: value.total,
            waiting: value.waiting,
        }
    }
}

impl Upload {
    fn milestone(self) -> usize {
        self.sent.saturating_mul(4) / self.total.max(1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Failure {
    Acknowledgement,
    Rejected,
    Timeout,
    Connection,
    InvalidSlot,
    Output,
    Other,
}

fn classify(error: &str) -> Failure {
    let lower = error.to_ascii_lowercase();
    if lower.contains("acknowledg") {
        Failure::Acknowledgement
    } else if lower.contains("rejected") {
        Failure::Rejected
    } else if lower.contains("timed out") || lower.contains("timeout") {
        Failure::Timeout
    } else if lower.contains("bluetooth") || lower.contains("connect") {
        Failure::Connection
    } else if lower.contains("invalid panel slot") {
        Failure::InvalidSlot
    } else {
        Failure::Other
    }
}

// Only closed enums, flags and numbers can cross the log and archive boundary.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    panels: Vec<Panel>,
    connecting: bool,
    live: bool,
    playing: bool,
    uploading: bool,
    upload: Option<Upload>,
    planned: Vec<u8>,
    order: Vec<u8>,
    event_slots: Vec<u8>,
    slot_count: usize,
    slot_writes: usize,
    slots_confirmed: bool,
    active_slot: Option<u8>,
    retry_attempt: u8,
    retry_limit: u8,
    retry_waiting: bool,
    failure: Option<Failure>,
}

impl State {
    fn valid(&self) -> bool {
        self.panels.len() <= 32
            && self.panels.iter().all(|p| {
                [p.png, p.gif, p.stored, p.max_chunk]
                    .into_iter()
                    .all(|n| n <= 512)
            })
            && self.planned.len() <= 256
            && self.order.len() <= 256
            && self.event_slots.len() <= 10
            && self
                .planned
                .iter()
                .chain(&self.order)
                .chain(&self.event_slots)
                .all(|&n| n <= 10)
            && self.active_slot.is_none_or(|n| (1..=10).contains(&n))
            && self
                .upload
                .is_none_or(|u| (1..=10).contains(&u.slot) && u.sent <= u.total)
            && self.retry_attempt <= 8
            && self.retry_limit <= 8
    }

    fn playback(s: &Snapshot) -> Self {
        let failure = s
            .error
            .as_deref()
            .or_else(|| {
                s.routes
                    .iter()
                    .filter(|r| r.consecutive_failures > 0)
                    .find_map(|r| r.last_error.as_deref())
            })
            .map(classify)
            .or(s.output_failed.then_some(Failure::Output));
        Self {
            playing: s.playing,
            uploading: s.uploading,
            order: s.slot_order.iter().copied().take(256).collect(),
            event_slots: s.event_slots.iter().copied().take(10).collect(),
            slot_count: s.slot_count,
            slot_writes: s.slot_writes,
            slots_confirmed: s.slots_confirmed,
            active_slot: s
                .recalled_slot
                .or_else(|| s.can_align(s.index).then(|| s.slot_order[s.index])),
            failure,
            ..Default::default()
        }
    }
}

impl Editor {
    pub(crate) fn observe_support(&mut self) {
        let state = State {
            panels: self
                .devices
                .support_panels()
                .take(32)
                .map(Panel::from)
                .collect(),
            connecting: self.connecting(),
            live: self.devices.live,
            upload: self.devices.uploading_slot().map(Upload::from),
            planned: self.insights.quality.planned_slots().take(256).collect(),
            retry_attempt: self.devices.recovery.attempt(),
            retry_limit: self.devices.startup.retry_limit.min(8),
            retry_waiting: self.devices.recovery.waiting(),
            ..State::playback(&self.snapshot)
        };
        self.insights.support.observe(state);
    }
}

#[derive(Default)]
pub(super) struct Support {
    writer: Option<log::Writer>,
    last: Option<State>,
    pending: Option<Failure>,
    export: Option<Receiver<bool>>,
    result: Option<bool>,
}

impl Support {
    pub(super) fn failure(&mut self, error: &str) {
        self.pending = Some(classify(error));
    }

    fn observe(&mut self, mut state: State) {
        state.failure = self.pending.take().or(state.failure);
        if let Some(last) = &mut self.last {
            if let (Some(old), Some(new)) = (&mut last.upload, state.upload)
                && old.milestone() == new.milestone()
            {
                old.sent = new.sent;
            }
            if *last == state {
                return;
            }
        }
        let writer = self.writer.get_or_insert_with(log::Writer::start);
        writer.record(&state);
        self.last = Some(state);
    }

    pub(super) fn show(&mut self, ui: &mut Ui, lang: &I18n) {
        ui.separator();
        if let Some(reply) = &self.export {
            match reply.try_recv() {
                Err(TryRecvError::Empty) => {
                    ui.ctx().request_repaint_after(Duration::from_millis(100))
                }
                result => {
                    self.result = Some(result.unwrap_or(false));
                    self.export = None;
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.export.is_none(),
                    egui::Button::new(lang.t("support-export")),
                )
                .clicked()
            {
                self.result = None;
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("ZIP", &["zip"])
                    .set_file_name("fay-diagnostics.zip")
                    .save_file()
                {
                    let (tx, rx) = mpsc::channel();
                    self.export = Some(rx);
                    if let (Some(writer), Some(last)) = (&self.writer, &self.last) {
                        writer.export(path, last, tx);
                    }
                }
            }
            if self.export.is_some() {
                ui.spinner();
            } else if let Some(ok) = self.result {
                if ok {
                    ui.label(lang.t("pack-saved"));
                } else {
                    ui.colored_label(ui.visuals().warn_fg_color, lang.t("support-failed"));
                }
            }
        });
        ui.weak(lang.t("support-hint"));
        ui.separator();
    }
}
