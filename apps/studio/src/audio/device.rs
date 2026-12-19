use anyhow::{Context, Result, ensure};
use cpal::{
    Device, SupportedStreamConfig,
    traits::{DeviceTrait, HostTrait},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Input {
    #[default]
    Playback,
    Microphone,
    Output(String, String),
    Named(String, String),
}

impl Input {
    pub fn playback(&self) -> bool {
        matches!(self, Self::Playback | Self::Output(..))
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Output(_, name) | Self::Named(_, name) => Some(name),
            _ => None,
        }
    }

    pub fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Output(a, _), Self::Output(b, _)) | (Self::Named(a, _), Self::Named(b, _)) => {
                a == b
            }
            _ => self == other,
        }
    }

    #[cfg(target_os = "linux")]
    fn monitor(device: &Device) -> bool {
        device.id().is_ok_and(|id| id.id().ends_with(".monitor"))
            || device.description().is_ok_and(|desc| {
                desc.name().starts_with("Monitor of ") || desc.name().ends_with(".monitor")
            })
    }

    pub fn scan() -> Result<Vec<Self>> {
        let host = cpal::default_host();
        let mut inputs = Vec::new();
        for device in host.devices()? {
            let Ok(id) = device.id() else { continue };
            #[cfg(windows)]
            if device.supports_output() {
                inputs.push(Self::Output(id.to_string(), device.to_string()));
                continue;
            }
            if device.supports_input() {
                #[cfg(target_os = "linux")]
                if Self::monitor(&device) {
                    inputs.push(Self::Output(id.to_string(), device.to_string()));
                    continue;
                }
                inputs.push(Self::Named(id.to_string(), device.to_string()));
            }
        }
        ensure!(!inputs.is_empty(), "No audio devices found");
        inputs.sort_by(|a, b| a.name().cmp(&b.name()));
        Ok(inputs)
    }

    pub fn device(self) -> Result<(Device, SupportedStreamConfig)> {
        let host = cpal::default_host();
        let playback = self.playback();
        let device = match self {
            Self::Microphone => host
                .default_input_device()
                .context("No default audio input")?,
            Self::Named(id, _) | Self::Output(id, _) => host
                .device_by_id(&id.parse()?)
                .context("The selected audio device is unavailable")?,
            #[cfg(windows)]
            Self::Playback => host
                .default_output_device()
                .context("No default audio output")?,
            #[cfg(not(windows))]
            Self::Playback => anyhow::bail!("Select a playback monitor or loopback input"),
        };
        if playback {
            #[cfg(windows)]
            {
                // WASAPI opens a loopback input stream with the selected render endpoint's format.
                ensure!(device.supports_output(), "Expected an audio output");
                let config = device.default_output_config()?;
                return Ok((device, config));
            }
            #[cfg(target_os = "linux")]
            ensure!(Self::monitor(&device), "Expected a playback monitor");
            #[cfg(not(any(windows, target_os = "linux")))]
            anyhow::bail!("System audio is unavailable on this platform");
        }
        let config = device.default_input_config()?;
        Ok((device, config))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_playback_survives_rename_and_never_matches_another_route() {
        let saved = Input::Output("wasapi:media".into(), "Headphones".into());
        let restored: Input = ron::from_str(&ron::to_string(&saved).unwrap()).unwrap();
        assert!(restored.matches(&Input::Output("wasapi:media".into(), "Media".into())));
        assert!(!restored.matches(&Input::Output("wasapi:game".into(), "Headphones".into())));
        assert!(!restored.matches(&Input::Named("wasapi:media".into(), "Headphones".into())));
        assert!(!restored.matches(&Input::Playback));
    }
}
