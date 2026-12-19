use super::{Text, descriptor, file::WatchedFile};
use anyhow::Result;
#[cfg(test)]
use chrono::Datelike;
use chrono::{DateTime, FixedOffset, Local, Timelike};
use pixel_core::{Registry, Source, Template, Variables};
use serde_json::Value;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

pub(crate) const DEFAULT_PATTERN: &str = "%a %H:%M";

fn formatted_time(now: DateTime<FixedOffset>, pattern: &str) -> String {
    let (language, pattern) = pattern
        .split_once(':')
        .and_then(|(code, pattern)| super::calendar::language(code).map(|id| (id, pattern)))
        .unwrap_or(("en", pattern));
    super::clock_pattern(now, pattern, language)
}

fn clock_fields(now: DateTime<FixedOffset>) -> [String; 11] {
    let time = |h24, seconds| {
        crate::effects::time_text(now.hour(), now.minute(), now.second(), h24, seconds, false)
    };
    [
        time(true, false),
        time(true, true),
        format!("{} {}", time(false, false), now.format("%p")),
        formatted_time(now, "%d-%m-%Y"),
        formatted_time(now, "%Y-%m-%d"),
        formatted_time(now, "%A"),
        formatted_time(now, "%a"),
        formatted_time(now, "%B"),
        formatted_time(now, "%b"),
        formatted_time(now, "%V"),
        formatted_time(now, DEFAULT_PATTERN),
    ]
}

pub(crate) fn register(registry: &mut Registry) -> Result<()> {
    registry.variables.register_formatted(
        "clock",
        [
            ("time", "var-time"),
            ("seconds", "var-seconds"),
            ("time12", "var-time12"),
            ("date", "var-date"),
            ("iso", "var-iso"),
            ("weekday", "var-weekday"),
            ("weekday_short", "var-weekday-short"),
            ("month", "var-month"),
            ("month_short", "var-month-short"),
            ("week", "var-week"),
            ("format", "var-format"),
        ],
        "format",
        || {
            let now = Local::now().fixed_offset();
            Some((clock_fields(now), move |pattern: &str| {
                formatted_time(now, pattern)
            }))
        },
    )?;
    registry.bind_dynamic(
        descriptor(),
        |s| matches!(s["input"].as_str(), Some("template" | "file")),
        prepare,
    )
}

#[test]
fn clock_format_prefixes_select_full_and_short_calendar_names() -> Result<()> {
    let now = DateTime::parse_from_rfc3339("2026-03-04T13:02:00+01:00")?;
    for (code, expected) in [
        ("en", "Wednesday Wed March Mar"),
        ("nl", "woensdag wo maart mrt"),
        ("de", "Mittwoch Mi März Mär"),
        ("es", "miércoles mié marzo mar"),
        ("fr", "mercredi mer mars mar"),
        ("it", "mercoledì mer marzo mar"),
        ("pl", "środa śr marzec mar"),
        ("pt-BR", "quarta-feira qua março mar"),
    ] {
        let pattern = format!("{code}:%A %a %B %b %H:%M %%a");
        assert_eq!(
            formatted_time(now, &pattern),
            format!("{expected} 13:02 %a")
        );
    }
    assert_eq!(formatted_time(now, "UTC:%H:%M"), "UTC:13:02");
    assert_eq!(formatted_time(now, "pt-BR:%Q"), "%Q");
    Ok(())
}

#[test]
fn clock_tokens_and_custom_patterns_share_calendar_and_time_rules() -> Result<()> {
    let now = DateTime::parse_from_rfc3339("2021-01-01T00:02:03+01:00")?;
    assert_eq!(
        clock_fields(now),
        [
            "00:02",
            "00:02:03",
            "12:02 AM",
            "01-01-2021",
            "2021-01-01",
            "Friday",
            "Fri",
            "January",
            "Jan",
            "53",
            "Fri 00:02"
        ]
    );
    assert_eq!(
        formatted_time(now, "%a %d %b %I:%M %p %%"),
        "Fri 01 Jan 12:02 AM %"
    );
    assert_eq!(
        formatted_time(now, "nl:%A %a %B %b %H:%M %%a"),
        "vrijdag vr januari jan 00:02 %a"
    );
    assert_eq!(
        formatted_time(now, "en:%A %a %B %b"),
        "Friday Fri January Jan"
    );
    assert_eq!(
        formatted_time(now.with_month(3).unwrap(), "nl:%a %b"),
        "ma mrt"
    );
    for incomplete in ["%", "%Q", "%#z"] {
        assert_eq!(formatted_time(now, incomplete), incomplete);
    }
    let mut reg = Registry::default();
    register(&mut reg)?;
    let vars = reg
        .variables
        .compile("{clock.weekday}/{clock.weekday_short}/{clock.format:%A/%a}");
    let expanded = vars.render(100);
    let fields: Vec<_> = expanded.split('/').collect();
    assert_eq!(fields.len(), 4);
    assert_eq!(fields[..2], fields[2..]);
    Ok(())
}

enum Input {
    File(WatchedFile),
    Template(Template),
}

struct Cached {
    settings: Value,
    text: Text,
    checked: Instant,
}

struct LiveText {
    input: Input,
    font: Option<std::sync::Arc<fontdue::Font>>,
    cached: Mutex<Cached>,
}

impl Input {
    fn value(&self) -> String {
        match self {
            Self::File(file) => file.value().to_string(),
            Self::Template(t) => t.render(300),
        }
    }
}

fn prepare(vars: &Variables, settings: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
    pixel_core::validate_size(size)?;
    let input = if settings["input"] == "file" {
        Input::File(WatchedFile::open(
            settings["path"].as_str().unwrap_or_default(),
        )?)
    } else {
        let value: String = settings["text"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(4096)
            .collect();
        Input::Template(vars.compile(&value))
    };
    let mut settings = settings.clone();
    settings["text"] = input.value().into();
    let font = super::system_font(&settings);
    let text = Text::with_font(&settings, size, font.as_deref());
    Ok(Box::new(LiveText {
        input,
        font,
        cached: Mutex::new(Cached {
            settings,
            text,
            checked: Instant::now(),
        }),
    }))
}

impl Source for LiveText {
    fn requires_live_input(&self) -> bool {
        true
    }

    fn retained_bytes(&self) -> usize {
        let cache = self.cached.lock().unwrap();
        let px = cache.settings["size"].as_u64().unwrap_or(0).min(256) as usize;
        let px = if px == 0 {
            (cache.text.size.1 as usize).clamp(16, 256)
        } else {
            px
        };
        // Updated values can grow to 300 glyphs with stroke and shadow masks.
        let masks = 1
            + usize::from(cache.settings["outline"].as_u64().unwrap_or(0) > 0)
            + usize::from(
                cache.settings["shadow"] == true
                    && cache.settings["shadow_size"].as_u64().unwrap_or(0) > 0,
            );
        cache
            .text
            .retained_bytes()
            .max(masks * super::mask_limit(px as u32))
    }

    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        let mut cache = self.cached.lock().unwrap();
        if cache.checked.elapsed() >= Duration::from_millis(100) {
            let value = self.input.value();
            if cache.settings["text"] != value {
                cache.settings["text"] = value.into();
                cache.text =
                    Text::with_font(&cache.settings, cache.text.size, self.font.as_deref());
            }
            cache.checked = Instant::now();
        }
        cache.text.paint(ms, pixels);
    }
}

#[test]
fn live_text_reserves_space_for_a_full_styled_update() -> Result<()> {
    let mut reg = Registry::default();
    register(&mut reg)?;
    let mut settings = serde_json::json!({
        "input": "template",
        "text": "",
        "font": "tiny",
        "size": 32,
        "outline": 3,
        "shadow": true,
        "shadow_size": 8
    });
    let layer = reg.prepare("text", &settings, (64, 16))?;
    settings["text"] = "ÁÇ".repeat(150).into();
    assert!(Text::new(&settings, (64, 16)).retained_bytes() <= layer.retained_bytes());
    Ok(())
}

#[test]
fn only_opted_in_text_follows_a_provider_after_preparation() -> Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let mut reg = Registry::default();
    register(&mut reg)?;
    let flag = Arc::new(AtomicBool::new(false));
    let feed = flag.clone();
    reg.variables
        .register("test", [("name", "test-name")], move || {
            Some([if feed.load(Ordering::Relaxed) {
                "ABC".into()
            } else {
                "".into()
            }])
        })?;
    let mut layer = pixel_core::Layer::new(
        "text",
        serde_json::json!({"text": "{test.name}", "font": "tiny"}),
    );
    assert!(!reg.is_live_layer(&layer));
    assert!(
        !reg.prepare("text", &layer.settings, (64, 16))?
            .requires_live_input()
    );
    layer.settings["input"] = "template".into();
    assert!(reg.is_live_layer(&layer));
    let source = reg.prepare("text", &layer.settings, (64, 16))?;
    assert!(source.requires_live_input());
    let mut p = vec![[0; 4]; 1024];
    source.paint(0, &mut p);
    assert!(p.iter().all(|px| px[3] == 0));
    flag.store(true, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(120));
    source.paint(120, &mut p);
    assert!(p.iter().any(|px| px[3] > 0));
    Ok(())
}
