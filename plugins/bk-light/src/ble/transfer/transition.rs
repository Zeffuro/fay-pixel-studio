use super::{Channel, Kind, LIVE_SLOT, Mode, Session};
use crate::act1025::{FILE_LIMIT, encode_png};
use crate::palette::{nearest, palette};
use anyhow::{Result, ensure};
use gif::{DisposalMethod, Encoder, Frame};
use pixel_outputs::WireFrame;
use std::time::Duration;
use tokio::time::sleep_until;

const STEPS: u16 = 3;
const TICKS: u16 = 4;
const PERIOD: Duration = Duration::from_millis((STEPS * TICKS * 10) as u64);
const COLORS: usize = 16;

impl<T: Channel> Session<T> {
    pub(in crate::ble) fn transition_delay(&self) -> Duration {
        if self.link.supports_transitions()
            && let Some(start) = self.last_live_start
        {
            PERIOD.saturating_sub(start.elapsed())
        } else {
            Duration::ZERO
        }
    }

    pub(in crate::ble) async fn send_frame(
        &mut self,
        previous: Option<&WireFrame>,
        frame: &WireFrame,
    ) -> Result<()> {
        ensure!(self.mode != Mode::Failed, "Reconnect the panel");
        if let Some(previous) = previous
            && self.link.supports_transitions()
            && let Ok(data) = transition(previous, frame)
        {
            if let Some(start) = self.last_live_start {
                sleep_until(start + PERIOD).await;
            }
            return self.upload(Kind::Gif, &data, LIVE_SLOT).await;
        }
        let data = encode_png(frame, !self.rgb_png)?;
        self.upload(Kind::Png, &data, LIVE_SLOT).await
    }
}

fn transition(previous: &WireFrame, frame: &WireFrame) -> Result<Vec<u8>> {
    ensure!(
        previous.panel_id == frame.panel_id
            && (previous.width, previous.height) == (64, 16)
            && (frame.width, frame.height) == (64, 16),
        "Expected two frames from the same 64×16 panel"
    );
    previous.validate().map_err(anyhow::Error::msg)?;
    frame.validate().map_err(anyhow::Error::msg)?;
    let mut samples = Vec::with_capacity(frame.pixels.len() * usize::from(STEPS));
    for step in 1..=STEPS {
        for (a, b) in previous.pixels.iter().zip(&frame.pixels) {
            samples.push(std::array::from_fn(|i| {
                ((u16::from(a[i]) * (STEPS - step) + u16::from(b[i]) * step) / STEPS) as u8
            }));
        }
    }
    let colors = palette(&samples, COLORS);
    let mut encoder = Encoder::new(Vec::new(), 64, 16, colors.as_flattened())?;
    for pixels in samples.chunks_exact(frame.pixels.len()) {
        let indices: Vec<_> = pixels.iter().map(|pixel| nearest(pixel, &colors)).collect();
        encoder.write_frame(&Frame {
            width: 64,
            height: 16,
            delay: TICKS,
            dispose: DisposalMethod::Keep,
            buffer: indices.into(),
            ..Default::default()
        })?;
    }
    let data = encoder.into_inner()?;
    ensure!(data.len() <= FILE_LIMIT, "Transition exceeds 48 KiB");
    Ok(data)
}
