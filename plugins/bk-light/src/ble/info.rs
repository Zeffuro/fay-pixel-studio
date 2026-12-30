use crate::act1025::{Kind, LIVE_SLOT};
use chrono::Timelike;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RhythmReturn {
    #[default]
    Standard,
    FinishPrevious,
    Direct {
        delay_ms: u16,
    },
}

impl RhythmReturn {
    pub(super) fn for_panel(self, info: PanelInfo) -> Self {
        if info.action_14_2() {
            self
        } else {
            Self::Standard
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transfer {
    #[default]
    Auto,
    Confirmed,
    Compatible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Writes {
    pub png: usize,
    pub gif: usize,
    pub stored: usize,
    pub confirmed: bool,
}

impl Writes {
    pub(super) fn select(info: PanelInfo, transfer: Transfer, fast: bool) -> Self {
        let confirmed = !fast || transfer != Transfer::Auto;
        let base = if info.family == 0x83 && !confirmed {
            info.max_chunk().min(244)
        } else {
            20
        };
        // Only this firmware and negotiated size have passed the multi-window playback test.
        let wide = info.family == 0x83
            && info.firmware == Some([14, 2, 7, 4])
            && info.max_chunk() == 512
            && transfer != Transfer::Compatible;
        Self {
            png: if wide && transfer == Transfer::Confirmed {
                512
            } else {
                base
            },
            gif: if wide { 512 } else { base },
            stored: base,
            confirmed,
        }
    }

    pub(super) fn confirmed_slot_size(
        self,
        info: PanelInfo,
        transfer: Transfer,
        can_confirm: bool,
        interrupted: bool,
    ) -> Option<usize> {
        if transfer != Transfer::Auto || !can_confirm || self.confirmed {
            return None;
        }
        if interrupted {
            Some(20)
        } else {
            info.action_14_2().then_some(self.stored)
        }
    }

    pub(super) fn chunk(self, kind: Kind, slot: u8) -> usize {
        match (slot, kind) {
            (LIVE_SLOT, Kind::Png) => self.png,
            (LIVE_SLOT, Kind::Gif) => self.gif,
            _ => self.stored,
        }
    }

    pub(super) fn native_chunk(self, info: PanelInfo) -> Option<usize> {
        (info.family == 0x83).then_some(self.stored)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PanelInfo {
    pub family: u8,
    pub firmware: Option<[u8; 4]>,
    pub mtu: Option<u16>,
}

impl PanelInfo {
    pub fn action_14_2(self) -> bool {
        self.family == 0x83 && self.firmware == Some([14, 2, 7, 4])
    }

    pub fn supports_inline_images(self, transfer: Transfer) -> bool {
        transfer == Transfer::Auto && self.action_14_2()
    }

    pub fn dimensions(self) -> Option<(u32, u32)> {
        match self.family {
            0x83 => Some((64, 16)),
            0x81 => Some((32, 32)),
            _ => None,
        }
    }

    pub fn max_chunk(self) -> usize {
        // ATT writes need a three-byte header and cannot exceed one attribute.
        usize::from(self.mtu.unwrap_or(23).saturating_sub(3)).min(512)
    }
}

pub(super) fn clock(time: impl Timelike) -> [u8; 8] {
    [
        8,
        0,
        1,
        128,
        time.hour() as u8,
        time.minute() as u8,
        time.second() as u8,
        0,
    ]
}

pub(super) fn reply(bytes: &[u8], command: u8) -> bool {
    matches!(bytes, [lo, hi, op, 0x80, _, ..] if *op == command
        && usize::from(u16::from_le_bytes([*lo, *hi])) == bytes.len())
}

pub(super) fn version(bytes: &[u8]) -> Option<[u8; 4]> {
    reply(bytes, 5)
        .then(|| bytes[4..].try_into().ok())
        .flatten()
}

#[cfg(windows)]
pub(super) async fn mtu(address: btleplug::api::BDAddr) -> Option<u16> {
    use windows::Devices::Bluetooth::{BluetoothLEDevice, GenericAttributeProfile::GattSession};
    let device = BluetoothLEDevice::FromBluetoothAddressAsync(address.into())
        .ok()?
        .await
        .ok()?;
    let session = GattSession::FromDeviceIdAsync(&device.BluetoothDeviceId().ok()?)
        .ok()?
        .await
        .ok()?;
    session.MaxPduSize().ok().filter(|&n| n >= 23)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_and_version_replies_check_framing() {
        assert_eq!(
            clock(chrono::NaiveTime::from_hms_opt(14, 6, 50).unwrap()),
            [8, 0, 1, 128, 14, 6, 50, 0]
        );
        for (packet, size) in [
            (&[11, 0, 1, 128, 131, 6, 50, 0, 0, 1, 0][..], (64, 16)),
            (&[12, 0, 1, 128, 129, 6, 50, 0, 0, 1, 0, 1][..], (32, 32)),
            (&[12, 0, 1, 128, 129, 6, 50, 0, 8, 1, 0, 1][..], (32, 32)),
        ] {
            assert!(reply(packet, 1));
            assert_eq!(
                PanelInfo {
                    family: packet[4],
                    ..Default::default()
                }
                .dimensions(),
                Some(size)
            );
            assert!(!reply(&packet[..packet.len() - 1], 1));
        }
        assert_eq!(version(&[8, 0, 5, 128, 14, 3, 7, 1]), Some([14, 3, 7, 1]));
        assert_eq!(version(&[8, 0, 1, 128, 14, 3, 7, 1]), None);
        assert_eq!(version(&[9, 0, 5, 128, 14, 3, 7, 1, 0]), None);
        assert_eq!(version(&[]), None);
        assert_eq!(PanelInfo::default().dimensions(), None);
    }

    #[test]
    fn inline_images_require_auto_transfer_and_known_long_panel_firmware() {
        let known = PanelInfo {
            family: 0x83,
            firmware: Some([14, 2, 7, 4]),
            mtu: None,
        };
        assert!(known.supports_inline_images(Transfer::Auto));
        assert!(!known.supports_inline_images(Transfer::Confirmed));
        assert!(!known.supports_inline_images(Transfer::Compatible));
        for panel in [
            PanelInfo {
                family: 0x81,
                ..known
            },
            PanelInfo {
                firmware: None,
                ..known
            },
            PanelInfo {
                firmware: Some([14, 2, 7, 5]),
                ..known
            },
        ] {
            assert!(!panel.supports_inline_images(Transfer::Auto));
        }
    }

    #[test]
    fn auto_confirms_saved_clips_without_changing_live_writes() {
        let panel = PanelInfo {
            family: 0x83,
            firmware: Some([14, 2, 7, 4]),
            mtu: Some(517),
        };
        let auto = Writes::select(panel, Transfer::Auto, true);
        let size = |info, can_confirm, interrupted| {
            auto.confirmed_slot_size(info, Transfer::Auto, can_confirm, interrupted)
        };
        assert_eq!(size(panel, true, false), Some(244));
        assert_eq!(size(panel, true, true), Some(20));
        assert_eq!(size(panel, false, true), None);
        assert_eq!(size(PanelInfo::default(), true, false), None);
        assert_eq!(size(PanelInfo::default(), true, true), Some(20));
        assert_eq!(
            auto.confirmed_slot_size(panel, Transfer::Compatible, true, true),
            None
        );
        assert_eq!(auto.chunk(Kind::Gif, LIVE_SLOT), 512);
        assert!(!auto.confirmed);
    }

    #[test]
    fn rhythm_calibration_requires_matching_firmware() {
        let known = PanelInfo {
            family: 0x83,
            firmware: Some([14, 2, 7, 4]),
            mtu: None,
        };
        for mode in [
            RhythmReturn::Direct { delay_ms: 1900 },
            RhythmReturn::FinishPrevious,
        ] {
            assert_eq!(mode.for_panel(known), mode);
            for panel in [
                PanelInfo {
                    family: 0x81,
                    ..known
                },
                PanelInfo {
                    firmware: None,
                    ..known
                },
                PanelInfo {
                    firmware: Some([14, 2, 7, 5]),
                    ..known
                },
            ] {
                assert_eq!(mode.for_panel(panel), RhythmReturn::Standard);
            }
        }
    }

    #[test]
    fn temporary_profiles_preserve_stored_writes_and_respect_compatibility() {
        let info = PanelInfo {
            family: 0x83,
            firmware: Some([14, 2, 7, 4]),
            mtu: Some(517),
        };
        let auto = Writes::select(info, Transfer::Auto, true);
        assert_eq!(auto.chunk(Kind::Gif, LIVE_SLOT), 512);
        assert_eq!(auto.chunk(Kind::Png, LIVE_SLOT), 244);
        assert_eq!(auto.chunk(Kind::Gif, 10), 244);
        assert_eq!(auto.native_chunk(info), Some(244));
        assert_eq!(
            auto.native_chunk(PanelInfo {
                family: 0x81,
                ..info
            }),
            None
        );
        assert_eq!(auto.native_chunk(PanelInfo::default()), None);
        assert!(!auto.confirmed);
        assert_eq!(Writes::select(info, Transfer::Auto, false).png, 20);
        let confirmed = Writes::select(info, Transfer::Confirmed, false);
        assert_eq!(
            (confirmed.png, confirmed.gif, confirmed.stored),
            (512, 512, 20)
        );
        assert!(confirmed.confirmed);
        assert_eq!(confirmed.native_chunk(info), Some(20));
        let safe = Writes::select(info, Transfer::Compatible, false);
        assert_eq!((safe.png, safe.gif, safe.stored), (20, 20, 20));
        assert_eq!(
            Writes::select(
                PanelInfo {
                    firmware: None,
                    ..info
                },
                Transfer::Auto,
                true
            )
            .gif,
            244
        );
        assert_eq!(
            Writes::select(
                PanelInfo {
                    mtu: Some(247),
                    ..info
                },
                Transfer::Auto,
                true
            )
            .gif,
            244
        );
        assert_eq!(
            Writes::select(
                PanelInfo {
                    family: 0x81,
                    ..info
                },
                Transfer::Auto,
                true
            )
            .gif,
            20
        );
        assert_eq!(
            Writes::select(PanelInfo { mtu: None, ..info }, Transfer::Auto, true).gif,
            20
        );
    }

    #[test]
    fn write_limit_tracks_each_connection() {
        for (mtu, limit) in [
            (None, 20),
            (Some(23), 20),
            (Some(247), 244),
            (Some(517), 512),
        ] {
            assert_eq!(
                PanelInfo {
                    mtu,
                    ..Default::default()
                }
                .max_chunk(),
                limit
            );
        }
    }
}
