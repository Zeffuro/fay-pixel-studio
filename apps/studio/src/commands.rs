use crate::{
    Editor, I18n, Tab, actions::Action, editing::Dialog, football::Page, settings::Destination,
};
use eframe::egui::{self, Key, Modifiers, Ui};

mod catalog;
#[cfg(test)]
mod tests;

#[derive(Clone, PartialEq)]
enum Command {
    Scene(String),
    Playlist(String),
    Tab(Tab),
    Football(Page),
    PlayerHistory,
    MatchSchedule,
    Audio,
    TestPanel,
    QuickText,
    Settings,
    Setting(Destination),
    History,
    Diagnostics,
    Action(Action),
    Open,
    Save,
    AddPlaylist,
    Rehearse,
}

struct Entry {
    command: Command,
    group: String,
    title: String,
    terms: String,
}

#[derive(Default)]
pub(super) struct Palette {
    entries: Vec<Entry>,
    results: Vec<usize>,
    query: String,
    selected: usize,
    focus: bool,
    confirm: Option<Action>,
}

enum Choice {
    Stay,
    Close,
    Run(Command),
}

fn shortcut(ui: &Ui) -> bool {
    if egui::Popup::is_any_open(ui.ctx()) || ui.memory(|m| m.top_modal_layer().is_some()) {
        return false;
    }
    ui.input_mut(|input| {
        if input.pointer.any_down() || !input.focused {
            return false;
        }
        let mut open = false;
        input.events.retain(|event| {
            if let egui::Event::Key {
                key: Key::K,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = event
                && (modifiers.matches_exact(Modifiers::COMMAND)
                    || modifiers.matches_exact(Modifiers::CTRL))
            {
                open |= !repeat;
                return false;
            }
            true
        });
        open
    })
}

impl Editor {
    fn palette_blocked(&self) -> bool {
        self.closing
            || self.pending.is_some()
            || self.devices.setup_open()
            || self.profiles.editing()
            || self.dialog.is_some()
            || self.media_prompt.is_some()
            || self.video.busy()
            || self.rehearsal.is_some()
            || self.report.is_some()
    }

    pub(super) fn palette_button(&mut self, ui: &mut Ui) {
        let keys = egui::KeyboardShortcut::new(Modifiers::COMMAND, Key::K);
        let hint = ui.ctx().format_shortcut(&keys);
        let enabled = self.palette.is_none()
            && !self.palette_blocked()
            && ui.memory(|m| m.top_modal_layer().is_none());
        let button = crate::toolbar::Icon::Search
            .enabled(ui, hint, enabled)
            .on_hover_text(self.lang.t("palette-title"));
        if enabled && (button.clicked() || shortcut(ui)) {
            self.palette = Some(Palette::new(&self.lang, &self.doc, &mut self.settings));
        }
    }

    pub(super) fn command_palette(&mut self, ui: &mut Ui) {
        let Some(mut palette) = self.palette.take() else {
            return;
        };
        if self.palette_blocked() {
            return;
        }
        match palette.show(ui, &self.lang) {
            Choice::Stay => self.palette = Some(palette),
            Choice::Close => {}
            Choice::Run(command) => {
                self.run_command(command);
                ui.ctx().request_repaint();
            }
        }
    }

    fn run_command(&mut self, command: Command) {
        match command {
            Command::Scene(id) => {
                if self.doc.scenes.contains_key(&id) {
                    self.pick_scene(|editor| editor.select_library(id));
                    self.focus = Some(Tab::Scenes);
                }
            }
            Command::Playlist(name) => {
                if self.doc.playlists.contains_key(&name) {
                    if self.doc.selected != name {
                        self.doc.selected = name;
                        self.select(0);
                    } else {
                        self.show_playlist();
                    }
                    self.focus = Some(Tab::Playlist);
                }
            }
            Command::Tab(tab) => {
                match tab {
                    Tab::Scenes => self.show_scenes(),
                    Tab::Playlist => self.show_playlist(),
                    Tab::Drawing => self.open_drawing(),
                    _ => {}
                }
                self.focus = Some(tab);
            }
            Command::Football(page) => self.open_football(page),
            Command::PlayerHistory => self.open_player_history(),
            Command::MatchSchedule => self.open_match_schedule(),
            Command::Audio => self.audio.show(),
            Command::TestPanel => {
                self.quick_text.open = true;
                self.quick_text.kind = "panel-clock";
            }
            Command::QuickText => self.quick_text.open_text(),
            Command::Settings => self.settings.show(),
            Command::Setting(destination) => self.settings.show_destination(destination),
            Command::History => self.open_history(),
            Command::Diagnostics => self.open_diagnostics(),
            Command::Action(action) => action.run(self),
            Command::Open => self.open_project(),
            Command::Save => self.save(false),
            Command::AddPlaylist => self.edit_dialog(Dialog::Playlist(None)),
            Command::Rehearse => self.rehearse(None),
        }
    }
}

impl Palette {
    fn show(&mut self, ui: &Ui, lang: &I18n) -> Choice {
        let id = egui::Id::new("command-palette");
        if ui.memory(|m| m.top_modal_layer().is_some_and(|layer| layer.id != id)) {
            return Choice::Close;
        }
        let modal = egui::Modal::new(id).show(ui.ctx(), |ui| {
            ui.set_width((ui.ctx().content_rect().width() - 48.).clamp(240., 580.));
            if let Some(action) = self.confirm {
                let key = match action {
                    Action::Social => "actions-social-hint",
                    Action::Weather => "weather-provider",
                    Action::ClearSession => "actions-twitch",
                };
                ui.heading(lang.t(action.label()));
                ui.label(lang.t(key));
                return ui
                    .horizontal_wrapped(|ui| {
                        if ui.button(lang.t("cancel")).clicked() {
                            return Choice::Close;
                        }
                        if ui.button(lang.t(action.label())).clicked() {
                            return Choice::Run(Command::Action(action));
                        }
                        Choice::Stay
                    })
                    .inner;
            }
            ui.heading(lang.t("palette-title"));
            let selected = self.search(ui, lang);
            ui.weak(lang.t("palette-keys"));
            match selected {
                Some(Command::Action(action)) => {
                    self.confirm = Some(action);
                    Choice::Stay
                }
                Some(command) => Choice::Run(command),
                None => Choice::Stay,
            }
        });
        if modal.should_close() {
            Choice::Close
        } else {
            modal.inner
        }
    }

    fn search(&mut self, ui: &mut Ui, lang: &I18n) -> Option<Command> {
        let id = ui.make_persistent_id("query");
        ui.memory_mut(|m| {
            if !m.has_focus(id) {
                m.request_focus(id);
            }
        });
        let (up, down, enter) = ui.input_mut(|i| {
            if i.events.iter().any(|e| matches!(e, egui::Event::Ime(_))) {
                return (false, false, false);
            }
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .id(id)
                .hint_text(lang.t("palette-search"))
                .char_limit(128)
                .desired_width(f32::INFINITY),
        );
        let opening = std::mem::take(&mut self.focus);
        if field.changed() {
            self.filter();
        }
        let count = self.results.len();
        if count == 0 {
            ui.weak(lang.t("palette-empty"));
            return None;
        }
        if down {
            self.selected = (self.selected + 1) % count;
        } else if up {
            self.selected = (self.selected + count - 1) % count;
        }
        let mut picked = (enter && !opening).then_some(self.selected);
        let height = (ui.ctx().content_rect().height() - 180.).clamp(64., 350.);
        let row_height = 30.;
        let mut scroll = egui::ScrollArea::vertical()
            .max_height(height)
            .auto_shrink([false, false]);
        if opening || field.changed() || up || down {
            let top = self.selected as f32 * (row_height + ui.spacing().item_spacing.y);
            scroll = scroll.vertical_scroll_offset((top - (height - row_height) / 2.).max(0.));
        }
        scroll.show_rows(ui, row_height, count, |ui, rows| {
            for index in rows {
                let entry = &self.entries[self.results[index]];
                let button = egui::Button::selectable(index == self.selected, &entry.title)
                    .shortcut_text(&entry.group)
                    .truncate()
                    .min_size(egui::vec2(ui.available_width(), row_height));
                if ui.add(button).on_hover_text(&entry.title).clicked() {
                    picked = Some(index);
                }
            }
        });
        picked.map(|row| self.entries[self.results[row]].command.clone())
    }
}
