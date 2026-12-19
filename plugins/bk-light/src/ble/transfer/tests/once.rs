use super::*;
use crate::animation::encode_once;
use gif::{Decoder, DisposalMethod, Repeat};

#[test]
fn four_cards_share_one_volatile_file_and_hold_the_final_image() -> Result<()> {
    runtime()?.block_on(async {
        for size in [(64, 16), (32, 32)] {
            let mut session = panel([vec![LIVE], vec![GIF]]);
            let frames: Vec<_> = (1..=4)
                .map(|id| {
                    let (mut f, _) = frame(0);
                    (f.width, f.height) = size;
                    f.pixels[usize::from(id)] = [id, 100, 255];
                    (f, 200)
                })
                .collect();
            session.play_once(&frames).await?;
            assert_eq!(session.link.writes.len(), 2);
            let file = &session.link.writes[1];
            let data = &file[15..];
            assert_eq!(file, &file_windows(Kind::Gif, data, LIVE_SLOT)?[0]);
            assert!(data.len() < 3000);
            let mut gif = Decoder::new(data)?;
            assert_eq!(gif.repeat(), Repeat::Finite(0));
            let palette = gif.global_palette().unwrap().to_vec();
            for (expected, delay) in frames.iter().zip([200, 200, 200, 350]) {
                let f = gif.read_next_frame()?.unwrap();
                assert_eq!((u32::from(f.width), u32::from(f.height)), size);
                assert_eq!(f.delay, delay);
                assert_eq!(f.dispose, DisposalMethod::Keep);
                assert!(f.transparent.is_none() && f.palette.is_none());
                for (&index, rgb) in f.buffer.iter().zip(&expected.0.pixels) {
                    let i = usize::from(index) * 3;
                    assert_eq!(&palette[i..i + 3], rgb);
                }
            }
            assert!(gif.read_next_frame()?.is_none());
            assert!(session.saved.iter().all(Option::is_none));
            assert_eq!(
                Decoder::new(encode(&frames)?.data.as_slice())?.repeat(),
                Repeat::Infinite
            );
        }
        Ok(())
    })
}

#[test]
fn portraits_share_one_palette_with_black_and_do_not_change_slot_encoding() -> Result<()> {
    let (mut first, dt) = frame(0);
    for (i, p) in first.pixels[..768].iter_mut().enumerate() {
        *p = [i as u8, (i / 3) as u8, 200];
    }
    let frames = [(first, dt), frame(255)];
    assert!(encode(&frames).is_err());
    let upload = encode_once(&frames)?;
    let mut gif = Decoder::new(upload.data.as_slice())?;
    let colors = gif.global_palette().unwrap().to_vec();
    assert_eq!(colors.len(), 32 * 3);
    let f = gif.read_next_frame()?.unwrap();
    let black = usize::from(f.buffer[1023]) * 3;
    assert_eq!(&colors[black..black + 3], &[0; 3]);
    assert!(
        f.buffer[..768]
            .iter()
            .all(|i| colors[usize::from(*i) * 3 + 2] > 150)
    );
    assert_eq!(gif.read_next_frame()?.unwrap().delay, dt + 150);
    Ok(())
}

#[test]
fn bad_card_data_never_starts_an_upload() -> Result<()> {
    runtime()?.block_on(async {
        let mut session = panel([]);
        let mut second = frame(2);
        second.1 = u16::MAX;
        assert!(session.play_once(&[frame(1), second]).await.is_err());
        assert!(session.play_once(&[frame(1)]).await.is_err());
        assert!(session.link.writes.is_empty());
        Ok(())
    })
}
