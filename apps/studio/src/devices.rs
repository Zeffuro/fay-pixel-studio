mod bluetooth;
mod calibration;
mod controls;
#[cfg(test)]
mod encoding;
mod memory;
mod profiles;
pub(crate) use profiles::PanelProfile;
mod recovery;
mod setup;
mod wall;
use crate::{Editor, held::Request, startup::Startup};
use anyhow::{Result, ensure};
use bluetooth::Connection;
pub(crate) use bluetooth::transfer_picker;
use eframe::egui::{self, Ui};
use memory::Delivery;
use pixel_core::Registry;
use pixel_outputs::{Output, VirtualOutput};
use pixel_show::{Project, playback::SlotPlan};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};

type Devices = Vec<(String, String)>;
type Connected = (Project, Route, Vec<Connection>);
enum Route {
    Clips(Box<dyn pixel_outputs::ClipOutput>, Option<SlotPlan>),
    Stream(Vec<Box<dyn Output>>),
}

enum Insert {
    Schedule(pixel_show::playback::ScheduleRun),
    Alert(Box<crate::stream::IdleRequest>),
}

#[derive(Default)]
pub struct DevicesUi {
    calibration: Option<calibration::Guide>,
    setup: Option<setup::Wizard>,
    devices: Devices,
    scan: Option<JoinHandle<Result<Devices>>>,
    connect: Option<JoinHandle<Result<Connected>>>,
    connections: Vec<Connection>,
    pending_scene: Option<Request>,
    pending_source: Option<Project>,
    pending_rotation: bool,
    pending_insert: Option<Insert>,
    restart: Option<(Project, Option<(Project, bool)>)>,
    cancelled: Arc<AtomicBool>,
    disconnect: Option<JoinHandle<()>>,
    controls: controls::Controls,
    selected_panel: usize,
    pub startup: Startup,
    pub live: bool,
    pub(super) recovery: recovery::Recovery,
    confirm: Option<(String, u8)>,
}

impl DevicesUi {
    pub(crate) fn support_panels(
        &self,
    ) -> impl Iterator<
        Item = (
            pixel_bk_light::ble::PanelInfo,
            pixel_bk_light::ble::Writes,
            bool,
        ),
    > + '_ {
        self.connections
            .iter()
            .map(|c| (c.info, c.writes, c.fallback))
    }

    pub fn uploading_slot(&self) -> Option<pixel_bk_light::ble::UploadState> {
        self.connections.first()?.progress.current()
    }

    pub(crate) fn connected_at(&self, route: usize) -> Option<&pixel_outputs::Panel> {
        self.connections
            .iter()
            .find(|c| self.live && c.route == route)
            .map(|c| &c.panel)
    }

    pub(crate) fn setup_open(&self) -> bool {
        self.setup.is_some()
    }

    pub fn connecting_drawing(&self) -> bool {
        self.pending_scene.as_ref().is_some_and(Request::is_drawing)
    }

    pub fn cancel(&mut self) {
        self.recovery.clear();
        self.pending_insert = None;
        self.restart = None;
        self.pending_scene = None;
        self.pending_source = None;
        self.pending_rotation = false;
        self.controls.cancel();
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn cancel_rotation(&mut self) {
        if self.pending_rotation || matches!(self.restart, Some((_, Some((_, false))))) {
            self.cancel();
        }
    }

    pub fn cancel_insert(&mut self) {
        if matches!(self.pending_insert, Some(Insert::Schedule(_))) {
            self.cancel();
        }
    }
}

impl Drop for DevicesUi {
    fn drop(&mut self) {
        self.cancel();
        if let Some(job) = self.connect.take() {
            let _ = job.join();
        }
        if let Some(job) = self.disconnect.take() {
            let _ = job.join();
        }
        if let Some(job) = self.scan.take() {
            let _ = job.join();
        }
        let _ = self.controls.join();
    }
}

fn open(
    project: Project,
    mut prefs: Startup,
    registry: &Registry,
    cancelled: &AtomicBool,
    alerts: Vec<pixel_show::playback::Interrupt>,
    temporary: bool,
    idle_alert: bool,
) -> Result<Connected> {
    let wall = wall::output_wall(&project)?;
    let mut alerts = alerts;
    let mut bank = match project.panels.as_slice() {
        [panel] if !prefs.stream && !idle_alert && prefs.capacity(&panel.address) > 0 => {
            Some(pixel_bk_light::memory::Memory::open(
                &Startup::memory_dir()?,
                &panel.address,
                prefs.capacity(&panel.address),
            )?)
        }
        _ => None,
    };
    let mut outputs: Vec<Box<dyn Output>> = Vec::new();
    let mut connections = Vec::new();
    for (route, panel) in wall.panels().iter().enumerate() {
        ensure!(!cancelled.load(Ordering::Acquire), "Cancelled");
        if panel.address.trim().is_empty() {
            outputs.push(Box::new(VirtualOutput::default()));
        } else {
            let display = pixel_bk_light::ble::Display::connect_with(
                &panel.address,
                prefs.transfer,
                cancelled,
            )
            .map_err(recovery::connect_error)?;
            let info = display.info();
            prefs.observe(&panel.address, info);
            let display = display
                .with_slot_delay(prefs.slot_delay(&panel.address))
                .with_live_return(
                    prefs
                        .direct_returns
                        .get(&panel.address.trim().to_ascii_uppercase())
                        .copied(),
                )
                .with_handoff(
                    prefs
                        .handoff_ms
                        .get(&panel.address.trim().to_ascii_uppercase())
                        .copied(),
                )
                .with_rhythm_return(prefs.rhythm_return(&panel.address));
            ensure!(
                info.dimensions() == Some((panel.width, panel.height)),
                "Panel dimensions do not match the selected display"
            );
            ensure!(!cancelled.load(Ordering::Acquire), "Cancelled");
            let delivery = if project.panels.len() != 1 || prefs.stream {
                Delivery::Stream
            } else if temporary {
                Delivery::Temporary
            } else {
                memory::choose_locked(
                    &project,
                    registry,
                    &prefs,
                    cancelled,
                    std::mem::take(&mut alerts),
                    |_, _| {
                        bank.take()
                            .ok_or_else(|| anyhow::anyhow!("Panel memory unavailable"))
                    },
                )?
            };
            let (display, plan) = match delivery {
                Delivery::Stored(plan, memory) => {
                    let display = match memory {
                        Some(bank) => display.with_memory(*bank),
                        None => display,
                    };
                    (display, Some(Some(plan)))
                }
                Delivery::Temporary => {
                    let display = match bank.take() {
                        Some(bank) if !prefs.refresh_slots(&panel.address) => {
                            display.with_memory(bank)
                        }
                        _ => display,
                    };
                    (display, Some(None))
                }
                Delivery::Stream => (display, None),
            };
            connections.push(Connection {
                route,
                panel: panel.clone(),
                info,
                fallback: display.confirming_slots(),
                writes: display.writes(),
                progress: display.progress(),
                handoff: display.handoff(),
            });
            if let Some(plan) = plan {
                return Ok((project, Route::Clips(Box::new(display), plan), connections));
            }
            if prefs.stream && prefs.raw_rgb && info.family == 0x83 {
                outputs.push(Box::new(controls::RgbStream::new(display)));
            } else {
                outputs.push(Box::new(display));
            }
        }
    }
    Ok((project, Route::Stream(outputs), connections))
}

impl Editor {
    pub fn has_display(&self) -> bool {
        self.doc.panels.iter().any(|p| !p.address.trim().is_empty())
    }

    pub fn led_ready(&self) -> bool {
        self.has_display()
            && !self.doc.playlist().items.is_empty()
            && wall::output_wall(&self.doc).is_ok()
    }

    pub fn request_playlist(&mut self) {
        if self.busy() || !self.led_ready() {
            return;
        }
        if let Err(e) = self.doc.sequence() {
            self.message = e.to_string();
        } else if self.player.status().playing {
            self.devices.restart = Some((self.doc.clone(), None));
            self.player.stop();
        } else {
            self.play_on_display();
        }
    }

    pub fn connect_scene(&mut self, scene: Request) {
        if !self.busy() && self.has_display() && !self.player.status().playing {
            self.connect_output(Some(scene), None, true);
        }
    }

    pub fn play_on_display(&mut self) {
        if self.busy() || !self.led_ready() || self.player.status().playing {
            return;
        }
        if let Err(e) = self.doc.sequence() {
            self.message = e.to_string();
            return;
        }
        self.connect_output(None, None, false);
    }

    pub fn play_temporary(&mut self, project: Project) -> bool {
        self.play_project(project, true)
    }

    pub fn play_project(&mut self, project: Project, temporary: bool) -> bool {
        if self.busy()
            || !self.has_display()
            || wall::output_wall(&project).is_err()
            || !project.sequence().is_ok_and(|s| !s.items().is_empty())
        {
            return false;
        }
        if self.player.status().playing {
            self.devices.restart = Some((self.doc.clone(), Some((project, temporary))));
            self.player.stop();
        } else {
            self.connect_output(None, Some(project), temporary);
        }
        true
    }

    pub fn connect_insert(&mut self, cues: Vec<pixel_show::playback::Interrupt>) {
        self.connect_run(cues.into());
    }

    pub(crate) fn connect_run(&mut self, cues: pixel_show::playback::ScheduleRun) {
        self.devices.pending_insert = Some(Insert::Schedule(cues));
        self.connect_output(None, None, true);
    }

    pub(crate) fn connect_idle_alert(&mut self, request: crate::stream::IdleRequest) {
        if self.busy() || !self.idle_allowed(&request) {
            return;
        }
        self.devices.pending_insert = Some(Insert::Alert(Box::new(request)));
        self.connect_output(None, None, true);
    }

    fn connect_output(
        &mut self,
        scene: Option<Request>,
        temporary: Option<Project>,
        transient: bool,
    ) {
        self.message.clear();
        self.devices.recovery.arm(
            &self.doc,
            scene.as_ref(),
            temporary.is_some() || self.devices.pending_insert.is_some(),
            self.devices.startup.retry_limit,
        );
        self.devices.pending_scene = scene;
        self.devices.cancelled.store(false, Ordering::Release);
        let cancelled = self.devices.cancelled.clone();
        self.devices.pending_rotation = temporary.is_some() && !transient;
        self.devices.pending_source = temporary.as_ref().map(|_| self.doc.clone());
        let doc = temporary.unwrap_or_else(|| self.doc.clone());
        let prefs = self.devices.startup.clone();
        let registry = self.registry.clone();
        let alerts = self.live_match.preload();
        let idle_alert = matches!(self.devices.pending_insert, Some(Insert::Alert(_)));
        self.devices.connect = Some(thread::spawn(move || {
            open(
                doc, prefs, &registry, &cancelled, alerts, transient, idle_alert,
            )
        }));
    }

    pub fn poll_devices(&mut self) {
        if let Some(Insert::Alert(request)) = &self.devices.pending_insert
            && !self.idle_allowed(request)
        {
            self.devices.cancel();
        }
        if self.devices.restart.is_some()
            && !self.player.status().playing
            && let Some((doc, temporary)) = self.devices.restart.take()
        {
            if !doc.same_show(&self.doc) {
                self.message = self.lang.t("project-changed");
            } else if let Some((project, transient)) = temporary {
                self.play_project(project, transient);
            } else {
                self.play_on_display();
            }
        }
        if self.devices.controls.finished() {
            self.message = match self.devices.controls.join() {
                Some(Ok(())) => self.lang.t("device-command-sent"),
                Some(Err(error)) => format!("{error:#}"),
                None => self.lang.t("error"),
            };
        }
        if self
            .devices
            .disconnect
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            let _ = self.devices.disconnect.take().unwrap().join();
        }
        if self
            .devices
            .scan
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            match self.devices.scan.take().unwrap().join() {
                Ok(Ok(list)) => {
                    if list.is_empty() {
                        self.message = self.lang.t("no-devices")
                    }
                    self.devices.devices = list;
                }
                Ok(Err(err)) => self.message = format!("{err:#}"),
                Err(_) => self.message = self.lang.t("error"),
            }
        }
        if self
            .devices
            .connect
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            let job = self.devices.connect.take().unwrap();
            let held = self.devices.pending_scene.take();
            let insert = self.devices.pending_insert.take();
            let rotation = std::mem::take(&mut self.devices.pending_rotation);
            let original = self.devices.pending_source.take();
            if self.devices.cancelled.load(Ordering::Acquire) {
                self.devices.disconnect = Some(thread::spawn(move || drop(job.join())));
                return;
            }
            match job.join() {
                Ok(Ok((project, route, _)))
                    if !original.as_ref().unwrap_or(&project).same_show(&self.doc) =>
                {
                    self.devices.disconnect = Some(thread::spawn(move || drop(route)));
                    self.message = self.lang.t("project-changed");
                }
                Ok(Ok((project, route, connections))) => {
                    let planned = matches!(route, Route::Clips(_, Some(_)));
                    if let Err(e) = self.devices.startup.remember_panels(&connections, planned) {
                        self.message = format!("{e:#}");
                    }
                    if let Some(insert) = insert {
                        let (outputs, clips) = match route {
                            Route::Clips(sink, _) => (vec![], Some(sink)),
                            Route::Stream(sinks) => (sinks, None),
                        };
                        let result = match insert {
                            Insert::Schedule(cues) => {
                                self.player.play_run(project, cues, outputs, clips)
                            }
                            Insert::Alert(request) => {
                                self.player
                                    .play_idle_alert(project, request.batch, outputs, clips)
                            }
                        };
                        match result {
                            Ok(()) => {
                                self.devices.connections = connections;
                                self.devices.live = true;
                                self.output = !self.settings.defaults.studio_mode;
                            }
                            Err(e) => self.message = e.to_string(),
                        }
                        return;
                    }
                    if let Some(request) = held {
                        let request = if request.is_drawing() {
                            let Some(edit) = &self.pixels else {
                                self.devices.disconnect = Some(thread::spawn(move || drop(route)));
                                return;
                            };
                            let wall = project.wall().map(|w| w.size()).unwrap_or((64, 16));
                            edit.drawing_request(self.lang.t("art-edit"), wall)
                        } else {
                            request
                        };
                        let scene = request.scene.clone();
                        let result = match route {
                            Route::Clips(sink, _) => {
                                self.player.play_scene_clips(project, scene, sink)
                            }
                            Route::Stream(sinks) => self.player.play_scene(project, scene, sinks),
                        };
                        match result {
                            Ok(handle) => {
                                self.held.attach(handle, request);
                                self.devices.connections = connections;
                                self.devices.live = true;
                                self.output = !self.settings.defaults.studio_mode;
                            }
                            Err(e) => self.message = e.to_string(),
                        }
                        return;
                    }
                    let prefs = &mut self.devices.startup;
                    if matches!(route, Route::Clips(_, Some(_)))
                        && prefs.north_pole_slots
                        && prefs.capacity(&prefs.address) != 0
                        && project.panels[0]
                            .address
                            .trim()
                            .eq_ignore_ascii_case(&prefs.address)
                    {
                        let mut migrated = prefs.clone();
                        migrated.north_pole_slots = false;
                        if let Err(e) = migrated.save() {
                            self.devices.disconnect = Some(thread::spawn(move || drop(route)));
                            self.message = format!("{e:#}");
                            return;
                        }
                        *prefs = migrated;
                    }
                    self.running = crate::preview::Timeline::new(&project);
                    self.insights.plan(
                        &project,
                        &self.registry,
                        match &route {
                            Route::Clips(_, plan) => {
                                Some(plan.as_ref().map_or(&[][..], SlotPlan::order))
                            }
                            Route::Stream(_) => None,
                        },
                        prefs,
                    );
                    self.running.rotation = rotation;
                    self.running.temporary = original.is_some() && !rotation;
                    let result = match route {
                        Route::Clips(sink, Some(plan)) => {
                            let plan = if self.live_match.preload().is_empty() {
                                plan.with_events(vec![])
                            } else {
                                plan
                            };
                            self.player.play_slots(project, sink, plan)
                        }
                        Route::Clips(sink, None) => self.player.play_clips(project, sink),
                        Route::Stream(sinks) => self.player.play(project, sinks),
                    };
                    if let Err(e) = result {
                        self.message = e.to_string()
                    } else {
                        self.insights.start_plan(self.player.status().playback_id);
                        self.devices.connections = connections;
                        self.devices.live = true;
                        self.output = !self.settings.defaults.studio_mode;
                    }
                }
                Ok(Err(err)) => {
                    self.message = format!("{err:#}");
                    self.insights.record_error(&self.message);
                    if recovery::is_connect_error(&err) {
                        self.devices.recovery.fail(std::time::Instant::now());
                    }
                }
                Err(_) => self.message = self.lang.t("error"),
            }
        }
    }

    pub fn connecting(&self) -> bool {
        self.devices.connect.is_some()
            || self.devices.restart.is_some()
            || self.devices.recovery.waiting()
    }
    pub fn busy(&self) -> bool {
        self.connecting()
            || self.devices.setup.is_some()
            || self.devices.scan.is_some()
            || self.devices.disconnect.is_some()
            || self.devices.controls.busy()
    }
    pub fn displays(&mut self, ui: &mut Ui) {
        if ui.button(self.lang.t("diagnostics-title")).clicked() {
            self.open_diagnostics();
        }
        self.calibration_ui(ui);
        let old = self.devices.startup.clone();
        let mut start = false;
        let t = |key| self.lang.t(key);
        ui.colored_label(crate::theme::accent(ui), self.profiles.title());
        if self.snapshot.playing {
            ui.weak(t("wall-stop"));
        }
        ui.add_enabled_ui(!self.busy() && !self.snapshot.playing, |ui| {
            if wall::show(ui, &self.lang, &mut self.doc, &mut self.devices) {
                self.message.clear();
                self.devices.scan = Some(thread::spawn(pixel_bk_light::ble::scan));
            }
        });
        ui.separator();
        let startup = &mut self.devices.startup;
        ui.horizontal_wrapped(|ui| {
            ui.label(t("reconnect-limit"));
            ui.add_enabled(
                !self.snapshot.playing
                    && !self.devices.recovery.waiting()
                    && self.devices.connect.is_none(),
                egui::DragValue::new(&mut startup.retry_limit).range(0..=8),
            );
        });
        ui.add_enabled_ui(!startup.address.is_empty(), |ui| {
            ui.checkbox(&mut startup.autoplay, t("autoplay"));
        });
        if let [panel] = self.doc.panels.as_slice()
            && (panel.width, panel.height) == (64, 16)
            && !panel.address.trim().is_empty()
            && startup.address != panel.address.trim()
            && ui.button(t("remember")).clicked()
        {
            startup.address = panel.address.trim().to_owned();
            startup.north_pole_slots = false;
        }
        if !startup.address.is_empty() && ui.small_button(t("forget")).clicked() {
            startup.address.clear();
            startup.autoplay = false;
            startup.north_pole_slots = false;
        }
        ui.separator();
        self.memory_controls(ui);
        self.panel_profile(ui);
        if self.devices.live && self.snapshot.playing {
            for connection in &self.devices.connections {
                connection.show(ui, &self.lang);
            }
        }
        ui.separator();
        let t = |key| self.lang.t(key);
        let ready = self.led_ready();
        ui.add_enabled_ui(!self.busy() && !self.snapshot.playing, |ui| {
            ui.label(t("transfer-mode"));
            transfer_picker(ui, &self.lang, &mut self.devices.startup.transfer);
            if self.devices.startup.transfer == pixel_bk_light::ble::Transfer::Auto {
                ui.weak(t("transfer-hint"));
            }
            if let [panel] = self.doc.panels.as_slice()
                && (panel.width, panel.height) == (64, 16)
                && !panel.address.trim().is_empty()
                && !self.devices.startup.stream
            {
                bluetooth::rhythm_picker(ui, &self.lang, &mut self.devices.startup, &panel.address);
                recovery::return_picker(ui, &self.lang, &mut self.devices.startup, &panel.address);
            }
            if self.doc.panels.len() == 1 {
                ui.checkbox(&mut self.devices.startup.stream, t("stream-frames"))
                    .on_hover_text(t("stream-hint"));
                if self.devices.startup.stream
                    && (self.doc.panels[0].width, self.doc.panels[0].height) == (64, 16)
                {
                    ui.checkbox(&mut self.devices.startup.raw_rgb, t("raw-rgb"))
                        .on_hover_text(t("raw-rgb-hint"));
                }
            }
            if let [panel] = self.doc.panels.as_slice()
                && !panel.address.trim().is_empty()
                && (panel.width, panel.height) == (64, 16)
            {
                self.devices
                    .controls
                    .show(ui, &self.lang, panel, self.devices.startup.transfer);
            }
            ui.separator();
            if ui
                .add_enabled(ready, egui::Button::new(t("connect")))
                .clicked()
            {
                start = true;
            }
        });
        if self.busy() {
            ui.spinner();
            if self.devices.controls.busy() && ui.button(t("cancel")).clicked() {
                self.devices.controls.cancel();
            }
            ui.label(t(if self.devices.controls.busy() {
                "device-sending"
            } else if self.connecting() {
                "connecting"
            } else {
                "scanning"
            }));
        }
        if old != self.devices.startup
            && let Err(e) = self.devices.startup.save()
        {
            self.devices.startup = old;
            self.message = format!("{e:#}");
        }
        if start {
            self.play_on_display();
        }
    }
}
