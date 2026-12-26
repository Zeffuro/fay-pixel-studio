#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod actions;
mod alert_template;
mod artwork;
mod assets;
mod audio;
mod broadcast;
mod commands;
mod deck;
mod devices;
mod drops;
mod editing;
mod editor;
mod football;
mod held;
mod hotkeys;
mod i18n;
mod insights;
mod inspector;
mod local_http;
mod media;
mod music;
mod pixels;
mod placement;
mod preflight;
mod preview;
mod profiles;
mod quick_text;
mod scenes;
mod schedule;
mod settings;
#[cfg(windows)]
mod signin;
mod social;
mod startup;
mod stream;
#[cfg(test)]
mod test_ui;
mod theme;
mod toolbar;
mod tray;
mod updates;
mod video;
mod weather;
mod workspace;

use eframe::egui::{self, Color32, Ui, ViewportCommand};
use egui_dock::{DockArea, Style};
use i18n::I18n;
use pixel_core::Registry;
use pixel_show::{
    Project,
    playback::{Playback, Snapshot},
};
use startup::Launch;
use std::{path::PathBuf, sync::Arc, time::Duration};
use workspace::{Preferences, Tab};

const INK: Color32 = Color32::from_rgb(13, 17, 24);

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn main() -> eframe::Result {
    let launch = Launch::parse(std::env::args_os().nth(1));
    let profiles = profiles::Profiles::load(launch == Launch::Normal);
    if matches!(profiles, Ok(None)) {
        return Ok(());
    }
    if launch.at_sign_in() && matches!(&profiles, Ok(Some(p)) if !p.owns_lock()) {
        return Ok(());
    }
    let icon = artwork::icon();
    let opts = eframe::NativeOptions {
        #[cfg(windows)]
        renderer: if std::env::var_os("FAY_OPENGL").is_some() {
            eframe::Renderer::Glow
        } else {
            eframe::Renderer::Wgpu
        },
        viewport: egui::ViewportBuilder::default()
            .with_active(launch != Launch::SignInTray)
            .with_icon(icon.clone())
            .with_inner_size(placement::INITIAL_SIZE)
            .with_min_inner_size(placement::MIN_SIZE),
        ..Default::default()
    };
    let (restart, update) = std::sync::mpsc::channel();
    eframe::run_native(
        "Fay Pixel Studio",
        opts,
        Box::new(move |cc| {
            let mut studio = Studio::new(cc, icon, profiles, launch)?;
            studio.editor.updates.restart = Some(restart);
            Ok(Box::new(studio))
        }),
    )?;
    if let Ok(prepared) = update.try_recv() {
        prepared.install();
    }
    Ok(())
}

struct Studio {
    tray: tray::Tray,
    hide_on_start: bool,
    prefs: Preferences,
    editor: Editor,
}

enum Pending {
    Profile(usize),
    CreateProfile(String, bool),
    Open(PathBuf),
    Import(PathBuf),
    Close,
}

struct Editor {
    palette: Option<commands::Palette>,
    copied_transform: Option<editing::layer::Geometry>,
    insights: insights::Windows,
    preflight: preflight::Preflight,
    assets: assets::Browser,
    broadcast: broadcast::Broadcast,
    updates: updates::Updates,
    scheduler: schedule::Runtime,
    deck: deck::Deck,
    held: held::Held,
    stopped: Option<tray::Stopped>,
    library_scene: Option<String>,
    audio: audio::Audio,
    profiles: profiles::Profiles,
    logo: egui::TextureHandle,
    lang: I18n,
    registry: Arc<Registry>,
    doc: Project,
    saved: Project,
    path: Option<PathBuf>,
    imported_from: Option<PathBuf>,
    report: Option<editor::ImportSummary>,
    cue: usize,
    layer: usize,
    dialog: Option<editing::Dialog>,
    pixels: Option<pixels::Editor>,
    filter: String,
    focus_filter: bool,
    video: video::Imports,
    media_prompt: Option<media::Prompt>,
    drops: drops::MediaDrops,
    history: Vec<Project>,
    future: Vec<Project>,
    changed: bool,
    pending: Option<Pending>,
    closing: bool,
    message: String,
    player: Playback,
    live_match: football::live::LiveMatch,
    archive: football::archive::Library,
    snapshot: Snapshot,
    running: preview::Timeline,
    preview: preview::Preview,
    rehearsal: Option<preview::rehearsal::Rehearsal>,
    devices: devices::DevicesUi,
    football: football::FootballUi,
    settings: settings::Settings,
    quick_text: quick_text::QuickText,
    stream: stream::Alerts,
    social: social::Social,
    counters: pixel_sources::Counters,
    music: music::Music,
    weather: weather::Weather,
    output: bool,
    grid: bool,
    focus: Option<Tab>,
    focus_canvas: bool,
}

impl Studio {
    fn new(
        cc: &eframe::CreationContext<'_>,
        icon: egui::IconData,
        profiles: anyhow::Result<Option<profiles::Profiles>>,
        launch: Launch,
    ) -> anyhow::Result<Self> {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        pixel_football::register(&mut registry)?;
        let scores = football::score::Scores::default();
        scores.register(&mut registry)?;
        let audio = audio::Audio::new(&mut registry)?;
        let mut prefs = Preferences::load();
        prefs.placement.restore(cc);
        if !matches!(&profiles, Ok(Some(p)) if p.owns_lock()) {
            prefs.editor.weather = Default::default();
            prefs.editor.social = Default::default();
        }
        let counters = pixel_sources::Counters::default();
        counters.register(&mut registry)?;
        let music = music::Music::new(&mut registry)?;
        let weather = weather::Weather::new(&mut registry, &prefs.editor.weather)?;
        let mut stream = stream::Alerts::new(prefs.stream.clone());
        stream.restore_chat(&prefs.editor.public_chat);
        stream.register(&mut registry)?;
        prefs.editor.normalize();
        let mut settings = settings::Settings::new(prefs.editor.clone());
        settings.register_widgets(&mut registry)?;
        let registry = Arc::new(registry);
        cc.egui_ctx
            .set_zoom_factor(prefs.editor.scale_percent as f32 / 100.);
        let lang = I18n::new(prefs.language);
        lang.install_fonts(&cc.egui_ctx);
        stream.normalize_order(&lang, &mut prefs.football.priorities);
        prefs.localize(&lang);
        prefs.editor.theme.apply(&cc.egui_ctx);
        let doc = Project::default();
        let player = Playback::new(registry.clone());
        stream.history = player.history();
        let live_match = football::live::LiveMatch::new(
            cc.egui_ctx.clone(),
            &player,
            scores,
            prefs.football.clone(),
        )?;
        let mut editor = Editor {
            palette: None,
            copied_transform: None,
            insights: Default::default(),
            preflight: Default::default(),
            assets: Default::default(),
            broadcast: Default::default(),
            scheduler: Default::default(),
            deck: Default::default(),
            held: Default::default(),
            stopped: None,
            library_scene: None,
            audio,
            profiles: Default::default(),
            updates: Default::default(),
            logo: cc.egui_ctx.load_texture(
                "Fay Pixel Studio",
                egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize],
                    &icon.rgba,
                ),
                egui::TextureOptions::LINEAR,
            ),
            lang,
            saved: doc.clone(),
            doc,
            path: None,
            imported_from: None,
            report: None,
            cue: 0,
            layer: 0,
            dialog: None,
            pixels: None,
            filter: String::new(),
            focus_filter: false,
            video: Default::default(),
            media_prompt: None,
            drops: Default::default(),
            history: vec![],
            future: vec![],
            changed: false,
            pending: None,
            closing: false,
            message: String::new(),
            player,
            live_match,
            archive: football::archive::Library::new(prefs.archive.clone()),
            snapshot: Snapshot::default(),
            running: Default::default(),
            preview: preview::Preview::new(registry.clone()),
            rehearsal: None,
            devices: Default::default(),
            football: Default::default(),
            settings,
            quick_text: Default::default(),
            stream,
            social: Default::default(),
            counters,
            music,
            weather,
            registry,
            output: false,
            grid: prefs.grid,
            focus: None,
            focus_canvas: false,
        };
        editor.audio.options = prefs.audio.clone();
        editor.preview.leds.spacing = prefs.spacing;
        editor.preview.bounds = prefs.editor.bounds;
        match profiles {
            Ok(profiles) => editor.profiles = profiles.unwrap_or_default(),
            Err(error) => editor.message = format!("{error:#}"),
        }
        match startup::Startup::load() {
            Ok(settings) => editor.devices.startup = settings,
            Err(error) => editor.message = format!("{error:#}"),
        }
        let preview = launch == Launch::Preview;
        let managed = launch.managed() && editor.profiles.owns_lock();
        if managed {
            editor.deck = deck::Deck::load(&cc.egui_ctx);
            editor.social.init_accounts();
        }
        editor.stream.init_twitch(managed);
        let explicit = launch.project();
        let project = explicit.as_deref().map_or_else(
            || editor.profiles.current(&editor.devices.startup),
            Project::load,
        );
        match project {
            Ok(mut doc) => {
                editor.profiles.managed = explicit.is_none() && !preview;
                let play = editor
                    .devices
                    .startup
                    .apply_profile(&mut doc, explicit.is_some());
                editor.saved = doc.clone();
                editor.doc = doc;
                if prefs.scenes_active() {
                    editor.show_scenes();
                }
                editor.path = explicit;
                if managed && prefs.editor.obs_source {
                    editor.broadcast.enable();
                }
                editor.load_schedule();
                if prefs.setup_pending
                    && editor.can_run_setup()
                    && !play
                    && !editor.doc.schedule.startup
                {
                    editor.start_setup(true);
                } else if !preview
                    && editor.doc.schedule.startup
                    && editor.profiles.owns_lock()
                    && editor.profiles.managed
                    && !editor.doc.schedule.base.is_empty()
                {
                    editor.start_rotation();
                } else if play && !preview {
                    editor.play_on_display();
                }
            }
            Err(error) if editor.message.is_empty() => editor.message = format!("{error:#}"),
            Err(_) => {}
        }
        let mut tray = tray::Tray::new(cc, &icon, &editor.lang);
        if editor.profiles.owns_lock() {
            editor
                .settings
                .hotkeys
                .start(&cc.egui_ctx, &editor.settings.defaults.hotkeys);
        }
        editor.settings.tray_available = tray.available();
        editor.refresh_playback();
        tray.sync(&cc.egui_ctx, &editor, true);
        Ok(Self {
            hide_on_start: launch == Launch::SignInTray
                && managed
                && editor.message.is_empty()
                && !prefs.setup_pending
                && !editor.devices.setup_open(),
            prefs,
            editor,
            tray,
        })
    }
}

impl Editor {
    fn refresh_playback(&mut self) {
        self.snapshot = self.player.status();
        self.observe_output();
        if !self.snapshot.playing {
            self.held.stop();
            self.devices.live = false;
            self.output = false;
        }
    }
}

impl eframe::App for Studio {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let e = &mut self.editor;
        if std::mem::take(&mut self.hide_on_start) {
            self.tray.hide(ctx);
        }
        if e.profiles.restore_requested(ctx) {
            self.tray.show();
        }
        e.poll_recovery();
        e.poll_devices();
        e.poll_updates(ctx, self.prefs.setup_pending);
        if e.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        e.refresh_playback();
        e.broadcast.update(ctx, &e.snapshot, &e.preview.leds);
        if let Some(target) = e.broadcast.take_target(&e.doc)
            && !e.closing
            && !e.snapshot.blanked
            && !e.snapshot.suspension_requested
        {
            e.follow_program(target);
        }
        let quit = self.tray.poll(ctx, e);
        e.settings.tray_available = self.tray.available();
        e.tick_schedule(ctx);
        e.poll_stream(ctx);
        e.poll_weather(ctx);
        e.poll_music(ctx);
        e.poll_archive(ctx);
        e.poll_social(ctx);
        e.audio.poll(ctx, &e.snapshot);
        if e.held.direct_eq() && !e.audio.can_show() {
            e.held.stop();
        }
        e.poll_deck(ctx, &self.tray);
        e.settings.widget_active(e.held.direct_kind());
        if !e.closing && (quit || ctx.input(|i| i.viewport().close_requested())) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if !quit && e.settings.tray_available && e.settings.defaults.close_to_tray {
                if e.save_profile() {
                    e.settings.dismiss();
                    self.tray.hide(ctx);
                }
            } else {
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                e.pending = Some(Pending::Close);
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.prefs.placement.capture(ui.ctx(), frame);
        let e = &mut self.editor;
        ui.spacing_mut().item_spacing = egui::vec2(7., 7.);
        ui.spacing_mut().button_padding = egui::vec2(8., 5.);
        ui.spacing_mut().interact_size.y = 24.;
        e.changed = false;
        e.preview.active = false;
        e.preview.drag_active = false;
        if e.setup_window(ui, &mut self.prefs) {
            e.confirm(ui, self.prefs.scenes_active());
            e.stream.finish_frame();
            return;
        }
        e.header(ui);
        e.insights_ui(ui);
        e.begin_drawing_pass();
        e.footer(ui);
        let before = ui.input(|i| {
            (e.video.busy()
                || !i.raw.events.is_empty()
                || !i.raw.dropped_files.is_empty()
                || i.pointer.any_down())
            .then(|| e.doc.clone())
        });
        e.poll_video(ui);
        e.storage_prompt(ui);
        e.drops.begin(ui.ctx());
        let mut style = Style::from_egui(ui.style());
        style.tab_bar.height = 25.;
        style.tab.tab_body.bg_fill = ui.visuals().window_fill;
        DockArea::new(&mut self.prefs.dock)
            .style(style)
            .show_leaf_close_all_buttons(false)
            .show_inside(ui, e);
        e.assets.finish_frame();
        e.finish_drawing_pass(ui.ctx());
        e.media_drops(ui);
        e.audio_window(ui);
        e.editing_dialog(ui);
        e.command_palette(ui);
        e.held.sync_canvas(
            e.settings.defaults.studio_mode,
            &e.doc,
            &e.registry,
            ui.input(|i| i.pointer.any_down()) || e.snapshot.paused,
        );
        if let Some(tab) = e.focus.take() {
            if let Some(edit) = &mut e.pixels {
                edit.project_input = tab != Tab::Drawing;
            }
            self.prefs.activate(tab);
            if e.settings.defaults.hidden_tabs.contains(&tab) {
                e.settings.defaults.hidden_tabs.retain(|t| *t != tab);
                e.settings.mark_dirty();
            }
        }
        if std::mem::take(&mut e.focus_canvas) {
            self.prefs.activate(Tab::Stage);
        }
        if let Some(before) = before
            && before != e.doc
            && !e.changed
        {
            if let Some(edit) = &mut e.pixels {
                edit.follow_transform(&before, &e.doc);
            }
            if !e.preview.drag_active || !e.preview.drag_recorded {
                if e.history.len() >= 32 {
                    e.history.remove(0);
                }
                e.history.push(before);
                e.preview.drag_recorded = e.preview.drag_active;
            }
            e.future.clear();
        }
        e.preview
            .finish_input(ui.input(|i| i.pointer.primary_down()));
        e.settings_window(ui, frame, &mut self.prefs);
        e.quick_text_window(ui);
        e.rehearsal_window(ui);
        e.stream.finish_frame();
        e.profile_dialog(ui);
        e.confirm(ui, self.prefs.scenes_active());
        e.import_report(ui);
        e.panel_memory(ui);
        e.autosave_profile(ui.ctx());
        let football_changed = self.prefs.football != e.live_match.options;
        if football_changed {
            e.live_match.apply();
            self.prefs.football = e.live_match.options.clone();
        }
        if football_changed
            || ((self.prefs.audio != e.audio.options
                || self.prefs.stream != e.stream.rules
                || self.prefs.archive != e.archive.playback)
                && !ui.input(|i| i.pointer.any_down())
                && !ui.ctx().egui_wants_keyboard_input())
        {
            self.prefs.audio = e.audio.options.clone();
            self.prefs.stream = e.stream.rules.clone();
            self.prefs.archive = e.archive.playback.clone();
            if e.profiles.owns_lock()
                && let Err(err) = self.prefs.save()
            {
                e.message = err.to_string();
            }
        }
        if e.busy() || e.snapshot.playing || e.preview.active {
            if e.settings.defaults.smooth_repaint && ui.input(|i| i.focused) {
                ui.ctx().request_repaint();
            } else {
                ui.ctx().request_repaint_after(Duration::from_secs_f64(
                    1. / f64::from(e.settings.defaults.preview_fps),
                ));
            }
        }
        self.request_update_restart(ui.ctx());
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.editor.settings.hotkeys.stop();
        self.editor.deck = Default::default();
        self.editor
            .player
            .shutdown(self.editor.settings.defaults.keep_slots);
        self.capture_preferences();
        if self.editor.profiles.owns_lock()
            && let Err(e) = self.prefs.save()
        {
            eprintln!("{e}");
        }
    }
}

impl Studio {
    fn capture_preferences(&mut self) {
        self.prefs.stream = self.editor.stream.rules.clone();
        self.prefs.archive = self.editor.archive.playback.clone();
        self.prefs.audio = self.editor.audio.options.clone();
        self.prefs.editor = self.editor.settings.defaults.clone();
        self.prefs.editor.bounds = self.editor.preview.bounds;
        self.prefs.language = self.editor.lang.choice;
        self.prefs.grid = self.editor.grid;
        self.prefs.spacing = self.editor.preview.leds.spacing;
    }
}
