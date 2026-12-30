use crate::Editor;
use crate::startup::{Startup, north_pole};
use anyhow::{Result, ensure};
use eframe::egui::{self, Ui};
use pixel_bk_light::{
    animation::encode,
    memory::{Fingerprint, Memory},
};
use pixel_core::{PreparedScene, Registry};
use pixel_outputs::{Wall, WireFrame};
use pixel_show::{
    Project,
    playback::{Interrupt, SlotPlan},
    sample,
};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) enum Delivery {
    Stream,
    Temporary,
    Stored(SlotPlan, Option<Box<Memory>>),
}

type Frames = Vec<(WireFrame, u16)>;
const MAX_CANDIDATES: usize = 64;

#[cfg(test)]
mod tests;

struct Batch {
    live: Vec<usize>,
    indices: Vec<usize>,
    count: usize,
    keys: Vec<Fingerprint>,
    frames: HashMap<Fingerprint, Frames>,
    partial: bool,
}

#[derive(Clone, Copy)]
enum Candidate {
    Live,
    Program,
    Banner,
    Temporary,
    Clip(Fingerprint),
}

fn native(wall: &Wall, scene: &PreparedScene, ms: u64) -> bool {
    wall.size() == (64, 16)
        && (wall.timed_text(scene, Some(ms)).is_some()
            || wall
                .panel_program(scene)
                .is_some_and(|p| pixel_bk_light::stock_program(&p)))
}

impl Batch {
    fn render(doc: &Project, registry: &Registry, cancelled: &AtomicBool) -> Result<Option<Self>> {
        let wall = doc.wall()?;
        let sequence = doc.sequence()?;
        let mut batch = Self {
            live: vec![],
            indices: vec![],
            count: sequence.items().len(),
            keys: vec![],
            frames: HashMap::new(),
            partial: false,
        };
        let mut programs = 0;
        let mut banner = false;
        let mut candidates = HashMap::new();
        for (index, item) in sequence.items().iter().enumerate() {
            ensure!(!cancelled.load(Ordering::Acquire), "Cancelled");
            let id = (item.scene_id.as_str(), item.duration_ms);
            let candidate = if let Some(&known) = candidates.get(&id) {
                known
            } else if candidates.len() >= MAX_CANDIDATES {
                batch.partial = true;
                continue;
            } else {
                let scene = doc.prepare(registry, &item.scene_id)?;
                let candidate = batch.sample(&scene, &wall, item.duration_ms)?;
                candidates.insert(id, candidate);
                candidate
            };
            match candidate {
                Candidate::Live => batch.live.push(index),
                Candidate::Program => programs += 1,
                Candidate::Banner => banner = true,
                Candidate::Temporary => (),
                Candidate::Clip(key) => {
                    batch.indices.push(index);
                    batch.keys.push(key);
                }
            }
        }
        Ok(
            (batch.partial || banner || programs == batch.count || !batch.keys.is_empty())
                .then_some(batch),
        )
    }

    fn sample(&mut self, scene: &PreparedScene, wall: &Wall, ms: u64) -> Result<Candidate> {
        if native(wall, scene, ms) {
            if scene.native_text().is_some_and(|run| run.has_images()) {
                return Ok(Candidate::Banner);
            }
            return Ok(Candidate::Program);
        }
        if scene.requires_live_input() {
            return Ok(Candidate::Live);
        }
        if scene.holds_last_frame() || !(10..=10_000).contains(&ms) || !ms.is_multiple_of(10) {
            return Ok(Candidate::Temporary);
        }
        let mut frames = sample(scene, wall, ms)?;
        if let [(frame, ticks)] = frames.as_slice() {
            let Some(pair) = pixel_bk_light::animation::timed_still(frame, *ticks) else {
                return Ok(Candidate::Temporary);
            };
            frames = pair.into();
        }
        let Ok(upload) = encode(&frames) else {
            return Ok(Candidate::Temporary);
        };
        let key = Fingerprint::of(&upload);
        if self.frames.len() < 10 {
            self.frames.entry(key).or_insert(frames);
        }
        Ok(Candidate::Clip(key))
    }

    fn plan(mut self, memory: &Memory, alerts: Vec<(Fingerprint, Frames)>) -> Option<SlotPlan> {
        let keys: Vec<_> = alerts.iter().map(|(key, _)| *key).collect();
        let (layout, reserved) = memory.allocate_loop(&self.keys, &keys, self.partial);
        if layout.order.iter().all(|&slot| slot == 0) {
            return None;
        }
        let events = reserved
            .into_iter()
            .zip(alerts)
            .map(|((slot, write), (_, frames))| (slot, write.then_some(frames)))
            .collect();
        let mut updates = Vec::new();
        for i in layout.changes {
            updates.push((self.indices[i], self.frames.remove(&self.keys[i])?));
        }
        if self.indices.len() == self.count && !layout.order.contains(&0) {
            return Some(SlotPlan::sync(layout.order, updates).with_events(events));
        }
        let mut order = vec![None; self.count];
        for (index, slot) in self.indices.into_iter().zip(layout.order) {
            order[index] = (slot != 0).then_some(slot);
        }
        Some(
            SlotPlan::mixed(order, updates)
                .with_live_frames(self.live)
                .with_events(events),
        )
    }
}

#[cfg(test)]
pub(super) fn choose(
    doc: &Project,
    registry: &Registry,
    prefs: &Startup,
    cancelled: &AtomicBool,
    alerts: Vec<Interrupt>,
) -> Result<Delivery> {
    choose_at(doc, registry, prefs, cancelled, alerts, Startup::memory_dir)
}

#[cfg(test)]
fn choose_at(
    doc: &Project,
    registry: &Registry,
    prefs: &Startup,
    cancelled: &AtomicBool,
    alerts: Vec<Interrupt>,
    memory_dir: impl FnOnce() -> Result<std::path::PathBuf>,
) -> Result<Delivery> {
    choose_locked(
        doc,
        registry,
        prefs,
        cancelled,
        alerts,
        |address, capacity| Memory::open(&memory_dir()?, address, capacity),
    )
}

pub(super) fn choose_locked(
    doc: &Project,
    registry: &Registry,
    prefs: &Startup,
    cancelled: &AtomicBool,
    alerts: Vec<Interrupt>,
    bank: impl FnOnce(&str, u8) -> Result<Memory>,
) -> Result<Delivery> {
    let [panel] = doc.panels.as_slice() else {
        return Ok(Delivery::Stream);
    };
    if prefs.stream || panel.address.trim().is_empty() {
        return Ok(Delivery::Stream);
    }
    let sequence = doc.sequence()?;
    let wall = doc.wall()?;
    if doc.playlist().transition.active() {
        return Ok(Delivery::Temporary);
    }
    let eligible = sequence.looped() && !sequence.items().is_empty();
    let capacity = prefs.capacity(&panel.address);
    let legacy =
        prefs.north_pole_slots && panel.address.trim().eq_ignore_ascii_case(&prefs.address);
    if !eligible || capacity == 0 {
        if legacy && eligible && north_pole().is_ok_and(|sample| prefs.same_show(sample, doc)) {
            return Ok(Delivery::Stored(SlotPlan::recall((1..=6).collect()), None));
        }
        let mut seen = HashSet::new();
        for cue in sequence.items() {
            ensure!(!cancelled.load(Ordering::Acquire), "Cancelled");
            if seen.insert(&cue.scene_id)
                && doc.scenes[&cue.scene_id].layers.iter().any(|layer| {
                    layer.is_visible()
                        && (layer.component_id().is_some() || registry.is_live_layer(layer))
                })
            {
                let scene = doc.prepare(registry, &cue.scene_id)?;
                if scene.requires_live_input()
                    && (wall.size() != (64, 16)
                        || !wall
                            .panel_program(&scene)
                            .is_some_and(|p| pixel_bk_light::stock_program(&p)))
                {
                    return Ok(Delivery::Stream);
                }
            }
        }
        return Ok(Delivery::Temporary);
    }
    ensure!(
        matches!((panel.width, panel.height), (64, 16) | (32, 32)),
        "Unsupported BK-Light size"
    );
    let Some(batch) = Batch::render(doc, registry, cancelled)? else {
        return Ok(Delivery::Stream);
    };
    if batch.keys.is_empty() {
        return Ok(Delivery::Temporary);
    }
    let mut memory = bank(&panel.address, capacity)?;
    if prefs.refresh_slots(&panel.address) {
        memory.forget_after(0)?;
    } else if legacy
        && memory.is_new()?
        && let Ok(sample) = north_pole()
    {
        if batch.indices.len() == batch.count && prefs.same_show(sample.clone(), doc) {
            memory.seed_once(&batch.keys)?;
        } else if let Some(original) = Batch::render(&sample, registry, cancelled)? {
            memory.seed_once(&original.keys)?;
        }
    }
    let events = prepare_events(&wall, registry, alerts, capacity, cancelled)?;
    Ok(match batch.plan(&memory, events) {
        Some(plan) => Delivery::Stored(plan, Some(Box::new(memory))),
        None => Delivery::Temporary,
    })
}

fn prepare_events(
    wall: &Wall,
    registry: &Registry,
    alerts: Vec<Interrupt>,
    capacity: u8,
    cancelled: &AtomicBool,
) -> Result<Vec<(Fingerprint, Frames)>> {
    let mut events = Vec::new();
    for alert in alerts
        .into_iter()
        .take(usize::from(capacity.saturating_sub(1)))
    {
        ensure!(!cancelled.load(Ordering::Acquire), "Cancelled");
        let scene = alert.scene.prepare(registry, wall.size())?;
        if scene.requires_live_input()
            || scene.holds_last_frame()
            || native(wall, &scene, alert.duration_ms)
            || !(10..=10_000).contains(&alert.duration_ms)
        {
            break;
        }
        let frames = sample(&scene, wall, alert.duration_ms)?;
        let Ok(upload) = encode(&frames) else { break };
        let key = Fingerprint::of(&upload);
        if events.iter().any(|(other, _)| *other == key) {
            break;
        }
        events.push((key, frames));
    }
    Ok(events)
}

fn slot_hint(doc: &Project, prefs: &Startup) -> &'static str {
    let [panel] = doc.panels.as_slice() else {
        return "slot-display";
    };
    if panel.address.trim().is_empty() {
        "slot-display"
    } else if prefs.stream {
        "slot-stream"
    } else if doc.playlist().transition.active() {
        "scene-transition-hint"
    } else if prefs.capacity(&panel.address) == 0 {
        "slot-assign"
    } else if !doc.playlist().looped {
        "slot-loop"
    } else {
        "slot-requirements"
    }
}

impl Editor {
    pub(super) fn memory_controls(&mut self, ui: &mut Ui) {
        let t = |key| self.lang.t(key);
        ui.strong(t("panel-memory"));
        let prefs = &self.devices.startup;
        let hint = slot_hint(&self.doc, prefs);
        let [panel] = self.doc.panels.as_slice() else {
            ui.weak(t(hint));
            return;
        };
        let address = panel.address.trim().to_ascii_uppercase();
        let count = prefs.capacity(&address);
        let legacy = prefs.north_pole_slots && address.eq_ignore_ascii_case(&prefs.address);
        if self.devices.live && self.snapshot.slots_confirmed {
            let mut order = self
                .snapshot
                .slot_order
                .iter()
                .take(10)
                .map(|n| {
                    if *n == 0 {
                        t("slot-temporary")
                    } else {
                        n.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            if self.snapshot.slot_order.len() > 10 {
                order.push_str(&format!(" … (+{})", self.snapshot.slot_order.len() - 10));
            }
            ui.colored_label(crate::theme::accent(ui), order);
            for slot in &self.snapshot.event_slots {
                ui.label(format!("{}  {slot}", t("event-slot")));
            }
            let mut args = fluent_bundle::FluentArgs::new();
            args.set("written", self.snapshot.slot_writes);
            args.set(
                "reused",
                self.snapshot.slot_count - self.snapshot.slot_writes,
            );
            ui.label(self.lang.format("slot-statistics", Some(&args)));
        }
        if count > 0 {
            ui.label(format!("{}  1–{count}", t("slot-auto")));
            if count < 10 {
                ui.weak(format!("{}  {}–10", t("slot-reserved"), count + 1));
            }
        } else if legacy {
            ui.label(t("slot-legacy"));
        } else {
            ui.weak(t("hardware-note"));
        }
        ui.label(t(hint));
        if ui
            .add_enabled(
                !address.is_empty() && !self.connecting() && !self.pending_writes(),
                egui::Button::new(t("store-playlist")),
            )
            .on_hover_text(t("slot-assign"))
            .clicked()
        {
            self.devices.confirm = Some((address.clone(), if count == 0 { 10 } else { count }));
        }
    }

    fn pending_writes(&self) -> bool {
        self.snapshot.playing && self.snapshot.slot_writes > 0 && !self.snapshot.slots_confirmed
    }

    pub fn panel_memory(&mut self, ui: &mut Ui) {
        let Some((address, mut count)) = self.devices.confirm.clone() else {
            return;
        };
        if !matches!(&self.doc.panels[..], [p] if p.address.trim().eq_ignore_ascii_case(&address))
            || self.busy()
            || self.pending_writes()
        {
            self.devices.confirm = None;
            return;
        }
        let t = |key| self.lang.t(key);
        let prefs = &self.devices.startup;
        let managed = prefs.capacity(&address) != 0
            || (prefs.north_pole_slots && address.eq_ignore_ascii_case(&prefs.address));
        let mut accept = false;
        let mut disable = false;
        let mut forget = false;
        let mut cancel = false;
        let modal = egui::Modal::new("slot-manager".into()).show(ui.ctx(), |ui| {
            let size = ui.ctx().content_rect().size();
            ui.set_width((size.x - 40.).clamp(240., 410.));
            egui::ScrollArea::vertical()
                .max_height((size.y - 40.).max(140.))
                .show(ui, |ui| {
                    ui.heading(t("panel-memory"));
                    ui.strong(&address);
                    ui.label(t("slot-assign"));
                    ui.weak(t("slot-requirements"));
                    let in_use = self.snapshot.playing && prefs.capacity(&address) > 0;
                    let label = ui.label(t("slot-capacity"));
                    ui.add_enabled(!in_use, egui::Slider::new(&mut count, 1..=10))
                        .labelled_by(label.id);
                    if in_use {
                        ui.weak(t("slot-stop"));
                    }
                    let mut args = fluent_bundle::FluentArgs::new();
                    args.set("count", count);
                    ui.label(self.lang.format("slot-warning", Some(&args)));
                    if prefs.stream {
                        ui.label(t("slot-stream-reset"));
                    }
                    if managed {
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            disable = ui
                                .add_enabled(!in_use, egui::Button::new(t("disable-slots")))
                                .clicked();
                            forget = ui
                                .add_enabled(
                                    !self.snapshot.playing,
                                    egui::Button::new(t("forget-slots")),
                                )
                                .on_hover_text(t("forget-hint"))
                                .clicked();
                        });
                    }
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        cancel = ui.button(t("cancel")).clicked();
                        accept = ui.button(t("overwrite-slots")).clicked();
                    });
                });
        });
        if accept || disable || forget {
            self.devices.confirm = None;
            let mut next = prefs.clone();
            let result = (|| -> Result<()> {
                let capacity = prefs.capacity(&address);
                if capacity > 0 && (forget || disable || capacity > count) {
                    Memory::open(&Startup::memory_dir()?, &address, capacity)?
                        .forget_after(if forget || disable { 0 } else { count })?;
                }
                if disable {
                    next.managed_slots.remove(&address);
                    if let Some(profile) = next.panel_profiles.get_mut(&address) {
                        profile.refresh = false;
                        profile.shared = false;
                    }
                } else if accept {
                    next.managed_slots.insert(address.clone(), count);
                    next.stream = false;
                }
                if (forget || disable) && address.eq_ignore_ascii_case(&next.address) {
                    next.north_pole_slots = false;
                }
                next.save()
            })();
            match result {
                Ok(()) => self.devices.startup = next,
                Err(e) => self.message = format!("{e:#}"),
            }
        } else if cancel || modal.should_close() {
            self.devices.confirm = None;
        } else {
            self.devices.confirm = Some((address, count));
        }
    }
}
