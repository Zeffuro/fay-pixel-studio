use super::{Channel, Mode, Session};
use crate::{act1025::ProtocolError, ble::info};
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Local, NaiveDateTime};
use pixel_outputs::{PanelProgram, WireFrame};
use std::time::Duration;
use tokio::time::{sleep, timeout};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum StopwatchAction {
    Stop = 0,
    Start = 1,
    Pause = 2,
}

#[derive(Clone, Copy)]
pub(in crate::ble) enum Request<'a> {
    Program(PanelProgram),
    ClockTrial(u8),
    Timer(StopwatchAction),
    Power(bool),
    Brightness(u8),
    Pixel { x: u8, y: u8, rgb: [u8; 3] },
    Rgb(&'a WireFrame),
}

fn timer(action: StopwatchAction) -> [u8; 5] {
    [5, 0, 9, 0x80, action as u8]
}

impl Request<'_> {
    fn packet(self, now: NaiveDateTime) -> Result<Vec<u8>> {
        use PanelProgram::*;
        Ok(match self {
            Self::Program(Clock { style, .. }) | Self::ClockTrial(style) => {
                let (hour24, date) = match self {
                    Self::Program(Clock { hour24, date, .. }) => {
                        ensure!((1..=8).contains(&style), "Clock style must be 1–8");
                        (hour24, date)
                    }
                    _ => {
                        ensure!(style <= 25, "Expected a clock ID from 0 to 25");
                        (true, false)
                    }
                };
                ensure!(
                    (2000..=2099).contains(&now.year()),
                    "Clock year must be 2000–2099"
                );
                vec![
                    11,
                    0,
                    6,
                    1,
                    style,
                    hour24.into(),
                    date.into(),
                    (now.year() - 2000) as u8,
                    now.month() as u8,
                    now.day() as u8,
                    now.weekday().number_from_monday() as u8,
                ]
            }
            Self::Program(Score { home, away }) => {
                ensure!(home <= 99 && away <= 99, "Panel scores must be 0–99");
                vec![8, 0, 10, 0x80, home, 0, away, 0]
            }
            Self::Program(Stopwatch) => timer(StopwatchAction::Start).to_vec(),
            Self::Program(Rhythm { style, levels }) => {
                ensure!(
                    style <= 4 && levels.iter().all(|n| *n <= 15),
                    "Invalid panel rhythm"
                );
                let mut packet = vec![16, 0, 1, 2, style];
                packet.extend_from_slice(&levels);
                packet
            }
            Self::Program(RhythmFrame { style, frame }) => {
                ensure!(style <= 1 && frame <= 7, "Invalid panel rhythm frame");
                vec![6, 0, 0, 2, frame, style]
            }
            Self::Timer(action) => timer(action).to_vec(),
            Self::Power(on) => vec![5, 0, 7, 1, on.into()],
            Self::Brightness(percent) => {
                ensure!(percent <= 100, "Device brightness must be 0–100%");
                vec![5, 0, 4, 0x80, percent]
            }
            Self::Pixel {
                x,
                y,
                rgb: [r, g, b],
            } => {
                ensure!(x < 64 && y < 16, "Pixel outside 64×16 panel");
                vec![10, 0, 5, 1, 0, r, g, b, x, y]
            }
            Self::Rgb(frame) => {
                ensure!(
                    (frame.width, frame.height) == (64, 16),
                    "Raw RGB requires a 64×16 frame"
                );
                frame.validate().map_err(anyhow::Error::msg)?;
                let mut packet = vec![9, 12, 0, 0, 0, 0, 12, 0, 0];
                packet.extend_from_slice(frame.pixels.as_flattened());
                packet
            }
        })
    }
}

fn status(note: &[u8], command: &[u8]) -> Result<bool> {
    if matches!(note, [5, 0, _, _, _]) && note[2..4] == command[2..4] {
        ensure!(note[4] == 1, ProtocolError::Rejected(note[4]));
        return Ok(true);
    }
    Ok(false)
}

#[test]
fn clock_date_uses_local_year_and_monday_based_weekday() {
    let command = Request::Program(PanelProgram::Clock {
        style: 7,
        hour24: false,
        date: true,
    });
    let packet = |year, month, day| {
        let now = chrono::NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(23, 59, 59)
            .unwrap();
        command.packet(now)
    };
    assert_eq!(
        packet(2024, 2, 29).unwrap(),
        [11, 0, 6, 1, 7, 0, 1, 24, 2, 29, 4]
    );
    assert_eq!(packet(2000, 1, 2).unwrap()[7..], [0, 1, 2, 7]);
    assert_eq!(packet(2099, 1, 5).unwrap()[7..], [99, 1, 5, 1]);
    assert!(packet(1999, 1, 1).is_err());
    assert!(packet(2100, 1, 1).is_err());
}

impl<T: Channel> Session<T> {
    pub(in crate::ble) fn supports_program(&self, program: &PanelProgram) -> bool {
        self.link.native_step().is_some()
            && Request::Program(*program)
                .packet(Local::now().naive_local())
                .is_ok()
    }

    async fn stop_timer(&mut self) -> Result<()> {
        self.link.drain()?;
        timeout(
            Duration::from_secs(5),
            self.link.command(&timer(StopwatchAction::Stop)),
        )
        .await
        .context("Stopwatch reset timed out")??;
        sleep(Duration::from_millis(100)).await;
        Ok(())
    }

    pub(super) async fn begin_content(&mut self) -> Result<Mode> {
        let previous = std::mem::replace(&mut self.mode, Mode::Failed);
        if previous == Mode::Stopwatch {
            self.stop_timer().await?;
        }
        Ok(previous)
    }

    pub(super) async fn leave_drawing(&mut self) -> Result<()> {
        self.link.drain()?;
        self.link.command(&[5, 0, 4, 1, 0]).await?;
        sleep(Duration::from_millis(200)).await;
        Ok(())
    }

    pub(in crate::ble) async fn native(&mut self, request: Request<'_>) -> Result<()> {
        ensure!(self.mode != Mode::Failed, "Reconnect the panel");
        let chunk = self
            .link
            .native_step()
            .context("Native commands require a 64×16 panel")?;
        let now = Local::now().naive_local();
        let packet = request.packet(now)?;
        let previous = match request {
            Request::Brightness(_) | Request::Power(_) | Request::Timer(_) => {
                std::mem::replace(&mut self.mode, Mode::Failed)
            }
            _ => self.begin_content().await?,
        };
        let limit = if matches!(request, Request::Rgb(_)) {
            25
        } else {
            8
        };
        self.mode = timeout(Duration::from_secs(limit), async {
            if previous == Mode::Drawing
                && !matches!(
                    request,
                    Request::Pixel { .. } | Request::Brightness(_) | Request::Power(_)
                )
            {
                self.leave_drawing().await?;
            }
            match request {
                Request::Program(PanelProgram::Clock { .. }) | Request::ClockTrial(_) => {
                    self.link.drain()?;
                    self.link.command(&info::clock(now)).await?;
                    let reply = self.link.wait(|n| Ok(info::reply(n, 1)));
                    let id = timeout(Duration::from_secs(3), reply)
                        .await
                        .context("Clock sync timed out")??;
                    ensure!(id[4] == 0x83, "Wrong panel family in clock reply");
                }
                Request::Program(PanelProgram::Stopwatch) if previous != Mode::Stopwatch => {
                    self.stop_timer().await?;
                }
                Request::Pixel { .. } if previous != Mode::Drawing => {
                    self.link.enter_live().await?;
                }
                _ => {}
            }
            self.link.write_window(&packet, chunk).await?;
            // Most native commands have no documented panel notification.
            Ok::<_, anyhow::Error>(match request {
                Request::Program(PanelProgram::Clock { .. }) | Request::ClockTrial(_) => {
                    let reply = self.link.wait(|n| status(n, &packet));
                    if let Ok(result) = timeout(Duration::from_millis(700), reply).await {
                        // A negative clock reply completes a trial. Transport failures still poison the session.
                        if matches!(request, Request::ClockTrial(_))
                            && let Err(error) = &result
                            && matches!(
                                error.downcast_ref::<ProtocolError>(),
                                Some(ProtocolError::Rejected(_))
                            )
                        {
                            self.mode = Mode::Unknown;
                        }
                        result?;
                    }
                    Mode::Unknown
                }
                Request::Brightness(_) => {
                    let reply = self.link.wait(|n| status(n, &packet));
                    timeout(Duration::from_secs(3), reply)
                        .await
                        .context("No brightness acknowledgement")??;
                    previous
                }
                Request::Power(_) => previous,
                Request::Program(
                    PanelProgram::Rhythm { .. } | PanelProgram::RhythmFrame { .. },
                ) => Mode::Rhythm,
                Request::Pixel { .. } => Mode::Drawing,
                Request::Program(PanelProgram::Stopwatch)
                | Request::Timer(StopwatchAction::Start | StopwatchAction::Pause) => {
                    Mode::Stopwatch
                }
                _ => Mode::Unknown,
            })
        })
        .await
        .context("Native panel command timed out")??;
        Ok(())
    }
}
