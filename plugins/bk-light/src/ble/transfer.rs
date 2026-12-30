use super::RhythmReturn;
use crate::act1025::{
    Ack, Kind, LIVE_SLOT, ProtocolError, file_ack, file_windows, show_ack, show_slots,
};
use crate::animation::{Upload, encode};
use crate::memory::{Fingerprint, Memory};
use crate::text::{text_ack, text_packet};
use anyhow::{Context, Result, bail, ensure};
use futures_util::FutureExt;
use pixel_outputs::{NativeText, SlotClock, WireFrame};
use std::time::Duration;
use tokio::time::{sleep, timeout};

mod native;
mod progress;
mod transition;
pub(super) use native::Request;
pub use native::StopwatchAction;
pub use progress::{SlotProgress, UploadState};

pub(super) trait Channel {
    fn step(&self, kind: Kind, slot: u8) -> usize;
    fn native_step(&self) -> Option<usize>;
    fn needs_distinct_slot_files(&self) -> bool {
        false
    }
    fn supports_transitions(&self) -> bool {
        self.native_step().is_some()
    }
    async fn command(&mut self, bytes: &[u8]) -> Result<()>;
    async fn notification(&mut self) -> Result<Vec<u8>>;

    async fn wait(&mut self, accepts: impl Fn(&[u8]) -> Result<bool>) -> Result<Vec<u8>> {
        loop {
            let note = self.notification().await?;
            if accepts(&note)? {
                return Ok(note);
            }
        }
    }

    fn drain(&mut self) -> Result<()> {
        // ACKs carry neither a slot nor a sequence number.
        for _ in 0..256 {
            let Some(note) = tokio::task::unconstrained(self.notification()).now_or_never() else {
                return Ok(());
            };
            note?;
        }
        bail!("Panel notification backlog")
    }

    async fn write_window(&mut self, bytes: &[u8], chunk: usize) -> Result<()> {
        self.write_tracked(bytes, chunk, None).await
    }

    async fn write_tracked(
        &mut self,
        bytes: &[u8],
        chunk: usize,
        progress: Option<&SlotProgress>,
    ) -> Result<()> {
        self.drain()?;
        for part in bytes.chunks(chunk) {
            timeout(Duration::from_secs(5), self.command(part))
                .await
                .context("Panel data write timed out")??;
            if let Some(progress) = progress {
                progress.advance(part.len());
            }
        }
        Ok(())
    }

    async fn enter_live(&mut self) -> Result<()> {
        self.drain()?;
        timeout(Duration::from_secs(5), self.command(&[5, 0, 4, 1, 1]))
            .await
            .context("Panel mode write timed out")??;
        let reply = self.wait(|n| Ok(matches!(n, [5, 0, 4, 1, _])));
        if let Ok(result) = timeout(Duration::from_millis(700), reply).await {
            result?;
        }
        sleep(Duration::from_millis(200)).await;
        Ok(())
    }
}

pub(super) fn prepare_slot(
    slot: u8,
    frames: &[(WireFrame, u16)],
    stamp: Option<u32>,
) -> Result<(Upload, Option<Vec<u8>>)> {
    ensure!((1..=10).contains(&slot), ProtocolError::InvalidSlot);
    crate::animation::encode_saved(frames, stamp)
}

fn transfer_budget(windows: &[Vec<u8>], chunk: usize) -> Duration {
    // At 20 bytes, confirmed writes can take several radio intervals each.
    let writes: usize = windows.iter().map(|w| w.len().div_ceil(chunk)).sum();
    Duration::from_millis(10_000 + 100 * writes as u64).max(Duration::from_secs(35))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Unknown,
    Live,
    Stored,
    Rhythm,
    Stopwatch,
    Drawing,
    Failed,
}

pub(super) struct Session<T> {
    pub(super) link: T,
    pub(super) progress: SlotProgress,
    pub(super) confirm_slots: Option<usize>,
    mode: Mode,
    saved: [Option<Upload>; 10],
    pub(super) memory: Option<Memory>,
    pub(super) rhythm_return: RhythmReturn,
    pub(super) slot_clock: SlotClock,
    pub(super) rgb_png: bool,
    pub(super) slot_delay_ms: u16,
    pub(super) direct_after_live: Option<u16>,
    pub(super) handoff: super::Handoff,
    last_head: Option<u8>,
    last_live_start: Option<tokio::time::Instant>,
}

impl<T: Channel> Session<T> {
    pub(super) fn new(link: T) -> Self {
        Self {
            link,
            progress: SlotProgress::default(),
            confirm_slots: None,
            mode: Mode::Unknown,
            saved: Default::default(),
            memory: None,
            rhythm_return: RhythmReturn::Standard,
            slot_clock: SlotClock::Accepted,
            rgb_png: false,
            slot_delay_ms: 0,
            direct_after_live: None,
            handoff: Default::default(),
            last_head: None,
            last_live_start: None,
        }
    }

    pub(super) async fn store_clip(&mut self, slot: u8, frames: &[(WireFrame, u16)]) -> Result<()> {
        ensure!(self.mode != Mode::Failed, "Reconnect the panel");
        let stamp = self.link.needs_distinct_slot_files().then(|| {
            use std::hash::{BuildHasher, RandomState};
            RandomState::new().hash_one(slot) as u32
        });
        let (clip, wire) = prepare_slot(slot, frames, stamp)?;
        let index = usize::from(slot - 1);
        if self.saved[index]
            .as_ref()
            .is_some_and(|old| old.kind == clip.kind && old.data == clip.data)
        {
            return Ok(());
        }
        // A lost ACK leaves the old and new contents equally uncertain.
        if let Some(memory) = &mut self.memory {
            memory.writing(slot, None)?;
        }
        let result = self
            .upload(clip.kind, wire.as_deref().unwrap_or(&clip.data), slot)
            .await;
        self.progress.clear();
        result?;
        if let Some(memory) = &mut self.memory {
            memory.writing(slot, Some(Fingerprint::of(&clip)))?;
        }
        self.saved[index] = Some(clip);
        Ok(())
    }

    pub(super) async fn play_once(&mut self, frames: &[(WireFrame, u16)]) -> Result<()> {
        let clip = crate::animation::encode_once(frames)?;
        self.upload(clip.kind, &clip.data, LIVE_SLOT).await
    }

    pub(super) async fn play_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<Option<u8>> {
        let clip = encode(frames)?;
        let slot = self.memory.as_ref().and_then(|bank| {
            bank.lookup(Fingerprint::of(&clip)).or_else(|| {
                let [(frame, ticks)] = frames else {
                    return None;
                };
                let pair = crate::animation::timed_still(frame, *ticks)?;
                bank.lookup(Fingerprint::of(&encode(&pair).ok()?))
            })
        });
        if let Some(slot) = slot {
            self.play_slots(&[slot]).await?;
            return Ok(Some(slot));
        }
        if self.rgb_png && clip.kind == Kind::Png {
            let data = crate::act1025::encode_png(&frames[0].0, false)?;
            self.upload(Kind::Png, &data, LIVE_SLOT).await?;
        } else {
            self.upload(clip.kind, &clip.data, LIVE_SLOT).await?;
        }
        Ok(None)
    }

    pub(in crate::ble) async fn send_after_slots(&mut self, frame: &WireFrame) -> Result<()> {
        let measure = self.direct_after_live.is_some() && self.mode == Mode::Stored;
        let started = tokio::time::Instant::now();
        let data = crate::act1025::encode_png(frame, !self.rgb_png)?;
        self.transfer(
            Kind::Png,
            &data,
            LIVE_SLOT,
            self.direct_after_live.is_some(),
        )
        .await?;
        if measure {
            self.handoff.record(started.elapsed().as_millis());
        }
        Ok(())
    }

    pub(super) async fn upload(&mut self, kind: Kind, bytes: &[u8], slot: u8) -> Result<()> {
        self.transfer(kind, bytes, slot, false).await
    }

    async fn transfer(
        &mut self,
        kind: Kind,
        bytes: &[u8],
        slot: u8,
        after_slots: bool,
    ) -> Result<()> {
        ensure!(self.mode != Mode::Failed, "Reconnect the panel");
        let windows = file_windows(kind, bytes, slot)?;
        let previous = self.begin_content().await?;
        let chunk = self.link.step(kind, slot);
        let tracker = (slot != LIVE_SLOT).then(|| self.progress.clone());
        let progress = tracker.as_ref();
        if let Some(progress) = progress {
            progress.begin(slot, windows.iter().map(Vec::len).sum());
        }
        timeout(transfer_budget(&windows, chunk), async {
            if previous == Mode::Rhythm {
                self.leave_drawing().await?;
            }
            if after_slots && previous == Mode::Stored {
                self.link.drain()?;
            } else if previous != Mode::Live {
                self.link.enter_live().await?;
            }
            if slot == LIVE_SLOT {
                self.last_live_start = Some(tokio::time::Instant::now());
            }
            for (index, window) in windows.iter().enumerate() {
                self.link.write_tracked(window, chunk, progress).await?;
                if let Some(progress) = progress {
                    progress.waiting(true);
                }
                let last = index + 1 == windows.len();
                let reply = self
                    .link
                    .wait(|note| Ok(file_ack(kind, last, note)? == Ack::Accepted));
                let mut limit = Duration::from_secs_f64(2.5 + window.len() as f64 / 1800.0);
                limit = limit.max(Duration::from_secs(if slot != LIVE_SLOT && last {
                    10
                } else {
                    5
                }));
                timeout(limit, reply).await.with_context(|| {
                    format!(
                        "No panel acknowledgement (block {}/{})",
                        index + 1,
                        windows.len()
                    )
                })??;
                if let Some(progress) = progress {
                    progress.waiting(false);
                }
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("Panel transfer timed out")??;
        self.mode = if slot == LIVE_SLOT {
            Mode::Live
        } else {
            Mode::Unknown
        };
        Ok(())
    }

    pub(super) async fn send_text(&mut self, text: &NativeText) -> Result<()> {
        ensure!(self.mode != Mode::Failed, "Reconnect the panel");
        let chunk = self
            .link
            .native_step()
            .context("Native text requires a 64×16 panel")?;
        let packet = text_packet(text)?;
        let previous = self.begin_content().await?;
        timeout(
            transfer_budget(std::slice::from_ref(&packet), chunk),
            async {
                if previous == Mode::Drawing {
                    self.leave_drawing().await?;
                }
                self.link.write_window(&packet, chunk).await?;
                let reply = self.link.wait(|note| Ok(text_ack(note)? == Ack::Accepted));
                timeout(Duration::from_secs(5), reply)
                    .await
                    .context("No native text acknowledgement")?
            },
        )
        .await
        .context("Native text transfer timed out")??;
        self.mode = Mode::Unknown;
        Ok(())
    }

    pub(super) async fn play_slots(&mut self, slots: &[u8]) -> Result<()> {
        ensure!(self.mode != Mode::Failed, "Reconnect the panel");
        let packet = show_slots(slots)?;
        let previous = self.begin_content().await?;
        let mode = if previous == Mode::Rhythm {
            self.rhythm_return
        } else if previous == Mode::Live
            && let Some(delay_ms) = self.direct_after_live
        {
            RhythmReturn::Direct { delay_ms }
        } else {
            RhythmReturn::Standard
        };
        self.slot_clock = SlotClock::Accepted;
        timeout(Duration::from_secs(8), async {
            if previous != Mode::Stored && !matches!(mode, RhythmReturn::Direct { .. }) {
                self.link.drain()?;
                self.link.command(&[5, 0, 4, 1, 0]).await?;
                if (mode == RhythmReturn::FinishPrevious
                    || (previous == Mode::Live && self.slot_delay_ms != 0))
                    && let Some(slot) = self.last_head
                {
                    self.slot_clock = SlotClock::Finishing {
                        slot,
                        started: std::time::Instant::now(),
                    };
                }
                sleep(Duration::from_secs(1)).await;
            }
            self.link.drain()?;
            self.link.command(&packet).await?;
            let reply = self.link.wait(|note| Ok(show_ack(note)? == Ack::Accepted));
            timeout(Duration::from_secs(3), reply)
                .await
                .context("No playlist acknowledgement")??;
            if previous == Mode::Live && matches!(mode, RhythmReturn::Direct { .. }) {
                // This firmware acknowledges the slot list while the live overlay still covers it.
                self.leave_drawing().await?;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("Panel playlist command timed out")??;
        let delay_ms = match mode {
            RhythmReturn::Direct { delay_ms } => delay_ms,
            _ if previous == Mode::Unknown && self.last_head.is_none() => self.slot_delay_ms,
            _ => 0,
        };
        if delay_ms > 0 {
            self.slot_clock = SlotClock::Starting {
                at: std::time::Instant::now()
                    + Duration::from_millis(u64::from(delay_ms.min(10000))),
            };
        }
        self.mode = Mode::Stored;
        self.last_head = slots.first().copied();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act1025::WINDOW;
    use crate::ble::runtime;
    use std::collections::VecDeque;

    mod native;
    mod once;
    mod saved;
    mod transition;

    type Note = [u8; 5];
    const LIVE: Note = [5, 0, 4, 1, 1];
    const STORED: Note = [5, 0, 4, 1, 0];
    const PNG: Note = [5, 0, 2, 0, 3];
    const GIF: Note = [5, 0, 3, 0, 3];
    const PLAYING: Note = [5, 0, 8, 128, 1];
    const TEXT: Note = [5, 0, 0, 1, 3];

    #[derive(Default)]
    struct Panel {
        distinct: bool,
        step: Option<usize>,
        fail_at: Option<usize>,
        writes: Vec<Vec<u8>>,
        queued: VecDeque<Note>,
        replies: VecDeque<Vec<Note>>,
    }

    impl Channel for Panel {
        fn needs_distinct_slot_files(&self) -> bool {
            self.distinct
        }

        fn native_step(&self) -> Option<usize> {
            self.step
        }

        fn step(&self, _: Kind, _: u8) -> usize {
            self.step.unwrap_or(WINDOW + 15)
        }

        async fn command(&mut self, bytes: &[u8]) -> Result<()> {
            self.writes.push(bytes.to_vec());
            ensure!(self.fail_at != Some(self.writes.len()), "Write failed");
            self.queued
                .extend(self.replies.pop_front().expect("unexpected write"));
            Ok(())
        }

        async fn notification(&mut self) -> Result<Vec<u8>> {
            match self.queued.pop_front() {
                Some(note) => Ok(note.to_vec()),
                None => std::future::pending().await,
            }
        }
    }

    fn panel(replies: impl IntoIterator<Item = Vec<Note>>) -> Session<Panel> {
        Session::new(Panel {
            replies: replies.into_iter().collect(),
            ..Panel::default()
        })
    }

    fn frame(red: u8) -> (WireFrame, u16) {
        (
            WireFrame {
                panel_id: "A".into(),
                width: 64,
                height: 16,
                pixels: vec![[red, 0, 0]; 1024],
            },
            10,
        )
    }

    fn text() -> NativeText {
        NativeText {
            tiles: vec![pixel_outputs::TextTile::Glyph([0x81; 16])],
            foreground: [12, 34, 56],
            effect: pixel_outputs::TextEffect::Left,
            speed: 80,
        }
    }

    #[test]
    fn live_clock_uses_truecolor_without_changing_stored_payloads() -> Result<()> {
        runtime()?.block_on(async {
            let mut session = panel([vec![LIVE], vec![PNG]]);
            session.rgb_png = true;
            let mut f = frame(0);
            f.0.pixels[3] = [125, 0, 0];
            f.0.pixels[4] = [0, 126, 0];
            assert_eq!(
                prepare_slot(1, std::slice::from_ref(&f), None)?.0.data[25],
                3
            );
            session.play_clip(&[f]).await?;
            assert_eq!(session.link.writes[1][15 + 25], 2);
            Ok(())
        })
    }

    #[test]
    fn direct_return_selects_slots_before_releasing_the_live_overlay() -> Result<()> {
        runtime()?.block_on(async {
            let mut session = panel([vec![], vec![PLAYING], vec![PNG], vec![PLAYING], vec![]]);
            session.direct_after_live = Some(350);
            session.play_slots(&[2]).await?;
            let start = session.link.writes.len();
            session.send_after_slots(&frame(30).0).await?;
            assert_eq!(session.handoff.timing(), (550, 1));
            assert_ne!(session.link.writes[start], [5, 0, 4, 1, 1]);
            let before = session.link.writes.len();
            session.play_slots(&[1, 2]).await?;
            assert_eq!(
                session.link.writes[before..],
                [show_slots(&[1, 2])?, vec![5, 0, 4, 1, 0]]
            );
            assert!(matches!(session.slot_clock, SlotClock::Starting { .. }));
            Ok(())
        })
    }

    #[test]
    fn ordinary_clear_still_enters_live_mode_after_slots() -> Result<()> {
        runtime()?.block_on(async {
            let mut session = panel([vec![LIVE], vec![PNG]]);
            session.mode = Mode::Stored;
            session.direct_after_live = Some(0);
            session.send_frame(None, &frame(0).0).await?;
            assert_eq!(session.link.writes[0], [5, 0, 4, 1, 1]);
            Ok(())
        })
    }

    #[test]
    fn rejected_handoff_does_not_calibrate_the_next_switch() -> Result<()> {
        runtime()?.block_on(async {
            let mut session = panel([vec![], vec![PLAYING]]);
            session.direct_after_live = Some(0);
            session.play_slots(&[2]).await?;
            session.link.fail_at = Some(session.link.writes.len() + 1);
            assert!(session.send_after_slots(&frame(30).0).await.is_err());
            assert_eq!(session.handoff.timing(), (550, 0));
            Ok(())
        })
    }

    #[test]
    fn failed_live_overlay_exit_does_not_report_saved_playback() -> Result<()> {
        runtime()?.block_on(async {
            let mut session = panel([vec![LIVE], vec![PNG], vec![PLAYING]]);
            session.direct_after_live = Some(0);
            session.play_clip(&[frame(30)]).await?;
            session.link.fail_at = Some(session.link.writes.len() + 2);
            assert!(session.play_slots(&[1, 2]).await.is_err());
            assert!(session.mode == Mode::Failed);
            assert!(session.play_slots(&[1, 2]).await.is_err());
            Ok(())
        })
    }

    #[test]
    fn calibrated_reset_waits_only_at_start_or_after_live_frames() -> Result<()> {
        runtime()?.block_on(async {
            let mut session = panel([
                vec![],
                vec![PLAYING],
                vec![PLAYING],
                vec![LIVE],
                vec![PNG],
                vec![],
                vec![PLAYING],
            ]);
            session.slot_delay_ms = 7000;
            session.play_slots(&[1, 2]).await?;
            assert!(matches!(session.slot_clock, SlotClock::Starting { .. }));
            session.play_slots(&[2, 1]).await?;
            assert!(matches!(session.slot_clock, SlotClock::Accepted));
            session.play_clip(&[frame(30)]).await?;
            session.play_slots(&[1, 2]).await?;
            assert!(matches!(
                session.slot_clock,
                SlotClock::Finishing { slot: 2, .. }
            ));
            Ok(())
        })
    }

    #[test]
    fn native_text_requires_a_supported_panel_and_valid_packet_before_writing() {
        runtime().unwrap().block_on(async {
            let mut session = panel([vec![TEXT]]);
            assert!(session.send_text(&text()).await.is_err());
            session.link.step = Some(244);
            let mut invalid = text();
            invalid.tiles.clear();
            assert!(session.send_text(&invalid).await.is_err());
            assert!(session.link.writes.is_empty());
            session.send_text(&text()).await.unwrap();
            assert_eq!(session.link.writes, [text_packet(&text()).unwrap()]);
        });
    }

    #[test]
    fn temporary_text_preserves_saved_clips_and_reselects_the_stored_loop() {
        runtime().unwrap().block_on(async {
            let mut session = panel([
                vec![LIVE],
                vec![PNG],
                vec![],
                vec![PLAYING],
                vec![],
                vec![],
                vec![PNG, [5, 0, 0, 1, 1], TEXT],
                vec![],
                vec![PLAYING],
            ]);
            let slots = [6, 1];
            session.store_clip(6, &[frame(1)]).await.unwrap();
            session.play_slots(&slots).await.unwrap();
            session.link.step = Some(20);
            session.send_text(&text()).await.unwrap();
            session.store_clip(6, &[frame(1)]).await.unwrap();
            session.play_slots(&slots).await.unwrap();
            let writes = &session.link.writes;
            assert_eq!(writes[4..7].concat(), text_packet(&text()).unwrap());
            assert_eq!(
                writes[4..7].iter().map(Vec::len).collect::<Vec<_>>(),
                [20, 20, 9]
            );
            assert_eq!(writes[7..], [STORED.to_vec(), show_slots(&slots).unwrap()]);
        });
    }

    #[test]
    fn stale_text_and_other_final_acks_cannot_mask_rejection_or_timeout() {
        runtime().unwrap().block_on(async {
            for (note, error) in [
                ([5, 0, 0, 1, 2], "status 2"),
                ([5, 0, 0, 1, 0], "No native text acknowledgement"),
            ] {
                let mut session = panel([vec![GIF, PLAYING, PNG, note]]);
                session.link.step = Some(244);
                session.link.queued.push_back(TEXT);
                let result = session.send_text(&text()).await.unwrap_err();
                assert!(result.to_string().contains(error));
                assert!(session.send_text(&text()).await.is_err());
                assert!(session.play_slots(&[1]).await.is_err());
                assert_eq!(session.link.writes.len(), 1);
            }
        });
    }

    #[test]
    fn write_sizes_preserve_window_boundaries_and_allow_slow_confirmed_transfers() {
        runtime().unwrap().block_on(async {
            let bytes = vec![42; 28_784];
            let windows = file_windows(Kind::Gif, &bytes, LIVE_SLOT).unwrap();
            assert!(transfer_budget(&windows, 20) > Duration::from_secs(100));
            assert_eq!(transfer_budget(&windows, 244), Duration::from_secs(35));
            for chunk in [20, 244, 512] {
                let mut session = panel([vec![LIVE]]);
                session.link.step = Some(chunk);
                let mut expected = vec![LIVE.to_vec()];
                for (i, w) in windows.iter().enumerate() {
                    for part in w.chunks(chunk) {
                        session.link.replies.push_back(vec![]);
                        expected.push(part.to_vec());
                    }
                    let ack = if i + 1 == windows.len() {
                        GIF
                    } else {
                        [5, 0, 3, 0, 1]
                    };
                    session.link.replies.back_mut().unwrap().push(ack);
                }
                session.upload(Kind::Gif, &bytes, LIVE_SLOT).await.unwrap();
                assert_eq!(session.link.writes, expected);
            }
        });
    }

    #[test]
    fn preflight_and_storage_reject_invalid_targets_or_media_before_writes() {
        runtime().unwrap().block_on(async {
            let mut session = panel([]);
            for slot in [0, 11, LIVE_SLOT, 255] {
                assert!(prepare_slot(slot, &[frame(1)], None).is_err());
                assert!(session.store_clip(slot, &[frame(1)]).await.is_err());
                assert!(session.play_slots(&[slot]).await.is_err());
            }
            assert!(session.store_clip(1, &[]).await.is_err());
            let mut frames = vec![frame(0); 64];
            let mut seed = 0u32;
            for (image, _) in &mut frames {
                for pixel in &mut image.pixels {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    pixel[0] = (seed >> 24) as u8;
                }
            }
            assert!(
                prepare_slot(10, &frames, None)
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("48 KiB")
            );
            assert!(session.link.writes.is_empty());
        });
    }

    #[test]
    fn stored_playback_then_temporary_files_switch_modes_only_when_needed() {
        runtime().unwrap().block_on(async {
            let mut session = panel([
                vec![],
                vec![PNG, PLAYING],
                vec![PLAYING],
                vec![LIVE],
                vec![PNG],
                vec![GIF],
            ]);
            session.play_slots(&[10, 1, 10]).await.unwrap();
            session.play_slots(&[1]).await.unwrap();
            session
                .upload(Kind::Png, b"still", LIVE_SLOT)
                .await
                .unwrap();
            session.upload(Kind::Gif, b"clip", LIVE_SLOT).await.unwrap();
            assert_eq!(
                session.link.writes,
                [
                    STORED.to_vec(),
                    show_slots(&[10, 1, 10]).unwrap(),
                    show_slots(&[1]).unwrap(),
                    LIVE.to_vec(),
                    file_windows(Kind::Png, b"still", LIVE_SLOT).unwrap()[0].clone(),
                    file_windows(Kind::Gif, b"clip", LIVE_SLOT).unwrap()[0].clone(),
                ]
            );
        });
    }

    #[test]
    fn cache_tracks_accepted_bytes_per_slot_and_connection() {
        runtime().unwrap().block_on(async {
            let still = [frame(1)];
            let clip = [frame(1), frame(2)];
            let mut session = panel([
                vec![LIVE],
                vec![PNG],
                vec![LIVE],
                vec![PNG],
                vec![LIVE],
                vec![GIF],
            ]);
            session.store_clip(1, &still).await.unwrap();
            session.store_clip(1, &still).await.unwrap();
            session.store_clip(10, &still).await.unwrap();
            session.store_clip(1, &clip).await.unwrap();
            session.store_clip(10, &still).await.unwrap();
            session.store_clip(1, &clip).await.unwrap();
            assert_eq!(session.link.writes.len(), 6);
            let (pairs, _) = session.link.writes.as_chunks::<2>();
            for (pair, (slot, frames)) in
                pairs
                    .iter()
                    .zip([(1, &still[..]), (10, &still[..]), (1, &clip[..])])
            {
                let file = encode(frames).unwrap();
                assert_eq!(pair[0], LIVE);
                assert_eq!(
                    pair[1],
                    file_windows(file.kind, &file.data, slot).unwrap()[0]
                );
            }
            let mut reconnected = panel([vec![LIVE], vec![PNG]]);
            reconnected.store_clip(10, &still).await.unwrap();
            assert_eq!(reconnected.link.writes.len(), 2);
        });
    }

    #[test]
    fn stale_playlist_ack_during_mode_switch_cannot_hide_rejection() {
        runtime().unwrap().block_on(async {
            let mut session = panel([vec![PLAYING], vec![PNG, [5, 0, 8, 128, 2]]]);
            let error = session.play_slots(&[1]).await.unwrap_err();
            assert!(error.to_string().contains("status 2"));
            assert!(session.play_slots(&[1]).await.is_err());
            assert!(
                session
                    .upload(Kind::Png, b"still", LIVE_SLOT)
                    .await
                    .is_err()
            );
        });
    }

    #[test]
    fn old_final_ack_cannot_skip_next_window_or_override_rejection() {
        runtime().unwrap().block_on(async {
            let progress = [5, 0, 3, 0, 1];
            let mut session = panel([
                vec![LIVE, GIF],
                vec![progress, GIF],
                vec![PNG, progress, [5, 0, 3, 0, 2]],
            ]);
            let error = session
                .upload(Kind::Gif, &vec![1; WINDOW + 1], 10)
                .await
                .unwrap_err();
            assert!(error.to_string().contains("status 2"));
            assert_eq!(session.link.writes.len(), 3);
        });
    }

    #[test]
    fn interrupted_upload_survives_reconnect_and_keeps_prior_successes() {
        runtime().unwrap().block_on(async {
            let dir = std::env::temp_dir().join(format!("bk-retry-{}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            let open = || Memory::open(&dir, "test", 5).unwrap();
            let mut first = panel([vec![LIVE], vec![PNG], vec![LIVE], vec![]]);
            first.memory = Some(open());
            first.store_clip(1, &[frame(1)]).await.unwrap();
            first.link.fail_at = Some(4);
            assert!(first.store_clip(5, &[frame(2)]).await.is_err());
            assert!(first.progress.current().is_none());
            drop(first);
            let mut second = panel([vec![LIVE], vec![PNG]]);
            let memory = open();
            assert!(memory.interrupted());
            let keys = [1, 2].map(|r| Fingerprint::of(&encode(&[frame(r)]).unwrap()));
            assert_eq!(memory.allocate(&keys).unwrap().changes, [1]);
            second.memory = Some(memory);
            second.store_clip(5, &[frame(2)]).await.unwrap();
            drop(second);
            let complete = open();
            assert!(!complete.interrupted());
            assert_eq!(complete.allocate(&keys).unwrap().order, [1, 5]);
            drop(complete);
            std::fs::remove_dir_all(dir).unwrap();
        });
    }

    #[test]
    fn unfinished_overwrite_never_updates_cache_or_allows_stale_reuse() {
        runtime().unwrap().block_on(async {
            let mut session = panel([vec![LIVE], vec![PNG], vec![LIVE], vec![[5, 0, 2, 0, 1]]]);
            session.store_clip(1, &[frame(1)]).await.unwrap();
            let error = session.store_clip(1, &[frame(2)]).await.unwrap_err();
            assert!(error.to_string().contains("No panel acknowledgement"));
            assert_eq!(
                session.saved[0].as_ref().unwrap().data,
                encode(&[frame(1)]).unwrap().data
            );
            assert!(session.store_clip(1, &[frame(1)]).await.is_err());
        });
    }
}
