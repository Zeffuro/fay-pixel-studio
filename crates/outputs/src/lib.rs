#![forbid(unsafe_code)]

mod dispatch;
mod wall;

pub use dispatch::{Dispatcher, Output, Status, VirtualOutput};
pub use pixel_core::{NativeText, PanelProgram, TextEffect, TextTile};
pub use wall::{Panel, Wall, WireFrame};

#[derive(Clone, Copy, Debug, Default)]
pub enum SlotClock {
    #[default]
    Accepted,
    /// The panel holds its last frame after acknowledging the new slot order.
    Starting { at: std::time::Instant },
    /// An earlier clip may keep playing until its own boundary after the command succeeds.
    Finishing {
        slot: u8,
        started: std::time::Instant,
    },
}

/// Upload a timed sequence and return only after device acknowledgement.
/// Delays are in centiseconds. A still frame replaces any running animation.
pub trait ClipOutput: Output {
    fn send_after_slots(&mut self, frame: &WireFrame) -> Result<(), String> {
        self.send(frame)
    }

    fn slot_exit_lead_ms(&self) -> u64 {
        0
    }

    fn slot_clock(&self) -> SlotClock {
        SlotClock::Accepted
    }

    fn fits_clip(&self, _frames: &[(WireFrame, u16)]) -> bool {
        true
    }

    fn fits_once(&self, _frames: &[(WireFrame, u16)]) -> bool {
        false
    }

    /// Temporary playback only. Do not recall or modify a looping slot.
    fn play_once(&mut self, _frames: &[(WireFrame, u16)]) -> Result<(), String> {
        Err("Display does not support one-shot clips".into())
    }

    fn supports_program(&self, _program: &PanelProgram) -> bool {
        false
    }

    fn send_program(&mut self, _program: &PanelProgram) -> Result<(), String> {
        Err("Display does not support this program".into())
    }

    fn supports_text(&self) -> bool {
        false
    }

    fn supports_inline_images(&self) -> bool {
        false
    }

    fn supports_text_run(&self, run: &NativeText) -> bool {
        self.supports_text() && (!run.has_images() || self.supports_inline_images())
    }

    fn send_text(&mut self, _text: &NativeText) -> Result<(), String> {
        Err("Display does not support native text".into())
    }

    fn send_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<(), String>;

    /// Returns the recalled slot when a saved clip replaces a temporary upload.
    fn play_timed_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<Option<u8>, String> {
        self.send_clip(frames)?;
        Ok(None)
    }

    fn validate_slot(&self, _slot: u8, _frames: &[(WireFrame, u16)]) -> Result<(), String> {
        Err("Display does not support stored playlists".into())
    }

    fn managed_slots(&self) -> u8 {
        0
    }

    /// Return (clip index, slot) writes for later lookup by play_timed_clip.
    fn preload_plan(&self, _clips: &[Vec<(WireFrame, u16)>], _reserved: &[u8]) -> Vec<(usize, u8)> {
        Vec::new()
    }

    fn store_clip(&mut self, _slot: u8, _frames: &[(WireFrame, u16)]) -> Result<(), String> {
        Err("Display does not support stored playlists".into())
    }

    fn play_slots(&mut self, _slots: &[u8]) -> Result<(), String> {
        Err("Display does not support stored playlists".into())
    }
}
