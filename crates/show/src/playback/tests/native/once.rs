use super::*;

struct Sequence;
impl Source for Sequence {
    fn holds_last_frame(&self) -> bool {
        true
    }
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        pixels.fill([if ms < 150 { 40 } else { 80 }, 0, 0, 255]);
    }
}

struct PanelLog(mpsc::Sender<(&'static str, u64)>, bool);

impl Output for PanelLog {
    fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
        self.0
            .send(("frame", u64::from(frame.pixels[0][0])))
            .unwrap();
        Ok(())
    }
}

impl ClipOutput for PanelLog {
    fn fits_once(&self, _: &[(WireFrame, u16)]) -> bool {
        self.1
    }
    fn play_once(&mut self, frames: &[(WireFrame, u16)]) -> Result<(), String> {
        assert_eq!(frames.len(), 2);
        self.0
            .send((
                "once",
                frames.iter().map(|(_, dt)| u64::from(*dt) * 10).sum(),
            ))
            .unwrap();
        Ok(())
    }
    fn send_clip(&mut self, _: &[(WireFrame, u16)]) -> Result<(), String> {
        self.0.send(("loop", 0)).unwrap();
        Ok(())
    }
}

#[test]
fn card_sequence_plays_once_on_timeline_and_during_interrupts_with_live_fallback() -> Result<()> {
    // The live renderer samples wall time. Leave the second card visible across scheduler stalls.
    const CUE_MS: u64 = 2_400;
    const EVENT_MS: u64 = 1_500;

    for supported in [true, false] {
        let mut sources = registry();
        sources.add(Descriptor {
            id: "cards",
            title: "Cards",
            defaults: json!({}),
            fields: vec![],
            prepare: |_, _| Ok(Box::new(Sequence)),
        })?;
        let player = Playback::new(Arc::new(sources));
        let (tx, rx) = mpsc::channel();
        let receive = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let mut doc = project(&[80, 100], CUE_MS);
        let id = doc.sequence()?.items()[0].scene_id.clone();
        let scene = doc.scenes.get_mut(&id).unwrap();
        scene.layers = vec![Layer::new("cards", json!({}))];
        let event = Interrupt {
            scene: scene.clone(),
            duration_ms: EVENT_MS,
            slot: None,
        };
        player.play_clips(doc, Box::new(PanelLog(tx, supported)))?;
        assert_eq!(
            receive(),
            if supported {
                ("once", CUE_MS)
            } else {
                ("frame", 20)
            }
        );
        if !supported {
            assert_eq!(receive(), ("frame", 40));
        }
        player.next();
        assert_eq!(receive(), ("loop", 0));
        wait(&player, |s| s.elapsed_ms > 0 && s.scene == "Color 100");
        assert!(player.interrupt(event));
        assert_eq!(
            receive(),
            if supported {
                ("once", EVENT_MS)
            } else {
                ("frame", 20)
            }
        );
        let status = wait(&player, |s| s.event.is_some());
        assert_eq!(status.event_duration_ms, EVENT_MS);
        if !supported {
            assert_eq!(receive(), ("frame", 40));
        }
        assert_eq!(receive(), ("loop", 0));
        player.stop();
        assert_eq!(receive(), ("frame", 0));
    }
    Ok(())
}
