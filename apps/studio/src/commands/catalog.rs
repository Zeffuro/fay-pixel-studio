use super::{Action, Command, Entry, I18n, Page, Palette, Tab};
use crate::{Project, settings::Settings};
use std::collections::HashMap;

fn labels(lang: &I18n, key: &str) -> String {
    lang.search_languages()
        .map(|language| lang.format_in(language, key, None))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl Palette {
    pub(super) fn new(lang: &I18n, doc: &Project, settings: &mut Settings) -> Self {
        let mut entries = vec![];
        let mut add = |group, title, command| {
            let mut terms = format!("{} {}", labels(lang, group), labels(lang, title));
            match command {
                Command::Football(page) => {
                    terms.push_str(&format!(" {}", labels(lang, "plugins")));
                    if page == Page::Live {
                        terms.push_str(&format!(
                            " match dashboard {} {}",
                            labels(lang, "live-open"),
                            labels(lang, "dashboard-title")
                        ));
                    }
                }
                Command::Tab(Tab::Broadcast) => {
                    terms.push_str(&format!(
                        " browser source websocket {} {}",
                        labels(lang, "obs-automation"),
                        labels(lang, "obs-follow")
                    ));
                }
                Command::Action(Action::ClearSession) => {
                    terms.push_str(&format!(" {}", labels(lang, "actions-twitch")));
                }
                _ => {}
            }
            entries.push(Entry {
                group: lang.t(group),
                title: lang.t(title),
                terms,
                command,
            });
        };
        for tab in [
            Tab::Scenes,
            Tab::Playlist,
            Tab::Stage,
            Tab::Outputs,
            Tab::Layers,
            Tab::Inspector,
            Tab::Timeline,
        ] {
            add("project-menu", tab.key(), Command::Tab(tab));
        }
        add("actions-menu", "history-title", Command::History);
        add("actions-menu", "diagnostics-title", Command::Diagnostics);
        for tab in [
            Tab::Library,
            Tab::Assets,
            Tab::Broadcast,
            Tab::OutputInspector,
            Tab::Preflight,
        ] {
            add("actions-menu", tab.key(), Command::Tab(tab));
        }
        add("project-menu", "settings", Command::Settings);
        for page in Page::ALL {
            add("football", page.title(), Command::Football(page));
        }
        add("football", "explorer-title", Command::PlayerHistory);
        for tab in Tab::PLUGINS {
            if tab != Tab::Football {
                add("plugins", tab.key(), Command::Tab(tab));
            }
        }
        add("schedule", "schedule-events", Command::MatchSchedule);
        add("plugins", "audio-title", Command::Audio);
        add("plugins", "test-panel", Command::TestPanel);
        add("actions-menu", "quick-text", Command::QuickText);
        add("project-menu", "open", Command::Open);
        add("project-menu", "save", Command::Save);
        add("actions-menu", "add-list", Command::AddPlaylist);
        if !doc.playlist().items.is_empty() {
            add("actions-menu", "rehearse", Command::Rehearse);
        }
        for action in [Action::Social, Action::Weather, Action::ClearSession] {
            if action != Action::Weather || settings.defaults.weather.configured() {
                add("actions-menu", action.label(), Command::Action(action));
            }
        }
        let mut counts = HashMap::new();
        for scene in doc.scenes.values() {
            *counts.entry(&scene.name).or_insert(0) += 1;
        }
        let scenes = labels(lang, "scenes");
        for id in doc.scene_ids() {
            let name = &doc.scenes[id].name;
            let title = if name.trim().is_empty() {
                id.to_owned()
            } else if counts[name] > 1 {
                format!("{name} ({id})")
            } else {
                name.clone()
            };
            entries.push(Entry {
                command: Command::Scene(id.to_owned()),
                group: lang.t("scenes"),
                title: title.replace(char::is_control, " "),
                terms: format!("{scenes} {} {}", name.to_lowercase(), id.to_lowercase()),
            });
        }
        let playlists = labels(lang, "tray-playlists");
        for name in doc.playlists.keys() {
            entries.push(Entry {
                command: Command::Playlist(name.clone()),
                group: lang.t("tray-playlists"),
                title: name.replace(char::is_control, " "),
                terms: format!("{playlists} {}", name.to_lowercase()),
            });
        }
        let group = labels(lang, "settings");
        for (destination, terms) in settings.destinations(lang) {
            entries.push(Entry {
                command: Command::Setting(destination),
                group: lang.t("settings"),
                title: destination.label(lang),
                terms: format!("{group} {terms}"),
            });
        }
        Self {
            results: (0..entries.len()).collect(),
            entries,
            focus: true,
            ..Default::default()
        }
    }

    pub(super) fn filter(&mut self) {
        self.selected = 0;
        let query = self.query.trim().to_lowercase();
        self.results = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                query
                    .split_whitespace()
                    .all(|word| entry.terms.contains(word))
            })
            .map(|(index, _)| index)
            .collect();
        if !query.is_empty() {
            self.results.sort_by_cached_key(|&index| {
                let entry = &self.entries[index];
                let title = entry.title.to_lowercase();
                (
                    title != query,
                    !title.starts_with(&query),
                    !title.contains(&query),
                    !matches!(entry.command, Command::Scene(_) | Command::Playlist(_)),
                )
            });
        }
    }
}
