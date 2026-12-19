use crate::Editor;
use anyhow::{Context, Result, ensure};
use eframe::egui;
use pixel_sources::{Conditions, WeatherData};
use serde::{Deserialize, Serialize};
use std::{
    sync::{
        LazyLock,
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Options {
    query: String,
    last: Option<Reading>,
}

impl Options {
    pub(crate) fn configured(&self) -> bool {
        !self.query.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    country: Option<String>,
    latitude: f64,
    longitude: f64,
}

impl Place {
    fn label(&self) -> String {
        match self.country.as_deref() {
            Some(country) if !country.is_empty() => format!("{}, {country}", self.name),
            _ => self.name.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Reading {
    place: Place,
    at: u64,
    tenths: i32,
    code: u8,
    day: bool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Reading {
    fn conditions(&self, time: u64) -> Option<Conditions> {
        (time.checked_sub(self.at)? < 7200).then(|| Conditions {
            place: self.place.name.clone(),
            tenths: self.tenths,
            code: self.code,
            day: self.day,
        })
    }
}

fn lookup_url(input: &str) -> String {
    let postal = match input.split_once(',') {
        Some((code, country))
            if country.trim().eq_ignore_ascii_case("nl")
                || country.trim().eq_ignore_ascii_case("nederland") =>
        {
            code
        }
        _ => input,
    };
    let compact: String = postal.split_whitespace().collect();
    let nl = matches!(compact.len(), 4 | 6)
        && compact.is_ascii()
        && compact[..4].bytes().all(|b| b.is_ascii_digit())
        && compact[4..].bytes().all(|b| b.is_ascii_alphabetic());
    let mut params = form_urlencoded::Serializer::new(String::new());
    params
        .append_pair("name", if nl { &compact[..4] } else { input })
        .append_pair("count", "1")
        .append_pair("language", "nl");
    if nl {
        params.append_pair("countryCode", "NL");
    }
    format!(
        "https://geocoding-api.open-meteo.com/v1/search?{}",
        params.finish()
    )
}

static CLIENT: LazyLock<pixel_http::Agent> =
    LazyLock::new(|| pixel_http::https(4, 10, pixel_http::Status::RejectErrors));

fn get(url: String) -> Result<Vec<u8>> {
    let mut response = CLIENT.get(url).call()?;
    ensure!(response.status().is_success(), "Weather unavailable");
    Ok(response
        .body_mut()
        .with_config()
        .limit(65536)
        .read_to_vec()?)
}

#[derive(Deserialize)]
struct Current {
    temperature_2m: f64,
    weather_code: u8,
    is_day: u8,
}

fn forecast(
    query: &str,
    place: Option<Place>,
    mut fetch: impl FnMut(String) -> Result<Vec<u8>>,
) -> Result<Reading> {
    #[derive(Deserialize)]
    struct Search {
        #[serde(default)]
        results: Vec<Place>,
    }
    #[derive(Deserialize)]
    struct Forecast {
        current: Current,
    }
    let place = match place {
        Some(known) => known,
        None => serde_json::from_slice::<Search>(&fetch(lookup_url(query))?)?
            .results
            .into_iter()
            .next()
            .context("Unknown location")?,
    };
    ensure!(
        (-90.0..=90.0).contains(&place.latitude) && (-180.0..=180.0).contains(&place.longitude),
        "Invalid location"
    );
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}\
         &current=temperature_2m,weather_code,is_day&timezone=auto",
        place.latitude, place.longitude
    );
    let current = serde_json::from_slice::<Forecast>(&fetch(url)?)?.current;
    ensure!(
        (-110.0..=80.0).contains(&current.temperature_2m) && current.is_day <= 1,
        "Invalid temperature or time"
    );
    Ok(Reading {
        place,
        at: now(),
        tenths: (current.temperature_2m * 10.).round() as i32,
        code: current.weather_code,
        day: current.is_day == 1,
    })
}

pub struct Weather {
    data: WeatherData,
    draft: String,
    pending: Option<Receiver<Result<Reading>>>,
    next: Instant,
    failed: bool,
    pub available: bool,
}

impl Weather {
    pub fn new(registry: &mut pixel_core::Registry, options: &Options) -> Result<Self> {
        let data = WeatherData::default();
        data.register(registry)?;
        let mut state = Self {
            data,
            draft: options.query.clone(),
            pending: None,
            next: Instant::now(),
            failed: false,
            available: false,
        };
        if !options.query.is_empty()
            && let Some(last) = &options.last
        {
            state.publish(Some(last));
            if state.available {
                state.next +=
                    Duration::from_secs(600u64.saturating_sub(now().saturating_sub(last.at)));
            }
        }
        Ok(state)
    }
    fn publish(&mut self, reading: Option<&Reading>) {
        let data = reading.and_then(|r| r.conditions(now()));
        self.available = data.is_some();
        self.data.set(data);
    }
    fn change(&mut self, options: &mut Options, query: String) {
        self.pending = None;
        self.next = Instant::now();
        self.failed = false;
        self.publish(None);
        self.draft = query.clone();
        *options = Options { query, last: None };
    }
    fn request(&mut self, options: &Options) {
        if self.pending.is_some() || options.query.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let query = options.query.clone();
        let place = options.last.as_ref().map(|r| r.place.clone());
        self.pending = Some(rx);
        self.failed = false;
        let _ = std::thread::Builder::new()
            .name("weather".into())
            .spawn(move || {
                let _ = tx.send(forecast(&query, place, get));
            });
    }
    fn poll(&mut self, options: &mut Options) -> bool {
        if self.available
            && !options
                .last
                .as_ref()
                .is_some_and(|r| now().checked_sub(r.at).is_some_and(|age| age < 7200))
        {
            self.publish(None);
        }
        let Some(rx) = &self.pending else {
            if Instant::now() >= self.next {
                self.request(options);
            }
            return false;
        };
        let result = rx.try_recv();
        if matches!(result, Err(TryRecvError::Empty)) {
            return false;
        }
        self.pending = None;
        if let Ok(Ok(reading)) = result {
            self.publish(Some(&reading));
            options.last = Some(reading);
            self.next = Instant::now() + Duration::from_secs(600);
            true
        } else {
            self.next = Instant::now() + Duration::from_secs(120);
            self.failed = true;
            false
        }
    }
}

impl Editor {
    pub fn poll_weather(&mut self, ctx: &egui::Context) {
        if self.settings.defaults.weather.query.is_empty() {
            return;
        }
        if self.weather.poll(&mut self.settings.defaults.weather) {
            self.settings.mark_dirty();
        }
        ctx.request_repaint_after(if self.weather.pending.is_some() {
            Duration::from_millis(250)
        } else {
            self.weather.next.saturating_duration_since(Instant::now())
        });
    }
    pub fn refresh_weather(&mut self) -> bool {
        if self.settings.defaults.weather.query.is_empty() {
            self.settings.board = Some("weather");
            self.focus = Some(crate::Tab::Widgets);
            self.message = self.lang.t("weather-empty");
            return false;
        }
        self.weather.request(&self.settings.defaults.weather);
        true
    }
    pub fn weather_ready(&mut self) -> bool {
        if !self.weather.available {
            self.settings.board = Some("weather");
            self.focus = Some(crate::Tab::Widgets);
            self.message = self
                .lang
                .t(if self.settings.defaults.weather.query.is_empty() {
                    "weather-empty"
                } else if self.weather.pending.is_some() {
                    "weather-loading"
                } else {
                    "weather-failed"
                });
            return false;
        }
        true
    }
    pub fn weather_config(&mut self, ui: &mut egui::Ui) {
        let opts = &mut self.settings.defaults.weather;
        let state = &mut self.weather;
        let mut dirty = false;
        ui.horizontal_wrapped(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut state.draft)
                    .char_limit(96)
                    .hint_text(self.lang.t("weather-query")),
            );
            let query = state.draft.trim().to_owned();
            let changed = query != opts.query;
            let enabled = !query.is_empty() && state.pending.is_none();
            if ui
                .add_enabled(
                    enabled,
                    egui::Button::new(self.lang.t(if changed || opts.query.is_empty() {
                        "weather-apply"
                    } else {
                        "weather-reload"
                    })),
                )
                .clicked()
                || (enabled && edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            {
                if changed {
                    state.change(opts, query);
                    dirty = true;
                }
                state.request(opts);
            }
            if !opts.query.is_empty() && ui.button(self.lang.t("weather-remove")).clicked() {
                state.change(opts, String::new());
                dirty = true;
            }
        });
        if state.available
            && let Some(r) = &opts.last
        {
            ui.label(format!(
                "{}  {}  {:.1} °C",
                self.lang.t("weather-cached"),
                r.place.label(),
                r.tenths as f32 / 10.
            ));
        }
        if state.pending.is_some() {
            ui.label(self.lang.t("weather-loading"));
        }
        if state.failed {
            ui.label(self.lang.t("weather-failed"));
        }
        ui.hyperlink_to(self.lang.t("weather-provider"), "https://open-meteo.com/");
        ui.separator();
        if dirty {
            self.settings.mark_dirty();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_is_encoded_and_dutch_postcodes_omit_the_suffix() {
        assert_eq!(lookup_url("3011 AB"), lookup_url("3011"));
        assert_eq!(lookup_url("3011ab, NL"), lookup_url("3011"));
        assert_eq!(lookup_url("3011 AB , nederland"), lookup_url("3011"));
        assert!(!lookup_url("3011 AB, BE").contains("countryCode"));
        assert!(lookup_url("3011").ends_with("countryCode=NL"));
        assert!(lookup_url("Den Haag&count=4").contains("Den+Haag%26count%3D4&count=1"));
    }
    #[test]
    fn dutch_postcode_uses_locality_and_refreshes_only_current_readings() -> Result<()> {
        let mut calls = Vec::new();
        let mut fetch = |url: String| {
            calls.push(url);
            let body = match calls.len() {
                1 => r#"{"results":[{"latitude":51.8,"longitude":4.3,"name":"Spijkenisse"}]}"#,
                2 => r#"{"current":{"temperature_2m":8.0,"weather_code":3,"is_day":0}}"#,
                3 => r#"{"current":{"temperature_2m":10.2,"weather_code":1,"is_day":1}}"#,
                _ => panic!("unexpected weather request"),
            };
            Ok(body.as_bytes().to_vec())
        };
        let first = forecast("3201 AB", None, &mut fetch)?;
        assert_eq!(first.place.label(), "Spijkenisse");
        assert_eq!((first.tenths, first.code, first.day), (80, 3, false));
        let next = forecast("3201 AB", Some(first.place.clone()), &mut fetch)?;
        assert_eq!(next.place, first.place);
        assert_eq!((next.tenths, next.code, next.day), (102, 1, true));
        let lookup = "https://geocoding-api.open-meteo.com/v1/search?name=3201&count=1&language=nl&countryCode=NL";
        let current = "https://api.open-meteo.com/v1/forecast?latitude=51.8&longitude=4.3\
                       &current=temperature_2m,weather_code,is_day&timezone=auto";
        assert_eq!(calls, [lookup, current, current]);
        Ok(())
    }

    #[test]
    fn unknown_locations_stop_before_forecast_and_missing_temperatures_fail() -> Result<()> {
        let error = forecast("Unknown", None, |url| {
            assert!(url.contains("/search?"));
            Ok(b"{}".to_vec())
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "Unknown location");
        let place: Place = serde_json::from_str(
            r#"{"latitude":51.8,"longitude":4.3,"name":"Spijkenisse","country":"Nederland"}"#,
        )?;
        assert_eq!(place.label(), "Spijkenisse, Nederland");
        assert!(
            forecast("3201 AB", Some(place), |_| {
                Ok(br#"{"current":{"temperature_2m":null,"weather_code":3,"is_day":0}}"#.to_vec())
            })
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn cache_expires_and_new_queries_discard_inflight_results() -> Result<()> {
        let mut opts = Options {
            query: "Old".into(),
            last: Some(Reading {
                place: Place {
                    name: "Old".into(),
                    country: None,
                    latitude: 0.,
                    longitude: 0.,
                },
                at: now(),
                tenths: 128,
                code: 3,
                day: true,
            }),
        };
        let mut weather = Weather::new(&mut pixel_core::Registry::default(), &opts)?;
        assert!(weather.available);
        let (tx, rx) = mpsc::channel();
        weather.pending = Some(rx);
        tx.send(Err(anyhow::anyhow!("timeout"))).unwrap();
        assert!(!weather.poll(&mut opts));
        assert!(weather.available && weather.failed && weather.next > Instant::now());
        opts.last.as_mut().unwrap().at -= 7200;
        assert!(!weather.poll(&mut opts));
        assert!(!weather.available);
        let (tx, rx) = mpsc::channel();
        weather.pending = Some(rx);
        weather.change(&mut opts, String::new());
        assert!(tx.send(Err(anyhow::anyhow!("late"))).is_err());
        assert!(opts.last.is_none() && !weather.poll(&mut opts) && weather.pending.is_none());
        Ok(())
    }
    #[test]
    #[ignore = "Contacts Open-Meteo for Rotterdam"]
    fn public_weather() -> Result<()> {
        let reading = forecast("Rotterdam", None, get)?;
        assert_eq!(reading.place.name, "Rotterdam");
        assert!(reading.conditions(now()).is_some());
        Ok(())
    }
}
