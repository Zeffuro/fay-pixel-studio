use super::*;
use image::{Delay, DynamicImage, Frame, ImageFormat, Rgba, RgbaImage, codecs::gif::GifEncoder};
use std::{io::Cursor, sync::mpsc, thread, time::Instant};

#[test]
fn explicit_ids_precede_channel_and_global_codes() {
    let (jobs, work) = mpsc::sync_channel(10);
    let mut emotes = Emotes::default();
    for source in Source::catalogs("42") {
        assert!(
            emotes
                .catalogs
                .get(source, &jobs, |source| {
                    let asset = match source {
                        Source::Franker(Some(42)) => Asset::Franker(3, false),
                        Source::Better(None) => Asset::Better("global".into()),
                        _ => return Some(Catalog::new()),
                    };
                    Some(Catalog::from([("Wave".into(), asset)]))
                })
                .is_pending()
        );
    }
    for asset in [
        Asset::twitch("25").unwrap(),
        Asset::Franker(3, false),
        Asset::Better("global".into()),
    ] {
        assert!(
            emotes
                .images
                .get(asset, &jobs, |asset| {
                    let id = match asset {
                        Asset::Twitch(_) => 1,
                        Asset::Franker(..) => 2,
                        _ => 3,
                    };
                    Some(Icon {
                        frames: vec![(100, vec![id; 1024])],
                    })
                })
                .is_pending()
        );
    }
    for job in work.try_iter() {
        job();
    }
    let pixel = |lookup| {
        let Lookup::Ready(icon) = lookup else {
            panic!("expected cached image")
        };
        icon.frames[0].1[0]
    };
    assert_eq!(pixel(emotes.lookup("42", "Wave", Some("25"), false)), 1);
    assert_eq!(pixel(emotes.lookup("42", "Wave", Some("25"), true)), 1);
    assert_eq!(pixel(emotes.lookup("42", "Wave", None, true)), 2);
    assert_eq!(pixel(emotes.lookup("", "Wave", None, true)), 3);
    assert!(matches!(
        emotes.lookup("42", "Wave", None, false),
        Lookup::Missing
    ));
    assert!(matches!(
        emotes.lookup("42", "wave", None, true),
        Lookup::Missing
    ));
}

#[test]
fn global_matches_wait_for_channel_catalogs_but_channel_matches_do_not_wait_for_globals() {
    let (jobs, work) = mpsc::sync_channel(10);
    let mut emotes = Emotes::default();
    let mut channel = Vec::new();
    let mut globals = Vec::new();
    for source in Source::catalogs("42") {
        assert!(
            emotes
                .catalogs
                .get(source, &jobs, |source| {
                    let asset = match source {
                        Source::Better(Some(_)) => Asset::Better("room".into()),
                        Source::Better(None) => Asset::Better("global".into()),
                        _ => return Some(Catalog::new()),
                    };
                    Some(Catalog::from([("Wave".into(), asset)]))
                })
                .is_pending()
        );
        match source {
            Source::Better(None) => work.try_recv().unwrap()(),
            Source::Seven(None) | Source::Franker(None) => globals.push(work.try_recv().unwrap()),
            _ => channel.push(work.try_recv().unwrap()),
        }
    }
    for id in ["room", "global"] {
        assert!(
            emotes
                .images
                .get(Asset::Better(id.into()), &jobs, |_| {
                    Some(Icon {
                        frames: vec![(100, vec![1; 1024])],
                    })
                })
                .is_pending()
        );
        work.try_recv().unwrap()();
    }
    assert!(matches!(
        emotes.lookup("42", "Wave", None, true),
        Lookup::Pending
    ));
    for job in channel {
        job();
    }
    assert!(matches!(
        emotes.lookup("42", "Wave", None, true),
        Lookup::Ready(_)
    ));
}

#[test]
fn only_numeric_room_ids_and_safe_twitch_ids_can_form_urls() {
    for id in [
        "",
        "0",
        "x",
        "42/../",
        "?foo",
        "a#b",
        "+42",
        "emotesv2_../",
        "emotesv2_",
    ] {
        assert_eq!(Source::catalogs(id).count(), 3);
        assert!(Asset::twitch(id).is_none());
    }
    assert_eq!(Source::catalogs("42").count(), 6);
    assert_eq!(
        Asset::twitch("emotesv2_a9B").unwrap().url(),
        "https://static-cdn.jtvnw.net/emoticons/v2/emotesv2_a9B/default/dark/1.0"
    );
}

#[test]
fn bttv_shared_codes_and_seventv_aliases_ignore_arbitrary_hosts() {
    let channel = Source::Better(Some(42))
        .parse(
            br#"{
        "channelEmotes":[{"id":"abc","code":"Hi"}],
        "sharedEmotes":[{"id":"xyz","code":"Hi"},{"id":"x8","code":"Yo"},{"id":"../foo","code":"Bad"}]
    }"#,
        )
        .unwrap();
    assert_eq!(channel.len(), 2);
    assert_eq!(
        channel["Hi"].url(),
        "https://cdn.betterttv.net/emote/abc/1x"
    );
    assert_eq!(channel["Yo"], Asset::Better("x8".into()));
    let global = Source::Better(None)
        .parse(br#"[{"id":"foo","code":":tf:"}]"#)
        .unwrap();
    assert_eq!(global[":tf:"], Asset::Better("foo".into()));
    let seven = Source::Seven(Some(42))
        .parse(
            br#"{"emote_set":{"emotes":[
        {"id":"a7","name":"Alias","data":{"name":"original","host":{"url":"https://other.invalid"}}},
        {"id":"%2f","name":"Bad"}
    ]}}"#,
        )
        .unwrap();
    assert_eq!(seven.len(), 1);
    assert_eq!(seven["Alias"].url(), "https://cdn.7tv.app/emote/a7/1x.webp");
    assert!(
        Source::Seven(None)
            .parse(br#"{"emotes":[]}"#)
            .unwrap()
            .is_empty()
    );
    assert!(
        Source::Seven(Some(42))
            .parse(br#"{"emote_set":null}"#)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn absent_channels_are_empty_but_redirects_failures_and_oversized_bodies_are_rejected() {
    let response = |status| {
        ureq::http::Response::builder()
            .status(status)
            .body(ureq::Body::builder().data("[]"))
            .unwrap()
    };
    for channel in Source::catalogs("42").take(3) {
        assert!(channel.response(response(404)).unwrap().is_empty());
        assert!(channel.response(response(429)).is_none());
    }
    for global in Source::catalogs("") {
        assert!(global.response(response(404)).is_none());
    }
    assert!(download(response(302), 10).is_none());
    assert!(download(response(200), 1).is_none());
    assert_eq!(download(response(200), 2).unwrap(), b"[]");
}

#[test]
fn franker_uses_only_default_or_room_sets() {
    let data = br#"{"default_sets":[11,12],"room":{"set":42},"sets":{
        "11":{"emoticons":[{"id":1,"name":"One"}]},
        "12":{"emoticons":[{"id":2,"name":"Two"}]},
        "42":{"emoticons":[{"id":3,"name":"Dance","animated":{"1":"https://other.invalid"}}]},
        "50":{"emoticons":[{"id":4,"name":"Excluded"}]}
    }}"#;
    let global = Source::Franker(None).parse(data).unwrap();
    assert_eq!(global.len(), 2);
    assert_eq!(
        global["One"].url(),
        "https://cdn.frankerfacez.com/emote/1/1"
    );
    assert!(global.contains_key("Two"));
    let room = Source::Franker(Some(42)).parse(data).unwrap();
    assert_eq!(room.len(), 1);
    assert_eq!(
        room["Dance"].url(),
        "https://cdn.frankerfacez.com/emote/3/animated/1"
    );
}

fn still(width: u32, format: ImageFormat) -> Vec<u8> {
    let mut data = Cursor::new(Vec::new());
    let image = RgbaImage::from_pixel(width, 10, Rgba([255, 0, 0, 128]));
    DynamicImage::ImageRgba8(image)
        .write_to(&mut data, format)
        .unwrap();
    data.into_inner()
}

#[test]
fn static_formats_pad_and_preserve_transparency() {
    for format in [ImageFormat::Png, ImageFormat::WebP] {
        let icon = decode::icon(&still(20, format)).unwrap();
        assert_eq!(icon.frames.len(), 1);
        let rgba = &icon.frames[0].1;
        assert_eq!(rgba.len(), 1024);
        assert!(rgba[..256].iter().chain(&rgba[768..]).all(|c| *c == 0));
        assert_eq!(rgba[256..768], [255, 0, 0, 128].repeat(128));
        assert!(decode::icon(&still(257, format)).is_none());
    }
    let mut oversized = still(20, ImageFormat::Png);
    oversized.resize(decode::MAX_BYTES as usize + 1, 0);
    assert!(decode::icon(&oversized).is_none());
    assert!(decode::icon(b"GIF89a").is_none());
}

#[test]
fn animation_keeps_timing_and_bounds_frame_count() {
    let mut data = Vec::new();
    GifEncoder::new(&mut data)
        .encode_frames((0..121).map(|i| {
            let pixels = RgbaImage::from_pixel(1, 1, Rgba([i, 0, 0, 255]));
            Frame::from_parts(
                pixels,
                0,
                0,
                Delay::from_numer_denom_ms(20 + 10 * u32::from(i), 1),
            )
        }))
        .unwrap();
    let icon = decode::icon(&data).unwrap();
    assert_eq!(icon.frames.len(), 120);
    assert_eq!(icon.frames[0].0, 20);
    assert_eq!(icon.frames[1], (30, [1, 0, 0, 255].repeat(256)));
}

#[test]
#[ignore = "reads public emote catalogs and CDN images over HTTPS"]
fn public_emotes() {
    let channel = std::env::var("FAY_TEST_TWITCH_CHANNEL_ID").unwrap();
    assert_eq!(Source::catalogs(&channel).count(), 6);
    let mut emotes = Emotes::default();
    let deadline = Instant::now() + Duration::from_secs(30);
    while matches!(emotes.lookup(&channel, "", None, true), Lookup::Pending) {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(50));
    }
    for source in Source::catalogs(&channel) {
        let Poll::Ready(Some(set)) = emotes.catalogs.get(source, &CATALOGS, Source::load) else {
            panic!("catalog unavailable for {source:?}");
        };
        println!("{source:?} catalog size {}", set.len());
    }
    for asset in [
        Asset::twitch("25").unwrap(),
        Asset::Better("566ca38765dbbdab32ec0560".into()),
        Asset::Seven("01FHPDFPMG000DWASEV07BSCYM".into()),
        Asset::Franker(720707, true),
    ] {
        loop {
            match emotes.image(asset.clone()) {
                Lookup::Ready(icon) => {
                    println!("{asset:?} {} frames", icon.frames.len());
                    assert!(icon.frames.iter().all(|(_, pixels)| pixels.len() == 1024));
                    if !matches!(asset, Asset::Twitch(_)) {
                        assert!(icon.frames.len() > 1);
                    }
                    break;
                }
                Lookup::Pending if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(50))
                }
                _ => panic!("missing {asset:?}"),
            }
        }
    }
}
