use super::{Action, I18n, Simulator, Ui, egui};
use crate::{
    artwork::Action as Icon,
    editor::reorder::{drag_source, drop_index},
    theme,
};
use egui::{Atom, DragAndDrop, Rect, Sense, vec2};

struct Drag(usize, Action);

enum Edit {
    Move(usize, usize),
    Remove(usize),
}

fn event_button(ui: &mut Ui, index: usize, label: String) -> egui::Response {
    let grip = egui::Id::new("sim-grip");
    let title = format!("{}.  {label}", index + 1);
    let atoms = (Atom::custom(grip, [10., 14.]), title.as_str(), Atom::grow());
    let button = egui::Button::new(atoms)
        .sense(Sense::click_and_drag())
        .truncate();
    let width = (ui.available_width() - 3. * (25. + ui.spacing().item_spacing.x)).max(32.);
    ui.add_sized([width, 25.], |ui: &mut Ui| {
        let row = button.atom_ui(ui);
        if let Some(area) = row.rect(grip) {
            let color = if row.response.dragged() {
                theme::accent(ui)
            } else {
                ui.visuals().weak_text_color()
            };
            for x in [-2., 2.] {
                for y in [-4., 0., 4.] {
                    ui.painter()
                        .circle_filled(area.center() + vec2(x, y), 1.2, color);
                }
            }
        }
        row.response
    })
    .on_hover_text(label)
}

impl Simulator {
    pub(super) fn event_rows(&mut self, ui: &mut Ui, lang: &I18n) -> Vec<Rect> {
        let mut edit = None;
        let mut rows = Vec::with_capacity(self.queue.len());
        let tips = ["up", "down", "remove"].map(|key| lang.t(key));
        for (i, event) in self.queue.iter().enumerate() {
            let row = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.;
                let response = event_button(ui, i, event.label(lang, &self.teams));
                drag_source(&response, || Drag(i, event.clone()));
                if response.clicked() {
                    self.stream = matches!(event, Action::Stream(_));
                    match event {
                        Action::Match(play) => self.stage = play.clone(),
                        Action::Stream(sample) => self.sample = sample.clone(),
                    }
                }
                if Icon::Up.button(ui, 25., i > 0, &tips[0]) {
                    edit = Some(Edit::Move(i, i - 1));
                }
                if Icon::Down.button(ui, 25., i + 1 < self.queue.len(), &tips[1]) {
                    edit = Some(Edit::Move(i, i + 1));
                }
                if Icon::Remove.button(ui, 25., true, &tips[2]) {
                    edit = Some(Edit::Remove(i));
                }
            });
            rows.push(row.response.rect);
        }
        if let Some(drag) = DragAndDrop::payload::<Drag>(ui.ctx())
            && self.queue.get(drag.0) == Some(&drag.1)
            && let Some(to) = drop_index(ui, &rows, drag.0)
        {
            edit = Some(Edit::Move(drag.0, to));
        }
        match edit {
            Some(Edit::Move(from, to)) => {
                let event = self.queue.remove(from);
                self.queue.insert(to, event);
            }
            Some(Edit::Remove(i)) => {
                self.queue.remove(i);
            }
            None => {}
        }
        rows
    }
}
