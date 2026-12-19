use super::{Alerts, Rule, provider, rich, route};
use eframe::egui::{self, Color32, TextureHandle, Ui};
use pixel_stream::{
    Kind,
    emotes::{Icon, Lookup},
};
use std::{sync::Arc, time::Duration};

struct Sprite {
    icon: Arc<Icon>,
    frame: usize,
    texture: TextureHandle,
    used: bool,
}

#[derive(Default)]
pub(super) struct Icons(Vec<Sprite>);

fn frame_at(icon: &Icon, elapsed: u64) -> usize {
    let cycle: u64 = icon.frames.iter().map(|(ms, _)| u64::from(*ms)).sum();
    let mut time = elapsed % cycle.max(1);
    icon.frames
        .iter()
        .position(|(ms, _)| {
            if time < u64::from(*ms) {
                return true;
            }
            time -= u64::from(*ms);
            false
        })
        .unwrap_or(0)
}

impl Icons {
    fn show(&mut self, ui: &mut Ui, icon: Arc<Icon>, code: &str) -> bool {
        let frame = frame_at(&icon, ui.input(|i| (i.time * 1000.) as u64));
        let image = || egui::ColorImage::from_rgba_unmultiplied([16, 16], &icon.frames[frame].1);
        let options = egui::TextureOptions::LINEAR;
        let sprite = if let Some(s) = self.0.iter_mut().find(|s| Arc::ptr_eq(&s.icon, &icon)) {
            if s.frame != frame {
                s.texture.set(image(), options);
                s.frame = frame;
            }
            s
        } else {
            if self.0.len() >= 64 {
                return false;
            }
            let texture = ui.ctx().load_texture("recent-emote", image(), options);
            self.0.push(Sprite {
                icon,
                frame,
                texture,
                used: true,
            });
            self.0.last_mut().unwrap()
        };
        sprite.used = true;
        if sprite.icon.frames.len() > 1 {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        ui.image((sprite.texture.id(), egui::vec2(18., 18.)))
            .on_hover_text(code);
        true
    }
}

impl Alerts {
    pub(super) fn recent_ui(&mut self, ui: &mut Ui) {
        let fallback = Rule::default();
        for sprite in &mut self.icons.0 {
            sprite.used = false;
        }
        for e in self.recent.iter().take(6) {
            let rule = self
                .rules
                .get(&route(e.provider, e.kind))
                .unwrap_or(&fallback);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                ui.weak(format!("{} /", provider(e.provider)));
                let mut name = egui::RichText::new(&e.name);
                if e.kind == Kind::Chat && rule.viewer_colors {
                    let [r, g, b] = rich::nickname(e);
                    name = name.color(Color32::from_rgb(r, g, b));
                }
                ui.add(egui::Label::new(name).truncate());
                if e.message.is_empty() {
                    ui.label(format!("{} {}", e.amount, e.currency));
                } else if e.kind != Kind::Chat {
                    ui.add(egui::Label::new(&e.message).truncate());
                } else {
                    for word in e.message.split_whitespace() {
                        if ui.available_width() < 22. {
                            break;
                        }
                        match rich::lookup(e, rule, &mut self.emotes, word) {
                            Lookup::Ready(icon) => {
                                if self.icons.show(ui, icon, word) {
                                    continue;
                                }
                            }
                            Lookup::Pending => {
                                ui.ctx().request_repaint_after(Duration::from_millis(150))
                            }
                            Lookup::Missing => {}
                        }
                        ui.add(egui::Label::new(word).truncate());
                    }
                }
            })
            .response
            .on_hover_text(format!("{}  {}", e.name, e.message));
        }
        self.icons.0.retain(|s| s.used);
    }
}

#[test]
fn animation_respects_frame_duration_and_loops() {
    let icon = Icon {
        frames: vec![(80, vec![]), (120, vec![])],
    };
    assert_eq!(
        [0, 79, 80, 199, 200].map(|t| frame_at(&icon, t)),
        [0, 0, 1, 1, 0]
    );
}
