use crate::act1025::{Kind, LIVE_SLOT};
use anyhow::{Context, Result, bail, ensure};
use btleplug::{
    api::{
        Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ValueNotification,
        WriteType,
    },
    platform::{Adapter, Manager, Peripheral},
};
use futures_util::{Stream, StreamExt};
use pixel_outputs::{NativeText, Output, PanelProgram, WireFrame};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::{
    runtime::{Builder, Runtime},
    time::{sleep, timeout},
};

mod info;
pub use info::{PanelInfo, RhythmReturn, Transfer, Writes};
mod handoff;
mod transfer;
pub use handoff::{DEFAULT_LEAD_MS, Handoff};
use transfer::{Channel, Request, Session, prepare_slot};
pub use transfer::{SlotProgress, StopwatchAction, UploadState};

const WRITE: u128 = 0x0000fa02_0000_1000_8000_00805f9b34fb;
const NOTIFY: u128 = 0x0000fa03_0000_1000_8000_00805f9b34fb;

fn runtime() -> Result<Runtime> {
    Ok(Builder::new_current_thread().enable_all().build()?)
}

fn identifier(p: &Peripheral) -> String {
    if cfg!(target_os = "macos") {
        p.id().to_string()
    } else {
        p.address().to_string()
    }
}

async fn adapter() -> Result<Adapter> {
    Manager::new()
        .await?
        .adapters()
        .await?
        .into_iter()
        .next()
        .context("No Bluetooth adapter")
}

pub fn scan() -> Result<Vec<(String, String)>> {
    runtime()?.block_on(async {
        timeout(Duration::from_secs(12), async {
            let radio = adapter().await?;
            radio.start_scan(Default::default()).await?;
            sleep(Duration::from_secs(4)).await;
            radio.stop_scan().await?;
            let mut list = Vec::new();
            for p in radio.peripherals().await? {
                if let Some(name) = p.properties().await?.and_then(|props| props.local_name) {
                    list.push((name, identifier(&p)));
                }
            }
            list.sort();
            Ok(list)
        })
        .await
        .context("Bluetooth scan timed out")?
    })
}

struct Link {
    _adapter: Adapter,
    panel: Peripheral,
    write: Characteristic,
    notes: Pin<Box<dyn Stream<Item = ValueNotification> + Send>>,
    mode: WriteType,
    writes: Writes,
    transfer: Transfer,
    info: PanelInfo,
}

#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    Check,
    Playback,
}

pub fn check_connection(address: &str, transfer: Transfer, cancelled: &AtomicBool) -> Result<()> {
    runtime()?.block_on(async {
        let link = timeout(
            Duration::from_secs(25),
            Link::open(address, transfer, cancelled, Purpose::Check),
        )
        .await??;
        timeout(Duration::from_secs(3), link.panel.disconnect()).await??;
        Ok(())
    })
}

impl Link {
    async fn open(
        address: &str,
        transfer: Transfer,
        cancelled: &AtomicBool,
        purpose: Purpose,
    ) -> Result<Self> {
        let radio = adapter().await?;
        radio.start_scan(Default::default()).await?;
        let found = timeout(Duration::from_secs(8), async {
            loop {
                ensure!(!cancelled.load(Ordering::Acquire), "Cancelled");
                for p in radio.peripherals().await? {
                    if identifier(&p).eq_ignore_ascii_case(address.trim()) {
                        return Ok::<_, anyhow::Error>(p);
                    }
                }
                sleep(Duration::from_millis(150)).await;
            }
        })
        .await;
        radio.stop_scan().await?;
        let panel = found.context("Panel not found")??;
        ensure!(!cancelled.load(Ordering::Acquire), "Cancelled");
        if purpose == Purpose::Check {
            ensure!(!panel.is_connected().await?, "Panel is already connected");
        }
        let result = timeout(
            Duration::from_secs(12),
            Self::initialize(radio, panel.clone(), transfer, cancelled, purpose),
        )
        .await;
        if !matches!(result, Ok(Ok(_))) {
            let _ = timeout(Duration::from_secs(2), panel.disconnect()).await;
        }
        result.context("Panel connection timed out")?
    }

    async fn initialize(
        radio: Adapter,
        panel: Peripheral,
        transfer: Transfer,
        cancelled: &AtomicBool,
        purpose: Purpose,
    ) -> Result<Self> {
        panel.connect().await?;
        ensure!(!cancelled.load(Ordering::Acquire), "Cancelled");
        panel.discover_services().await?;
        let channel = |id| {
            panel
                .characteristics()
                .into_iter()
                .find(|c| c.uuid.as_u128() == id)
                .context("Missing BK-Light characteristic")
        };
        let write = channel(WRITE)?;
        let notify = channel(NOTIFY)?;
        let fast = transfer == Transfer::Auto
            && write
                .properties
                .contains(CharPropFlags::WRITE_WITHOUT_RESPONSE);
        let mode = if fast {
            WriteType::WithoutResponse
        } else {
            ensure!(
                write.properties.contains(CharPropFlags::WRITE),
                "Confirmed writes unavailable"
            );
            WriteType::WithResponse
        };
        let notes = panel.notifications().await?;
        panel.subscribe(&notify).await?;
        let mut link = Self {
            _adapter: radio,
            panel,
            write,
            notes,
            mode,
            writes: Writes::select(PanelInfo::default(), transfer, fast),
            transfer,
            info: PanelInfo::default(),
        };
        // Setup verifies both characteristics without syncing the clock or writing a frame.
        if purpose == Purpose::Check {
            return Ok(link);
        }
        link.command(&info::clock(chrono::Local::now())).await?;
        let info = timeout(Duration::from_secs(3), link.wait(|n| Ok(info::reply(n, 1))))
            .await
            .context("Device ID timeout")??;
        link.info.family = info[4];
        ensure!(link.info.dimensions().is_some(), "Unrecognized panel type");
        link.command(&[4, 0, 5, 128]).await?;
        if let Ok(result) = timeout(
            Duration::from_millis(750),
            link.wait(|n| Ok(info::reply(n, 5))),
        )
        .await
        {
            link.info.firmware = info::version(&result?);
        }
        #[cfg(windows)]
        {
            link.info.mtu = timeout(Duration::from_secs(2), info::mtu(link.panel.address()))
                .await
                .ok()
                .flatten();
        }
        link.writes = Writes::select(link.info, transfer, fast);
        ensure!(!cancelled.load(Ordering::Acquire), "Cancelled");
        Ok(link)
    }
}

impl Channel for Link {
    fn needs_distinct_slot_files(&self) -> bool {
        self.info.action_14_2()
    }

    fn supports_transitions(&self) -> bool {
        self.transfer == Transfer::Auto && self.native_step().is_some()
    }

    fn native_step(&self) -> Option<usize> {
        self.writes.native_chunk(self.info)
    }

    fn step(&self, kind: Kind, slot: u8) -> usize {
        self.writes.chunk(kind, slot)
    }

    async fn command(&mut self, bytes: &[u8]) -> Result<()> {
        self.panel.write(&self.write, bytes, self.mode).await?;
        Ok(())
    }

    async fn notification(&mut self) -> Result<Vec<u8>> {
        while let Some(note) = self.notes.next().await {
            if note.uuid.as_u128() == NOTIFY {
                return Ok(note.value);
            }
        }
        bail!("Panel disconnected")
    }
}

pub struct Display {
    session: Session<Link>,
    rt: Runtime,
}

impl Display {
    pub fn with_slot_delay(mut self, delay_ms: u16) -> Self {
        if self.info().action_14_2() {
            self.session.slot_delay_ms = delay_ms.min(10_000);
        }
        self
    }

    pub fn with_live_return(mut self, delay: Option<u16>) -> Self {
        if self.info().action_14_2() {
            self.session.direct_after_live = delay.map(|ms| ms.min(10_000));
        }
        self
    }

    pub fn with_rhythm_return(mut self, mode: RhythmReturn) -> Self {
        self.session.rhythm_return = mode.for_panel(self.info());
        self
    }

    pub fn with_handoff(self, manual_ms: Option<u16>) -> Self {
        self.session.handoff.set_manual(manual_ms);
        self
    }

    pub fn handoff(&self) -> Option<Handoff> {
        self.session
            .direct_after_live
            .map(|_| self.session.handoff.clone())
    }

    pub fn confirming_slots(&self) -> bool {
        self.session.confirm_slots.is_some()
    }

    pub fn progress(&self) -> SlotProgress {
        self.session.progress.clone()
    }

    pub fn writes(&self) -> Writes {
        let mut writes = self.session.link.writes;
        if let Some(chunk) = self.session.confirm_slots {
            writes.stored = chunk;
        }
        writes
    }

    pub fn info(&self) -> PanelInfo {
        self.session.link.info
    }

    pub fn check_probe(&self, chunk: usize, confirmed: bool) -> Result<()> {
        let link = &self.session.link;
        ensure!(
            (1..=link.info.max_chunk()).contains(&chunk),
            "Write exceeds negotiated limit"
        );
        let required = if confirmed {
            CharPropFlags::WRITE
        } else {
            CharPropFlags::WRITE_WITHOUT_RESPONSE
        };
        ensure!(
            link.write.properties.contains(required),
            "Write mode unavailable"
        );
        Ok(())
    }

    pub fn probe_upload(
        &mut self,
        kind: Kind,
        bytes: &[u8],
        chunk: usize,
        confirmed: bool,
    ) -> Result<()> {
        self.check_probe(chunk, confirmed)?;
        let link = &mut self.session.link;
        let previous = (link.mode, link.writes);
        link.mode = if confirmed {
            WriteType::WithResponse
        } else {
            WriteType::WithoutResponse
        };
        link.writes = Writes {
            png: chunk,
            gif: chunk,
            confirmed,
            ..link.writes
        };
        let result = self.upload(kind, bytes);
        (self.session.link.mode, self.session.link.writes) = previous;
        result
    }

    pub fn with_memory(mut self, memory: crate::memory::Memory) -> Self {
        let link = &self.session.link;
        self.session.confirm_slots = link.writes.confirmed_slot_size(
            link.info,
            link.transfer,
            link.write.properties.contains(CharPropFlags::WRITE),
            memory.interrupted(),
        );
        self.session.memory = Some(memory);
        self
    }

    pub fn connect(address: &str, fast: bool) -> Result<Self> {
        Self::connect_cancellable(address, fast, &AtomicBool::new(false))
    }

    pub fn connect_cancellable(address: &str, fast: bool, cancelled: &AtomicBool) -> Result<Self> {
        Self::connect_with(
            address,
            if fast {
                Transfer::Auto
            } else {
                Transfer::Compatible
            },
            cancelled,
        )
    }

    pub fn connect_with(address: &str, transfer: Transfer, cancelled: &AtomicBool) -> Result<Self> {
        ensure!(!address.trim().is_empty(), "Select a panel");
        let rt = runtime()?;
        let link = rt.block_on(async {
            timeout(
                Duration::from_secs(25),
                Link::open(address, transfer, cancelled, Purpose::Playback),
            )
            .await
        })??;
        let mut session = Session::new(link);
        // This firmware acknowledges indexed PNGs even when the panel stays black.
        session.rgb_png = session.link.info.action_14_2();
        Ok(Self { session, rt })
    }

    pub fn upload(&mut self, kind: Kind, bytes: &[u8]) -> Result<()> {
        self.rt
            .block_on(self.session.upload(kind, bytes, LIVE_SLOT))
    }

    pub fn set_brightness(&mut self, percent: u8) -> Result<()> {
        self.rt
            .block_on(self.session.native(Request::Brightness(percent)))
    }

    pub fn set_power(&mut self, on: bool) -> Result<()> {
        self.rt.block_on(self.session.native(Request::Power(on)))
    }

    pub fn stopwatch(&mut self, action: StopwatchAction) -> Result<()> {
        self.rt
            .block_on(self.session.native(Request::Timer(action)))
    }

    pub fn test_clock_face(&mut self, id: u8) -> Result<()> {
        self.rt
            .block_on(self.session.native(Request::ClockTrial(id)))
    }

    pub fn draw_pixel(&mut self, x: u8, y: u8, rgb: [u8; 3]) -> Result<()> {
        self.rt
            .block_on(self.session.native(Request::Pixel { x, y, rgb }))
    }

    pub fn send_rgb(&mut self, frame: &WireFrame) -> Result<()> {
        self.rt.block_on(self.session.native(Request::Rgb(frame)))
    }
}

impl Output for Display {
    fn transition_delay(&self) -> Duration {
        self.session.transition_delay()
    }

    fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
        self.rt
            .block_on(self.session.send_frame(None, frame))
            .map_err(|e| format!("{e:#}"))
    }

    fn send_transition(&mut self, previous: &WireFrame, frame: &WireFrame) -> Result<(), String> {
        self.rt
            .block_on(self.session.send_frame(Some(previous), frame))
            .map_err(|e| format!("{e:#}"))
    }
}

impl pixel_outputs::ClipOutput for Display {
    fn send_after_slots(&mut self, frame: &WireFrame) -> Result<(), String> {
        self.rt
            .block_on(self.session.send_after_slots(frame))
            .map_err(|e| format!("{e:#}"))
    }

    fn slot_exit_lead_ms(&self) -> u64 {
        if self.session.direct_after_live.is_some() {
            u64::from(self.session.handoff.timing().0)
        } else {
            0
        }
    }

    fn slot_clock(&self) -> pixel_outputs::SlotClock {
        self.session.slot_clock
    }

    fn fits_clip(&self, frames: &[(WireFrame, u16)]) -> bool {
        crate::animation::encode(frames).is_ok()
    }

    fn fits_once(&self, frames: &[(WireFrame, u16)]) -> bool {
        crate::animation::encode_once(frames).is_ok()
    }

    fn play_once(&mut self, frames: &[(WireFrame, u16)]) -> Result<(), String> {
        self.rt
            .block_on(self.session.play_once(frames))
            .map_err(|e| format!("{e:#}"))
    }

    fn supports_program(&self, program: &PanelProgram) -> bool {
        crate::stock_program(program) && self.session.supports_program(program)
    }

    fn send_program(&mut self, program: &PanelProgram) -> Result<(), String> {
        self.rt
            .block_on(self.session.native(Request::Program(*program)))
            .map_err(|e| format!("{e:#}"))
    }

    fn supports_text(&self) -> bool {
        self.session.link.native_step().is_some()
    }

    fn supports_inline_images(&self) -> bool {
        self.info()
            .supports_inline_images(self.session.link.transfer)
    }

    fn supports_text_run(&self, run: &NativeText) -> bool {
        self.supports_text()
            && (!run.has_images()
                || (self.supports_inline_images() && crate::text_packet(run).is_ok()))
    }

    fn send_text(&mut self, text: &NativeText) -> Result<(), String> {
        if text.has_images() && !self.supports_inline_images() {
            return Err("Panel does not support inline images".into());
        }
        self.rt
            .block_on(self.session.send_text(text))
            .map_err(|e| format!("{e:#}"))
    }

    fn send_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<(), String> {
        self.play_timed_clip(frames).map(|_| ())
    }

    fn play_timed_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<Option<u8>, String> {
        self.rt
            .block_on(self.session.play_clip(frames))
            .map_err(|e| format!("{e:#}"))
    }

    fn validate_slot(&self, slot: u8, frames: &[(WireFrame, u16)]) -> Result<(), String> {
        prepare_slot(slot, frames, None)
            .map(|_| ())
            .map_err(|e| format!("{e:#}"))
    }

    fn managed_slots(&self) -> u8 {
        self.session
            .memory
            .as_ref()
            .map_or(0, crate::memory::Memory::capacity)
    }

    fn preload_plan(&self, clips: &[Vec<(WireFrame, u16)>], reserved: &[u8]) -> Vec<(usize, u8)> {
        let Some(bank) = &self.session.memory else {
            return vec![];
        };
        let keys = clips
            .iter()
            .map(|frames| {
                crate::animation::encode(frames)
                    .ok()
                    .map(|clip| crate::memory::Fingerprint::of(&clip))
            })
            .collect::<Option<Vec<_>>>();
        keys.map_or_else(Vec::new, |keys| bank.preload_plan(&keys, reserved))
    }

    fn store_clip(&mut self, slot: u8, frames: &[(WireFrame, u16)]) -> Result<(), String> {
        let mode = self.session.link.mode;
        let chunk = self.session.link.writes.stored;
        if let Some(size) = self.session.confirm_slots {
            self.session.link.mode = WriteType::WithResponse;
            self.session.link.writes.stored = size;
        }
        let result = self.rt.block_on(self.session.store_clip(slot, frames));
        self.session.link.mode = mode;
        self.session.link.writes.stored = chunk;
        result.map_err(|e| format!("{e:#}"))
    }

    fn play_slots(&mut self, slots: &[u8]) -> Result<(), String> {
        self.rt
            .block_on(self.session.play_slots(slots))
            .map_err(|e| format!("{e:#}"))
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        self.rt.block_on(async {
            let _ = timeout(Duration::from_secs(3), self.session.link.panel.disconnect()).await;
        });
    }
}
