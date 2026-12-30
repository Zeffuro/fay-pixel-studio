use super::*;
use gif::{Decoder, Repeat};

fn animation() -> Vec<(WireFrame, u16)> {
    let mut frames = vec![frame(0); 24];
    let mut seed = 0u32;
    for (i, (image, delay)) in frames.iter_mut().enumerate() {
        *delay += i as u16;
        for pixel in &mut image.pixels {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            pixel[0] = (seed >> 24) as u8;
        }
    }
    frames
}

#[test]
fn repeated_slot_files_have_new_checksums_but_identical_playback() -> Result<()> {
    let frames = animation();
    let original = encode(&frames)?;
    assert!(original.data.len() > WINDOW);
    let mut checksums = vec![crc32fast::hash(&original.data)];
    for stamp in [0, 0x12345678, u32::MAX] {
        let (clip, wire) = prepare_slot(2, &frames, Some(stamp))?;
        let wire = wire.unwrap();
        assert_eq!(clip.data, original.data);
        assert_eq!(wire.len(), original.data.len());
        let crc = crc32fast::hash(&wire);
        assert!(!checksums.contains(&crc));
        checksums.push(crc);
        let mut gif = Decoder::new(wire.as_slice())?;
        assert_eq!(gif.repeat(), Repeat::Infinite);
        let palette = gif.global_palette().unwrap().to_vec();
        for (frame, delay) in &frames {
            let f = gif.read_next_frame()?.unwrap();
            assert_eq!(f.delay, *delay);
            assert!(f.transparent.is_none());
            assert_eq!(f.buffer.len(), frame.pixels.len());
            for (&index, pixel) in f.buffer.iter().zip(&frame.pixels) {
                let start = usize::from(index) * 3;
                assert_eq!(&palette[start..start + 3], pixel);
            }
        }
        assert!(gif.read_next_frame()?.is_none());
    }
    assert!(prepare_slot(2, &frames, None)?.1.is_none());
    for short in [&frames[..1], &frames[..2]] {
        assert!(prepare_slot(2, short, Some(123))?.1.is_none());
    }
    Ok(())
}

#[test]
fn saved_upload_sends_all_windows_and_reuses_the_original_cache_key() -> Result<()> {
    runtime()?.block_on(async {
        let frames = animation();
        let original = encode(&frames)?;
        let count = original.data.len().div_ceil(WINDOW);
        let mut replies = vec![vec![LIVE]];
        replies.extend(vec![vec![[5, 0, 3, 0, 1]]; count - 1]);
        replies.push(vec![GIF]);
        let mut session = panel(replies);
        session.link.distinct = true;
        session.store_clip(2, &frames).await?;
        session.store_clip(2, &frames).await?;
        assert_eq!(session.link.writes.len(), count + 1);
        assert_eq!(session.saved[1].as_ref().unwrap().data, original.data);
        let payload = session.link.writes[1..]
            .iter()
            .flat_map(|w| &w[15..])
            .copied()
            .collect::<Vec<_>>();
        assert_ne!(payload, original.data);
        assert_eq!(
            &session.link.writes[1..],
            file_windows(Kind::Gif, &payload, 2)?
        );
        Ok(())
    })
}
