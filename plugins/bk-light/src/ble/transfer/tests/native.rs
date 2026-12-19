use super::*;
use Request::{Brightness, Pixel, Power, Program, Rgb, Timer};
use pixel_outputs::PanelProgram::{self, *};

#[test]
fn mixed_text_rejects_overflow_before_writes_and_waits_for_the_text_ack() -> Result<()> {
    runtime()?.block_on(async {
        let image = pixel_outputs::TextTile::Image(Box::new([[30, 75, 120]; 256]));
        let mut run = text();
        run.tiles.push(image.clone());
        let packet = text_packet(&run)?;
        let mut session = bench(packet.chunks(244).map(|_| vec![]));
        session.link.replies.back_mut().unwrap().extend([PNG, TEXT]);
        let invalid = NativeText {
            tiles: vec![image; 127],
            ..text()
        };
        assert!(session.send_text(&invalid).await.is_err());
        assert!(session.link.writes.is_empty());
        session.send_text(&run).await?;
        assert_eq!(session.link.writes.concat(), packet);
        assert!(session.link.queued.is_empty());
        Ok(())
    })
}

#[test]
fn native_text_restores_file_mode_for_opaque_black_idle() -> Result<()> {
    runtime()?.block_on(async {
        let mut session = bench([vec![TEXT], vec![LIVE], vec![PNG]]);
        session.send_text(&text()).await?;
        session.play_clip(&[frame(0)]).await?;
        let writes = &session.link.writes;
        assert_eq!(writes[0], text_packet(&text())?);
        assert_eq!(writes[1], [5, 0, 4, 1, 1]);
        assert_eq!(writes[2][14], LIVE_SLOT);
        let decoder = png::Decoder::new(std::io::Cursor::new(&writes[2][15..]));
        let mut reader = decoder.read_info()?;
        assert_eq!(reader.info().color_type, png::ColorType::Rgb);
        assert!(reader.info().trns.is_none());
        let mut pixels = vec![255; 64 * 16 * 3];
        reader.next_frame(&mut pixels)?;
        assert_eq!(pixels, vec![0; 64 * 16 * 3]);
        Ok(())
    })
}

fn bench(replies: impl IntoIterator<Item = Vec<Note>>) -> Session<Panel> {
    let mut session = panel(replies);
    session.link.step = Some(244);
    session
}

const CLOCK: PanelProgram = Clock {
    style: 1,
    hour24: true,
    date: true,
};
const REFRESH: Note = [5, 0, 1, 0x80, 0x83];
const BRIGHT: Note = [5, 0, 4, 0x80, 1];
const RESET: Note = [5, 0, 9, 0x80, 0];
const START: Note = [5, 0, 9, 0x80, 1];

#[test]
fn rejects_unsupported_families_and_ranges_before_writing() {
    runtime().unwrap().block_on(async {
        let mut session = panel([vec![]]);
        assert!(!session.supports_program(&CLOCK));
        assert!(session.native(Program(CLOCK)).await.is_err());
        assert!(session.native(Power(true)).await.is_err());
        let mut square = frame(3).0;
        square.width = 32;
        square.height = 32;
        let mut short = frame(3).0;
        short.pixels.pop();
        session.link.step = Some(20);
        for program in [
            Clock {
                style: 0,
                hour24: true,
                date: false,
            },
            Clock {
                style: 9,
                hour24: false,
                date: true,
            },
            Score { home: 100, away: 2 },
            Score { home: 0, away: 100 },
            Rhythm {
                style: 5,
                levels: [0; 11],
            },
            Rhythm {
                style: 2,
                levels: [16; 11],
            },
            RhythmFrame { style: 2, frame: 1 },
            RhythmFrame { style: 1, frame: 8 },
        ] {
            assert!(!session.supports_program(&program));
            assert!(session.native(Program(program)).await.is_err());
        }
        for request in [
            Brightness(101),
            Pixel {
                x: 64,
                y: 1,
                rgb: [0; 3],
            },
            Pixel {
                x: 1,
                y: 16,
                rgb: [0; 3],
            },
            Rgb(&square),
            Rgb(&short),
        ] {
            assert!(session.native(request).await.is_err());
        }
        assert!(session.link.writes.is_empty());
        assert!(session.supports_program(&CLOCK));
        session.native(Power(false)).await.unwrap();
        assert_eq!(session.link.writes, [[5, 0, 7, 1, 0]]);
    });
}

#[test]
fn rejected_experimental_face_can_be_followed_by_the_last_supported_face() {
    runtime().unwrap().block_on(async {
        let mut session = bench([
            vec![REFRESH],
            vec![[5, 0, 6, 1, 0]],
            vec![REFRESH],
            vec![[5, 0, 6, 1, 1]],
        ]);
        assert!(session.native(Request::ClockTrial(26)).await.is_err());
        assert!(
            session
                .native(Request::ClockTrial(9))
                .await
                .unwrap_err()
                .to_string()
                .contains("status 0")
        );
        session
            .native(Program(Clock {
                style: 8,
                hour24: true,
                date: false,
            }))
            .await
            .unwrap();
        assert_eq!(&session.link.writes[3][..7], &[11, 0, 6, 1, 8, 1, 0]);
    })
}

#[test]
fn clock_requires_same_family_and_accepts_optional_status_only_from_clock_mode() {
    runtime().unwrap().block_on(async {
        let mut session = bench([vec![REFRESH], vec![PNG, [6, 0, 6, 1, 2]]]);
        session.native(Program(CLOCK)).await.unwrap();
        assert_eq!(&session.link.writes[0][..4], &[8, 0, 1, 128]);
        assert_eq!(&session.link.writes[1][..7], &[11, 0, 6, 1, 1, 1, 1]);
        let mut wrong = bench([vec![[5, 0, 1, 0x80, 0x81]]]);
        wrong.link.queued.push_back(REFRESH);
        assert!(
            wrong
                .native(Program(CLOCK))
                .await
                .unwrap_err()
                .to_string()
                .contains("family")
        );
        assert_eq!(wrong.link.writes.len(), 1);
        let mut rejected = bench([vec![REFRESH], vec![BRIGHT, [5, 0, 6, 1, 2]]]);
        assert!(
            rejected
                .native(Program(CLOCK))
                .await
                .unwrap_err()
                .to_string()
                .contains("status 2")
        );
        assert!(rejected.play_slots(&[1]).await.is_err());
    });
}

#[test]
fn brightness_requires_fresh_status_and_does_not_stop_a_running_timer() {
    runtime().unwrap().block_on(async {
        let mut session = bench([
            vec![],
            vec![],
            vec![BRIGHT],
            vec![BRIGHT],
            vec![],
            vec![],
            vec![TEXT],
        ]);
        session.native(Program(Stopwatch)).await.unwrap();
        session.native(Brightness(0)).await.unwrap();
        session.native(Brightness(100)).await.unwrap();
        session.native(Power(true)).await.unwrap();
        session.send_text(&text()).await.unwrap();
        assert_eq!(
            session.link.writes[..6],
            [
                RESET,
                START,
                [5, 0, 4, 128, 0],
                [5, 0, 4, 128, 100],
                [5, 0, 7, 1, 1],
                RESET
            ]
        );
        assert_eq!(session.link.writes[6], text_packet(&text()).unwrap());

        let mut rejected = bench([vec![LIVE, [5, 0, 4, 128, 2]]]);
        rejected.link.queued.push_back(BRIGHT);
        assert!(
            rejected
                .native(Brightness(10))
                .await
                .unwrap_err()
                .to_string()
                .contains("status 2")
        );
        assert!(rejected.native(Brightness(40)).await.is_err());
        assert_eq!(rejected.link.writes.len(), 1);
        let mut missing = bench([vec![LIVE, [4, 0, 4, 128, 1]]]);
        assert!(
            missing
                .native(Brightness(10))
                .await
                .unwrap_err()
                .to_string()
                .contains("acknowledgement")
        );
    });
}

#[test]
fn direct_rhythm_return_skips_mode_reset_but_still_requires_ack() -> Result<()> {
    runtime()?.block_on(async {
        let mut session = bench([vec![], vec![PLAYING], vec![], vec![[5, 0, 8, 128, 2]]]);
        session.rhythm_return = RhythmReturn::Direct { delay_ms: 1900 };
        let bars = || Program(Rhythm { style: 1, levels: [1; 11] });
        session.native(bars()).await?;
        session.play_slots(&[3, 1]).await?;
        assert_eq!(session.link.writes[1], show_slots(&[3, 1])?);
        assert!(matches!(session.slot_clock, SlotClock::Starting { at } if at > std::time::Instant::now()));
        session.native(bars()).await?;
        assert!(session.play_slots(&[1]).await.is_err());
        assert!(session.mode == Mode::Failed);
        assert_eq!(session.link.writes.len(), 4);
        Ok(())
    })
}

#[test]
fn normal_rhythm_return_estimates_previous_loop_head() -> Result<()> {
    runtime()?.block_on(async {
        let mut session = bench([vec![], vec![PLAYING], vec![], vec![], vec![PLAYING]]);
        session.rhythm_return = RhythmReturn::FinishPrevious;
        session.play_slots(&[3, 1]).await?;
        session
            .native(Program(Rhythm {
                style: 1,
                levels: [1; 11],
            }))
            .await?;
        session.play_slots(&[1, 3]).await?;
        assert!(matches!(
            session.slot_clock,
            SlotClock::Finishing { slot: 3, .. }
        ));
        assert_eq!(session.link.writes[3], STORED);
        Ok(())
    })
}

#[test]
fn rhythm_returns_to_a_matching_slot_and_uses_temporary_memory_on_a_miss() -> Result<()> {
    runtime()?.block_on(async {
        let dir = std::env::temp_dir().join(format!("studio-mixed-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let mut bank = Memory::open(&dir, "fixture", 3)?;
        let known = encode(&[(frame(20).0, 5), (frame(20).0, 5)])?;
        bank.record(2, Some(Fingerprint::of(&known)))?;
        let mut session = bench([
            vec![],
            vec![],
            vec![PLAYING],
            vec![],
            vec![],
            vec![LIVE],
            vec![PNG],
        ]);
        session.memory = Some(bank);
        session
            .native(Program(Rhythm {
                style: 1,
                levels: [1; 11],
            }))
            .await?;
        assert_eq!(session.play_clip(&[frame(20)]).await?, Some(2));
        assert_eq!(session.link.writes[2], show_slots(&[2])?);
        session
            .native(Program(Rhythm {
                style: 0,
                levels: [4; 11],
            }))
            .await?;
        let miss = encode(&[frame(21)])?;
        let expected = file_windows(miss.kind, &miss.data, LIVE_SLOT)?;
        assert_eq!(session.play_clip(&[frame(21)]).await?, None);
        assert_eq!(session.link.writes[4], STORED);
        assert_eq!(session.link.writes[5], LIVE);
        assert_eq!(session.link.writes[6..], expected);
        drop(session);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    })
}

#[test]
fn rhythm_score_and_stopwatch_work_without_notifications_and_reselect_playlist() {
    runtime().unwrap().block_on(async {
        let mut session = bench([
            vec![],
            vec![PLAYING],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![PLAYING],
        ]);
        session.play_slots(&[4, 2]).await.unwrap();
        let levels = [0, 1, 15, 2, 14, 3, 10, 4, 9, 8, 7];
        for program in [
            Score { home: 99, away: 0 },
            Rhythm { style: 4, levels },
            RhythmFrame { style: 1, frame: 7 },
            Stopwatch,
        ] {
            session.native(Program(program)).await.unwrap();
        }
        session.native(Timer(StopwatchAction::Pause)).await.unwrap();
        session.native(Timer(StopwatchAction::Start)).await.unwrap();
        assert!(session.play_slots(&[]).await.is_err());
        session.play_slots(&[4, 2]).await.unwrap();
        assert_eq!(
            session.link.writes[2..],
            [
                vec![8, 0, 10, 128, 99, 0, 0, 0],
                vec![16, 0, 1, 2, 4, 0, 1, 15, 2, 14, 3, 10, 4, 9, 8, 7],
                vec![6, 0, 0, 2, 7, 1],
                RESET.to_vec(),
                START.to_vec(),
                vec![5, 0, 9, 128, 2],
                START.to_vec(),
                RESET.to_vec(),
                STORED.to_vec(),
                show_slots(&[4, 2]).unwrap()
            ]
        );
    });
}

#[test]
fn stopwatch_restarts_once_and_exits_before_next_file() {
    runtime().unwrap().block_on(async {
        let mut session = bench([
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![LIVE],
            vec![PNG],
        ]);
        session.native(Program(Stopwatch)).await.unwrap();
        session.native(Program(Stopwatch)).await.unwrap();
        assert!(session.upload(Kind::Png, &[], LIVE_SLOT).await.is_err());
        session
            .upload(Kind::Png, b"still", LIVE_SLOT)
            .await
            .unwrap();
        assert_eq!(
            session.link.writes[..6],
            [RESET, START, RESET, START, RESET, LIVE]
        );
        assert_eq!(
            session.link.writes[6],
            file_windows(Kind::Png, b"still", LIVE_SLOT).unwrap()[0]
        );
    });
}

#[test]
fn drawing_enters_only_once_then_leaves_for_text() {
    runtime().unwrap().block_on(async {
        let mut session = bench([vec![LIVE], vec![], vec![], vec![], vec![TEXT]]);
        for (x, y) in [(0, 0), (63, 15)] {
            session
                .native(Pixel {
                    x,
                    y,
                    rgb: [15, 24, 37],
                })
                .await
                .unwrap();
        }
        session.send_text(&text()).await.unwrap();
        assert_eq!(
            session.link.writes,
            [
                LIVE.to_vec(),
                vec![10, 0, 5, 1, 0, 15, 24, 37, 0, 0],
                vec![10, 0, 5, 1, 0, 15, 24, 37, 63, 15],
                STORED.to_vec(),
                text_packet(&text()).unwrap()
            ]
        );
    });
}

#[test]
fn raw_rgb_chunks_have_one_header_no_crc_and_row_major_pixels() {
    runtime().unwrap().block_on(async {
        let mut source = frame(0).0;
        source.pixels[63] = [1, 2, 3];
        source.pixels[64] = [4, 5, 6];
        source.pixels[1023] = [7, 8, 9];
        for chunk in [20, 244] {
            let count = 3081usize.div_ceil(chunk);
            let mut session = bench(vec![vec![]; count]);
            session.link.step = Some(chunk);
            session.native(Rgb(&source)).await.unwrap();
            assert!(session.link.writes.iter().all(|w| w.len() <= chunk));
            let bytes = session.link.writes.concat();
            assert_eq!(bytes.len(), 3081);
            assert_eq!(&bytes[..9], &[9, 12, 0, 0, 0, 0, 12, 0, 0]);
            assert_eq!(&bytes[9 + 63 * 3..][..6], &[1, 2, 3, 4, 5, 6]);
            assert_eq!(&bytes[3078..], &[7, 8, 9]);
        }
    });
}

#[test]
fn partial_rgb_or_failed_stop_requires_reconnect_before_playback() {
    runtime().unwrap().block_on(async {
        let mut session = bench([vec![]]);
        session.link.fail_at = Some(2);
        assert!(
            session
                .native(Rgb(&frame(0).0))
                .await
                .unwrap_err()
                .to_string()
                .contains("Write failed")
        );
        assert!(session.play_slots(&[1]).await.is_err());
        assert_eq!(session.link.writes.len(), 2);

        let mut session = bench([vec![], vec![]]);
        session.native(Program(Stopwatch)).await.unwrap();
        session.link.fail_at = Some(3);
        assert!(
            session
                .send_text(&text())
                .await
                .unwrap_err()
                .to_string()
                .contains("Write failed")
        );
        assert!(session.native(Program(CLOCK)).await.is_err());
        assert_eq!(session.link.writes, [RESET, START, RESET]);
    });
}
