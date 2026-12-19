use super::{Devices, DevicesUi};
use crate::{i18n::I18n, theme};
use anyhow::{Result, ensure};
use eframe::egui::{self, Align2, FontId, Rect, Sense, Ui, vec2};
use pixel_outputs::{Panel, Wall};
use pixel_show::Project;

const POSITIONS: [&str; 4] = [
    "wall-top-left",
    "wall-top-right",
    "wall-bottom-left",
    "wall-bottom-right",
];

pub(super) fn output_wall(project: &Project) -> Result<Wall> {
    let wall = project.wall()?;
    for p in wall.panels() {
        ensure!(
            p.address.trim().is_empty() || matches!((p.width, p.height), (64, 16) | (32, 32)),
            "Unsupported BK-Light size"
        );
    }
    Ok(wall)
}

fn hidden_by_crop(doc: &Project, (w, h): (u32, u32)) -> Option<&str> {
    doc.scenes
        .values()
        .find(|scene| {
            scene.layers.iter().any(|layer| {
                let [l, t, r, b] = layer.crop;
                layer.visible
                    && layer.size.is_none()
                    && (l.saturating_add(r) >= w || t.saturating_add(b) >= h)
            })
        })
        .map(|scene| scene.name.as_str())
}

fn add(panels: &[Panel], selected: usize) -> Result<Vec<Panel>> {
    let template = &panels[selected];
    let slot = (0..4)
        .find(|s| !panels.iter().any(|p| p.slot == *s))
        .ok_or_else(|| anyhow::anyhow!("Choose one to four displays"))?;
    let mut next = panels.to_vec();
    let mut panel = Panel::new(
        format!("display-{slot}"),
        slot,
        template.width,
        template.height,
    );
    panel.rotation = template.rotation;
    let mut serial = slot;
    while panels
        .iter()
        .any(|p| p.id == panel.id || p.name == panel.name)
    {
        serial += 1;
        panel.id = format!("display-{serial}");
        panel.name = format!("Panel {}", serial + 1);
    }
    next.push(panel);
    validate(next)
}

fn place(panels: &[Panel], selected: usize, slot: u8) -> Result<Vec<Panel>> {
    let wall = Wall::new(panels.to_vec()).map_err(anyhow::Error::msg)?;
    let moved = wall
        .moved(&panels[selected].id, slot)
        .map_err(anyhow::Error::msg)?;
    pixel_core::validate_size(moved.size())?;
    let mut next = panels.to_vec();
    for panel in &mut next {
        panel.slot = moved
            .panels()
            .iter()
            .find(|p| p.id == panel.id)
            .unwrap()
            .slot;
    }
    Ok(next)
}

fn arrange_pair(panels: &[Panel], vertical: bool) -> Result<Vec<Panel>> {
    let mut next = panels.to_vec();
    let [a, b] = next.as_mut_slice() else {
        anyhow::bail!("Choose two displays")
    };
    let (first, second) = if a.slot < b.slot { (a, b) } else { (b, a) };
    first.slot = 0;
    second.slot = if vertical { 2 } else { 1 };
    validate(next)
}

fn validate(panels: Vec<Panel>) -> Result<Vec<Panel>> {
    let wall = Wall::new(panels.clone()).map_err(anyhow::Error::msg)?;
    pixel_core::validate_size(wall.size())?;
    Ok(panels)
}

fn action(ui: &mut Ui, label: String, result: Result<Vec<Panel>>) -> Option<Vec<Panel>> {
    match result {
        Ok(next) => ui.button(label).clicked().then_some(next),
        Err(err) => {
            ui.add_enabled(false, egui::Button::new(label))
                .on_disabled_hover_text(err.to_string());
            None
        }
    }
}

fn diagram(ui: &mut Ui, lang: &I18n, wall: &Wall, panels: &[Panel], selected: &mut usize) {
    let (w, h) = wall.size();
    let size = vec2(w as f32, h as f32);
    let scale = (ui.available_width() / size.x).min(108. / size.y);
    let (area, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), size.y * scale), Sense::hover());
    let canvas = Rect::from_center_size(area.center(), size * scale);
    ui.painter()
        .rect_filled(canvas, 2., ui.visuals().extreme_bg_color);
    for (i, p) in panels.iter().enumerate() {
        let Some((x, y, width, height)) = wall.bounds(&p.id) else {
            continue;
        };
        let rect = Rect::from_min_size(
            canvas.min + vec2(x as f32, y as f32) * scale,
            vec2(width as f32, height as f32) * scale,
        );
        let hit = ui.interact(rect, ui.id().with(("map", &p.id)), Sense::click());
        if hit.clicked() {
            *selected = i;
        }
        let (fill, text) = if i == *selected {
            (theme::accent(ui), theme::on_accent(ui))
        } else {
            let style = ui.style().interact(&hit);
            (style.bg_fill, style.fg_stroke.color)
        };
        let painter = ui.painter();
        painter.rect_filled(rect.shrink(1.), 2., fill);
        if rect.width() >= 14. && rect.height() >= 14. {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                (p.slot + 1).to_string(),
                FontId::proportional(13.),
                text,
            );
        }
        let address = if p.address.trim().is_empty() {
            lang.t("virtual")
        } else {
            p.address.clone()
        };
        hit.on_hover_text(format!("{}  {width} × {height}\n{address}", p.name));
    }
}

fn settings(ui: &mut Ui, lang: &I18n, p: &mut Panel, devices: &Devices) -> bool {
    let t = |key| lang.t(key);
    ui.horizontal_wrapped(|ui| {
        ui.label(t("name"));
        ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(ui.available_width()));
    });
    dimensions(ui, p);
    ui.horizontal_wrapped(|ui| {
        ui.label(t("custom"));
        ui.add(egui::DragValue::new(&mut p.width).range(1..=4096));
        ui.label("×");
        ui.add(egui::DragValue::new(&mut p.height).range(1..=4096));
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(t("rotation"));
        for d in [0, 90, 180, 270] {
            ui.selectable_value(&mut p.rotation, d, format!("{d}°"));
        }
    });
    ui.label(t("brightness"));
    ui.add(egui::Slider::new(&mut p.brightness, 0..=100).suffix("%"));
    bluetooth(ui, lang, p, devices)
}

pub(super) fn dimensions(ui: &mut Ui, p: &mut Panel) {
    ui.horizontal_wrapped(|ui| {
        for (w, h) in [(64, 16), (32, 32)] {
            if ui
                .selectable_label((p.width, p.height) == (w, h), format!("{w} × {h}"))
                .clicked()
            {
                (p.width, p.height) = (w, h);
            }
        }
    });
}

pub(super) fn bluetooth(ui: &mut Ui, lang: &I18n, p: &mut Panel, devices: &Devices) -> bool {
    let t = |key| lang.t(key);
    ui.label(t("address"));
    ui.add(
        egui::TextEdit::singleline(&mut p.address)
            .hint_text(t("virtual"))
            .desired_width(ui.available_width()),
    );
    let scan = ui.button(t("scan")).clicked();
    if !devices.is_empty() {
        egui::ComboBox::from_id_salt("ble")
            .selected_text("BK-Light")
            .show_ui(ui, |ui| {
                for (name, id) in devices {
                    ui.selectable_value(&mut p.address, id.clone(), format!("{name} ({id})"));
                }
            });
    }
    scan
}

pub(super) fn show(ui: &mut Ui, lang: &I18n, doc: &mut Project, state: &mut DevicesUi) -> bool {
    let t = |key| lang.t(key);
    let selected = &mut state.selected_panel;
    *selected = (*selected).min(doc.panels.len() - 1);
    let panels = &mut doc.panels;
    ui.horizontal_wrapped(|ui| {
        ui.strong(t("wall-title"));
        if panels.len() < 4
            && let Some(next) = action(ui, t("add-panel"), add(panels, *selected))
        {
            *panels = next;
            *selected = panels.len() - 1;
        }
    });
    if panels.len() == 2 {
        ui.horizontal_wrapped(|ui| {
            for (key, vertical) in [("wall-horizontal", false), ("wall-vertical", true)] {
                if let Some(next) = action(ui, t(key), arrange_pair(panels, vertical)) {
                    *panels = next;
                }
            }
        });
    }
    if let Ok(wall) = doc.wall() {
        let (w, h) = wall.size();
        ui.colored_label(
            theme::accent(ui),
            format!("{}  {w} × {h} px", t("wall-canvas")),
        );
        if let Some(scene) = hidden_by_crop(doc, (w, h)) {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("{}  {scene}", t("wall-crop-warning")),
            );
        }
        if doc.panels.len() > 1 {
            diagram(ui, lang, &wall, &doc.panels, selected);
        }
    }
    let panels = &mut doc.panels;
    if panels.len() > 1 {
        ui.horizontal_wrapped(|ui| {
            ui.label(t("device"));
            for slot in 0..4 {
                if let Some(i) = panels.iter().position(|p| p.slot == slot) {
                    ui.selectable_value(selected, i, (slot + 1).to_string())
                        .on_hover_text(&panels[i].name);
                }
            }
            if ui.small_button(t("remove")).clicked() {
                panels.remove(*selected);
                *selected = (*selected).min(panels.len() - 1);
            }
        });
    }
    let slot = panels[*selected].slot;
    ui.horizontal_wrapped(|ui| {
        ui.label(t("wall-position"));
        egui::ComboBox::from_id_salt("wall-position")
            .selected_text(t(POSITIONS[slot as usize]))
            .show_ui(ui, |ui| {
                for (i, key) in POSITIONS.iter().enumerate() {
                    let result = place(panels, *selected, i as u8);
                    let button = egui::Button::selectable(usize::from(slot) == i, t(key));
                    let response = ui.add_enabled(result.is_ok(), button);
                    match result {
                        Ok(next) if response.clicked() => *panels = next,
                        Err(err) => {
                            response.on_disabled_hover_text(err.to_string());
                        }
                        _ => {}
                    }
                }
            })
            .response
            .on_hover_text(t("wall-swap"));
    });
    let p = &mut panels[*selected];
    let scan = ui
        .push_id(p.id.clone(), |ui| settings(ui, lang, p, &state.devices))
        .inner;
    if let Err(err) = doc.wall() {
        ui.colored_label(ui.visuals().error_fg_color, err.to_string());
    } else if output_wall(doc).is_err() {
        ui.colored_label(ui.visuals().error_fg_color, t("wall-unsupported"));
    } else if doc.panels.len() > 1 {
        ui.weak(t("wall-stream"));
    }
    scan
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_change_warns_without_altering_an_adaptive_crop() {
        let mut doc = Project::default();
        let layer = pixel_core::Layer {
            crop: [64, 0, 0, 0],
            ..Default::default()
        };
        doc.add_scene(
            pixel_core::Scene {
                name: "Title".into(),
                layers: vec![layer],
            },
            1000,
        );
        assert_eq!(hidden_by_crop(&doc, (128, 16)), None);
        assert_eq!(hidden_by_crop(&doc, (64, 32)), Some("Title"));
        assert_eq!(hidden_by_crop(&doc, (128, 16)), None);
    }

    #[test]
    fn pair_layouts_keep_swapped_physical_displays_in_order() -> Result<()> {
        let mut project = Project::default();
        project.panels = add(&project.panels, 0)?;
        project.panels[0].address = "first".into();
        project.panels[1].address = "second".into();
        project.panels[1].brightness = 75;
        let original = project.panels.clone();
        assert_eq!(output_wall(&project)?.size(), (128, 16));
        project.panels = place(&project.panels, 1, 0)?;
        project.panels = arrange_pair(&project.panels, true)?;
        let wall = output_wall(&project)?;
        assert_eq!(wall.size(), (64, 32));
        assert_eq!(wall.panels()[0].address, "second");
        assert_eq!(wall.bounds(&original[0].id), Some((0, 16, 64, 16)));
        let stage: Vec<_> = (0..2048)
            .map(|i| if i < 1024 { [100; 3] } else { [20; 3] })
            .collect();
        let frames = wall.split(&stage).map_err(anyhow::Error::msg)?;
        assert_eq!(frames[0].panel_id, original[1].id);
        assert_eq!(frames[0].pixels, vec![[75; 3]; 1024]);
        assert_eq!(frames[1].pixels, vec![[10; 3]; 1024]);
        project.panels = arrange_pair(&project.panels, false)?;
        assert_eq!(
            project.panels[0],
            Panel {
                slot: 1,
                ..original[0].clone()
            }
        );
        assert_eq!(
            project.panels[1],
            Panel {
                slot: 0,
                ..original[1].clone()
            }
        );
        Ok(())
    }

    #[test]
    fn adding_after_a_move_fills_free_positions_with_unique_virtual_displays() -> Result<()> {
        let mut project = Project::default();
        project.panels[0].rotation = 90;
        project.panels[0].address = "physical".into();
        project.panels = add(&project.panels, 0)?;
        project.panels = place(&project.panels, 1, 3)?;
        project.panels = add(&project.panels, 0)?;
        project.panels = add(&project.panels, 0)?;
        assert!(add(&project.panels, 0).is_err());
        assert_eq!(output_wall(&project)?.size(), (32, 128));
        assert_eq!(project.panels[1].slot, 3);
        assert_eq!(project.panels[2].slot, 1);
        assert!(project.panels[1..].iter().all(|p| p.address.is_empty()));
        Ok(())
    }

    #[test]
    fn invalid_layouts_and_unsupported_physical_sizes_fail_preflight() -> Result<()> {
        let mut project = Project::default();
        project.panels = add(&project.panels, 0)?;
        project.panels[0].address = "A".into();
        project.panels[1].address = " a ".into();
        assert!(output_wall(&project).is_err());
        project.panels[1].address = "B".into();
        project.panels[1].width = 4096;
        assert!(arrange_pair(&project.panels, false).is_err());
        project.panels = arrange_pair(&project.panels, true)?;
        assert!(output_wall(&project).is_err());
        project.panels[1].address.clear();
        assert_eq!(output_wall(&project)?.size(), (4096, 32));
        assert!(place(&project.panels, 1, 1).is_err());
        Ok(())
    }
}
