use super::{
    BUILTINS, Book, Current, Editor, EditorDefaults, Fields, I18n, Lettering, Message, Options,
    Palette, Platform, Registry, Rules, Style, WIDGETS, stream, style_key, valid_style,
};
use crate::i18n::Language;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::OnceLock,
};

#[cfg(test)]
mod tests;

const LIMIT: usize = 128 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Portable {
    version: u8,
    text: Fields,
    widgets: BTreeMap<String, Fields>,
    opacity: BTreeMap<String, u8>,
    social: [Fields; 4],
    alerts: BTreeMap<String, Fields>,
    football: Option<Palette>,
    lettering: Lettering,
}

fn registry() -> Result<Registry> {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_sources::Counters::default().register(&mut registry)?;
    pixel_sources::WeatherData::default().register(&mut registry)?;
    Ok(registry)
}

fn alert_names() -> &'static BTreeSet<String> {
    static NAMES: OnceLock<BTreeSet<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names = BTreeSet::new();
        stream::visit_styles(&I18n::new(Language::English), &mut Rules::new(), |id, _| {
            names.insert(id.into());
        });
        names
    })
}

impl Portable {
    fn clean(&mut self, registry: &Registry) -> Result<()> {
        let clean = |id: &str, values: &mut Fields| -> Result<()> {
            let source = registry.get(id).context("Unknown style source")?;
            values.retain(|key, value| {
                style_key(source, key)
                    && source.fields.iter().any(|field| {
                        field.key == key
                            && valid_style(field, value)
                            && !value.as_str().is_some_and(|s| s.starts_with("system:"))
                    })
            });
            Ok(())
        };
        clean("text", &mut self.text)?;
        ensure!(!self.text.is_empty(), "Missing text style");
        self.widgets.retain(|id, _| WIDGETS.contains(&id.as_str()));
        for (id, fields) in &mut self.widgets {
            clean(id, fields)?;
        }
        self.opacity.retain(|id, v| {
            *v <= 100
                && (WIDGETS.contains(&id.as_str()) || Platform::ALL.iter().any(|p| p.name() == id))
        });
        for fields in &mut self.social {
            clean("social", fields)?;
        }
        self.alerts.retain(|id, _| alert_names().contains(id));
        for fields in self.alerts.values_mut() {
            clean("text", fields)?;
        }
        let lettering = serde_json::to_value(self.lettering)?;
        ensure!(
            lettering["banner_size"].as_u64().is_some_and(|v| v <= 64)
                && lettering["report_gap"].as_u64().is_some_and(|v| v <= 80),
            "Invalid football lettering"
        );
        if let Some(palette) = self.football {
            let board = serde_json::to_value(palette)?;
            for key in ["score_size", "clock_size"] {
                ensure!(
                    board["lettering"][key].as_u64().is_some_and(|v| v <= 64),
                    "Invalid scoreboard size"
                );
            }
        }
        Ok(())
    }

    fn into_style(self) -> Style {
        Style {
            visuals_only: true,
            text: self.text,
            widgets: self.widgets,
            opacity: self.opacity,
            social: self.social,
            messages: self
                .alerts
                .into_iter()
                .map(|(name, fields)| {
                    (
                        name,
                        Message {
                            fields,
                            template: String::new(),
                        },
                    )
                })
                .collect(),
            football: self.football,
            lettering: self.lettering,
            match_messages: None,
        }
    }
}

fn encode(style: &Style, registry: &Registry) -> Result<Vec<u8>> {
    let mut portable = Portable {
        version: 1,
        text: style.text.clone(),
        widgets: style.widgets.clone(),
        opacity: style.opacity.clone(),
        social: style.social.clone(),
        alerts: style
            .messages
            .iter()
            .map(|(id, msg)| (id.clone(), msg.fields.clone()))
            .collect(),
        football: style.football,
        lettering: style.lettering,
    };
    portable.clean(registry)?;
    let bytes = serde_json::to_vec(&portable)?;
    ensure!(bytes.len() <= LIMIT, "Style exceeds 128 KiB");
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<Portable> {
    ensure!(bytes.len() <= LIMIT, "Style exceeds 128 KiB");
    let mut portable: Portable = serde_json::from_slice(bytes)?;
    ensure!(portable.version == 1, "Unsupported style version");
    portable.clean(&registry()?)?;
    // Imports must already be clean, including nested fields omitted by serde.
    ensure!(
        serde_json::to_value(&portable)? == serde_json::from_slice::<Value>(bytes)?,
        "Unsupported or unsafe style field"
    );
    Ok(portable)
}

pub(crate) fn review_style(bytes: &[u8]) -> Result<()> {
    decode(bytes).map(drop)
}

pub(crate) fn gallery_style(name: &str) -> Result<Vec<u8>> {
    let registry = registry()?;
    let mut style = Current {
        registry: &registry,
        lang: &I18n::new(Language::English),
        defaults: &mut EditorDefaults::default(),
        rules: &mut Rules::new(),
        football: &mut Options::default(),
    }
    .capture();
    if name == "Midnight Gold" {
        style.apply_palette([255, 216, 99], [58, 217, 255]);
    } else {
        style.recolor(
            BUILTINS
                .iter()
                .position(|b| b.0 == name)
                .context("Unknown gallery style")?,
        );
    }
    encode(&style, &registry)
}

impl Book {
    pub(super) fn read_style(&mut self, path: &Path) -> Result<String> {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut bytes)?;
        self.import(
            path.file_stem()
                .and_then(|v| v.to_str())
                .context("Missing style name")?,
            &bytes,
        )
    }

    fn import(&mut self, name: &str, bytes: &[u8]) -> Result<String> {
        let style = decode(bytes)?.into_style();
        let name = name.trim();
        ensure!(
            !name.is_empty()
                && !name.chars().any(char::is_control)
                && !name.contains(['/', '\\', ':']),
            "Invalid style name"
        );
        let unique = (1..=40)
            .find_map(|i| {
                let suffix = if i == 1 {
                    String::new()
                } else {
                    format!(" ({i})")
                };
                let mut candidate = name.chars().take(64 - suffix.len()).collect::<String>();
                candidate.push_str(&suffix);
                self.valid_name(&candidate)
                    .then(|| candidate.trim().to_owned())
            })
            .context("Invalid style name")?;
        ensure!(self.insert(&unique, style), "Style library full");
        Ok(unique)
    }
}

impl Editor {
    pub(crate) fn import_gallery_style(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        let book = &mut self.settings.defaults.styles;
        let name = book.import(name, bytes)?;
        self.settings.style_picker.select_saved(book, &name);
        self.settings.mark_dirty();
        Ok(())
    }
}

pub(super) fn filename(name: &str) -> String {
    let safe: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || " _-".contains(*c))
        .take(50)
        .collect();
    format!("{safe}.faystyle")
}

pub(super) fn export(style: &Style, path: &Path) -> Result<()> {
    let bytes = encode(style, &registry()?)?;
    pixel_show::atomic_write(path, &bytes)
}
