use super::*;
use crate::act1025::encode_png;
use gif::{Decoder, DisposalMethod, Repeat};

#[test]
fn temporary_transition_interpolates_wire_colors_once_and_paces_live_writes() -> Result<()> {
    runtime()?.block_on(async {
        let mut session = panel([vec![LIVE], vec![PNG], vec![GIF], vec![GIF]]);
        session.link.step = Some(WINDOW);
        let mut a = frame(0).0;
        let mut b = a.clone();
        a.pixels[0] = [127, 0, 5];
        b.pixels[0] = [0, 102, 3];
        b.pixels[1023] = [0, 0, 90];
        session.send_frame(None, &a).await?;
        let first = session.last_live_start.unwrap();
        session.send_frame(Some(&a), &b).await?;
        let second = session.last_live_start.unwrap();
        session.send_frame(Some(&b), &a).await?;
        let third = session.last_live_start.unwrap();
        assert!(second - first >= Duration::from_millis(120));
        assert!(third - second >= Duration::from_millis(120));

        let writes = &session.link.writes;
        assert_eq!(writes.len(), 4);
        assert_eq!(writes[0], LIVE);
        assert_eq!(
            writes[1],
            file_windows(Kind::Png, &encode_png(&a, true)?, LIVE_SLOT)?[0]
        );
        let data = &writes[2][15..];
        assert_eq!(writes[2], file_windows(Kind::Gif, data, LIVE_SLOT)?[0]);
        assert_eq!(writes[3][14], LIVE_SLOT);
        assert!(session.saved.iter().all(Option::is_none));
        let mut gif = Decoder::new(data)?;
        assert_eq!(gif.repeat(), Repeat::Finite(0));
        let palette = gif.global_palette().unwrap().to_vec();
        assert_eq!(palette.len(), 16 * 3);
        for (start, end) in [([84, 34, 4], 30), ([42, 68, 3], 60), ([0, 102, 3], 90)] {
            let image = gif.read_next_frame()?.unwrap();
            assert_eq!(
                (image.left, image.top, image.width, image.height),
                (0, 0, 64, 16)
            );
            assert_eq!(image.delay, 4);
            assert_eq!(image.dispose, DisposalMethod::Keep);
            assert_eq!(image.transparent, None);
            assert!(image.palette.is_none());
            assert_eq!(image.buffer.len(), 1024);
            let color = |index: u8| {
                let offset = usize::from(index) * 3;
                &palette[offset..offset + 3]
            };
            assert_eq!(color(image.buffer[0]), start);
            assert_eq!(color(image.buffer[1023]), [0, 0, end]);
            assert!(
                image.buffer[1..1023]
                    .iter()
                    .all(|&index| color(index) == [0; 3])
            );
        }
        assert!(gif.read_next_frame()?.is_none());
        Ok(())
    })
}

#[test]
fn gradient_transition_quantizes_all_steps_with_one_compact_palette() -> Result<()> {
    runtime()?.block_on(async {
        let mut session = panel([vec![LIVE], vec![GIF]]);
        session.link.step = Some(WINDOW);
        let previous = frame(0).0;
        let mut current = previous.clone();
        for (i, pixel) in current.pixels.iter_mut().enumerate() {
            *pixel = [i as u8; 3];
        }
        session.send_frame(Some(&previous), &current).await?;
        let data = &session.link.writes[1][15..];
        let mut options = gif::DecodeOptions::new();
        options.skip_frame_decoding(true);
        let mut compressed = options.read_info(data)?;
        while let Some(image) = compressed.read_next_frame()? {
            assert!((2..=4).contains(&image.buffer[0]));
        }
        let mut gif = Decoder::new(data)?;
        let palette = gif.global_palette().unwrap().to_vec();
        assert_eq!(palette.len(), 16 * 3);
        for step in 1..=3 {
            let image = gif.read_next_frame()?.unwrap();
            assert!(image.palette.is_none());
            for (i, &index) in image.buffer.iter().enumerate() {
                let value = palette[usize::from(index) * 3];
                assert!(usize::from(value).abs_diff((i % 256) * step / 3) <= 16);
                if i % 256 == 0 {
                    assert_eq!(value, 0);
                }
            }
        }
        Ok(())
    })
}

#[test]
fn unsupported_link_or_incompatible_previous_frame_uses_normal_png() -> Result<()> {
    runtime()?.block_on(async {
        let mut session = panel([vec![LIVE], vec![PNG], vec![PNG], vec![PNG], vec![PNG]]);
        session.rgb_png = true;
        let mut current = frame(30).0;
        current.pixels[0][1] = 100;
        current.pixels[1][2] = 110;
        let mut previous = frame(0).0;
        session.send_frame(Some(&previous), &current).await?;
        session.link.step = Some(WINDOW);
        previous.panel_id = "B".into();
        session.send_frame(Some(&previous), &current).await?;
        previous.panel_id = current.panel_id.clone();
        previous.pixels.pop();
        session.send_frame(Some(&previous), &current).await?;
        let expected = file_windows(Kind::Png, &encode_png(&current, false)?, LIVE_SLOT)?;
        assert!(
            session.link.writes[1..]
                .iter()
                .all(|write| *write == expected[0])
        );
        current.width = 32;
        current.height = 32;
        session.send_frame(Some(&current), &current).await?;
        assert_eq!(
            session.link.writes[4],
            file_windows(Kind::Png, &encode_png(&current, false)?, LIVE_SLOT)?[0]
        );
        current.pixels.clear();
        assert!(session.send_frame(Some(&previous), &current).await.is_err());
        assert_eq!(session.link.writes.len(), 5);
        Ok(())
    })
}

#[test]
fn rejected_gif_cannot_trigger_png_retry_or_further_writes() -> Result<()> {
    runtime()?.block_on(async {
        let mut session = panel([vec![LIVE], vec![PNG, [5, 0, 3, 0, 2]]]);
        session.link.step = Some(WINDOW);
        let current = frame(50).0;
        let err = session
            .send_frame(Some(&frame(0).0), &current)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("status 2"));
        let retry = session
            .send_frame(Some(&current), &current)
            .await
            .unwrap_err();
        assert!(retry.to_string().contains("Reconnect"));
        assert!(session.send_frame(None, &current).await.is_err());
        assert_eq!(session.link.writes.len(), 2);
        assert_eq!(session.link.writes[1][2], Kind::Gif as u8);
        Ok(())
    })
}
