use super::*;
use crate::tests::frame;
use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

fn local(text: &str) -> DateTime<Local> {
    Local
        .from_local_datetime(&parse(text).unwrap())
        .earliest()
        .unwrap()
}

fn settings() -> Value {
    json!({
        "target": "2027-01-01 00:00:00",
        "yearly": true,
        "message": "GO {year}",
        "color": [11, 222, 44],
        "font": "tiny",
        "_preview_now_ms": local("2026-12-31 23:59:49").timestamp_millis(),
    })
}

#[test]
fn countdown_switches_exactly_on_local_midnight_with_a_large_final_ten() -> Result<()> {
    let mut registry = Registry::default();
    crate::register(&mut registry)?;
    assert!(registry.is_live("countdown"));
    let cfg = settings();
    for size in [(64, 16), (32, 32)] {
        let source = registry.prepare("countdown", &cfg, size)?;
        assert!(source.requires_live_input() && source.animated() && !source.always_opaque());
        assert_eq!(source.loop_duration_ms(), None);
        assert!(source.retained_bytes() >= 4096);
        let render = |ms| frame(&*source, size, ms);
        let expected = |text: &str| {
            let mut pixels = vec![[0; 4]; 1024];
            ClockFont::new(&cfg).fit(text, size, false).center(
                &mut pixels,
                size.0,
                (0, 0, size.0, size.1),
                [11, 222, 44],
            );
            pixels
        };
        let before = expected(if size.0 == 64 { "00:00:11" } else { "00:11" });
        assert_eq!(render(999), before);
        let mut unique = std::collections::HashSet::new();
        for left in 1..=10 {
            let ms = 11000 - left * 1000;
            let pixels = render(ms);
            assert_eq!(pixels, expected(&left.to_string()));
            assert_eq!(render(ms + 999), pixels);
            assert!(pixels.contains(&[0; 4]) && pixels.contains(&[11, 222, 44, 255]));
            assert!(unique.insert(pixels));
        }
        let height = |ms| {
            render(ms)
                .chunks(size.0 as usize)
                .filter(|row| row.iter().any(|pixel| pixel[3] != 0))
                .count()
        };
        assert!(height(10000) > height(0));
        assert_eq!(render(11000), expected("GO 2027"));
        assert_eq!(render(310999), render(11000));
        assert_ne!(render(311000), render(11000));
        assert_eq!(render(0), before);
    }
    Ok(())
}

#[test]
fn countdown_one_shot_holds_after_zero_and_accepts_transparent_empty_message() -> Result<()> {
    let mut cfg = settings();
    cfg["yearly"] = false.into();
    cfg["final_ten"] = false.into();
    cfg["transparent"] = false.into();
    let size = (64, 16);
    let source = prepare(&cfg, size)?;
    assert!(source.always_opaque());
    let last = frame(&*source, size, 10000);
    assert!(last.contains(&[0, 0, 0, 255]));
    assert!(last.iter().all(|pixel| pixel[3] == 255));
    let mut digits = cfg.clone();
    digits["final_ten"] = true.into();
    assert_ne!(last, frame(&*prepare(&digits, size)?, size, 10000));
    let done = frame(&*source, size, 11000);
    assert_ne!(done, last);
    assert_eq!(done, frame(&*source, size, 366 * 86400 * 1000));
    cfg["transparent"] = true.into();
    cfg["message"] = "".into();
    assert_eq!(frame(&*prepare(&cfg, size)?, size, 11000), [[0; 4]; 1024]);
    Ok(())
}

#[test]
fn countdown_yearly_skips_missing_leap_days_and_carries_message_into_january() {
    let mut schedule = Schedule {
        target: parse("2024-02-29 12:00:00").unwrap(),
        yearly: true,
        hold: 60,
    };
    let remaining = |date| schedule.remaining(local(date)).unwrap();
    assert_eq!(remaining("2096-02-29 12:00:59").total, 0);
    assert_eq!(remaining("2096-02-29 12:01:00").year, 2104);
    assert_eq!(remaining("2104-02-29 11:59:59").total, 1);
    schedule.target = parse("2021-12-31 23:59:50").unwrap();
    let result = schedule.remaining(local("2027-01-01 00:00:49")).unwrap();
    assert_eq!(
        result,
        Remaining {
            year: 2026,
            total: 0
        }
    );
    assert_eq!(
        result.lines((32, 32), true, "HAPPY NEW YEAR {year}"),
        ["HAPPY", "NEW YEAR", "2026"]
    );
    assert_eq!(
        schedule
            .remaining(local("2027-01-01 00:00:50"))
            .unwrap()
            .year,
        2027
    );
}

#[test]
fn countdown_variables_use_one_instant_for_new_year_and_custom_local_dates() -> Result<()> {
    let mut registry = Registry::default();
    let tick = Arc::new(AtomicI64::new(local("2026-12-30 20:55:55").timestamp()));
    let clock = tick.clone();
    register_variables(&mut registry, move || {
        Local
            .timestamp_opt(clock.fetch_add(1, Ordering::SeqCst), 0)
            .unwrap()
    })?;
    let template = registry.variables.compile(concat!(
        "{countdown.until} {countdown.days} {countdown.hours} {countdown.minutes} ",
        "{countdown.seconds} {countdown.total_seconds} {countdown.year} ",
        "{countdown.until:2026-12-30 20:56:04} {countdown.until:invalid}"
    ));
    assert_eq!(
        template.render(100),
        "1D 03:04:05 1 03 04 05 97445 2027 00:09 -"
    );
    tick.store(local("2026-12-31 23:59:59").timestamp(), Ordering::SeqCst);
    assert_eq!(template.render(100), "00:01 0 00 00 01 1 2027 00:00 -");
    assert_eq!(template.render(100), "00:00 0 00 00 00 0 2027 00:00 -");
    Ok(())
}

#[test]
fn countdown_rejects_malformed_local_dates_and_invalid_preview_clocks() {
    for invalid in [
        "",
        "2027-02-29 00:00:00",
        "2027-01-01",
        "2026-12-31 23:59:60",
        "2027-01-01 24:00:00",
        "2027-01-01 01:00:00Z",
    ] {
        assert!(
            prepare(&json!({"target":invalid}), (32, 32)).is_err(),
            "{invalid}"
        );
    }
    let mut cfg = settings();
    assert!(prepare(&cfg, (0, 10)).is_err());
    for invalid in [json!("now"), json!(i64::MAX)] {
        cfg["_preview_now_ms"] = invalid;
        assert!(prepare(&cfg, (64, 16)).is_err());
    }
}

#[test]
fn countdown_layout_preserves_days_and_subday_precision_across_fonts() -> Result<()> {
    let remaining = Remaining {
        year: 2027,
        total: 97445,
    };
    assert_eq!(remaining.lines((64, 16), true, ""), ["1D 03:04:05"]);
    assert_eq!(remaining.lines((32, 32), true, ""), ["1D", "03H", "04:05"]);
    let mut cfg = settings();
    cfg["_preview_now_ms"] = local("2026-12-30 20:55:55").timestamp_millis().into();
    for size in [(64, 16), (32, 32), (16, 64)] {
        let mut faces = std::collections::HashSet::new();
        for &(name, _) in &crate::CLOCK_FONTS[1..] {
            cfg["font"] = name.into();
            let source = prepare(&cfg, size)?;
            let pixels = frame(&*source, size, 0);
            assert!(pixels.contains(&[0; 4]));
            assert!(pixels.iter().any(|p| p[3] > 0));
            assert_ne!(pixels, frame(&*source, size, 1000));
            assert!(faces.insert(pixels), "duplicate face {name} on {size:?}");
        }
    }
    Ok(())
}
