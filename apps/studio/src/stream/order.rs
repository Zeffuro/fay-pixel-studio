use super::{
    Alerts, I18n, Kind, Provider, Rules, default_rule, key, provider, route, rules::kinds,
};
use crate::editor::reorder::{drag_source, drop_index};
use eframe::egui::{self, DragAndDrop, Rect, RichText, Sense, Ui};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Item {
    Match(usize),
    Alert(Provider, Kind),
}

fn defaults() -> Vec<Item> {
    let mut list = vec![
        Item::Match(1),
        Item::Match(0),
        Item::Match(2),
        Item::Match(3),
        Item::Match(4),
    ];
    for kind in [
        Kind::Donation,
        Kind::Gift,
        Kind::Bits,
        Kind::Sub,
        Kind::Chat,
    ] {
        for p in [
            Provider::Twitch,
            Provider::StreamElements,
            Provider::Tipeee,
            Provider::YouTube,
            Provider::Streamlabs,
        ] {
            if kinds(p).contains(&kind) {
                list.push(Item::Alert(p, kind));
            }
        }
    }
    list
}

impl Item {
    fn labels(self, lang: &I18n) -> (String, String) {
        match self {
            Self::Match(i) => (
                lang.t([
                    "live-kickoff",
                    "live-goals",
                    "live-half",
                    "live-final",
                    "live-details",
                ][i]),
                lang.t("live-football"),
            ),
            Self::Alert(p, k) => (lang.t(&format!("stream-{}", key(k))), provider(p).into()),
        }
    }

    fn rank(self, rules: &Rules, football: &[u8; 5]) -> u8 {
        match self {
            Self::Match(i) => football[i],
            Self::Alert(p, k) => rules
                .get(&route(p, k))
                .map_or(if k == Kind::Chat { 1 } else { 5 }, |rule| rule.priority),
        }
    }
}

struct Drag(usize, Item);

fn rows(ui: &mut Ui, lang: &I18n, items: &[Item]) -> (Vec<Rect>, Option<(usize, usize)>) {
    let mut rows = Vec::new();
    ui.spacing_mut().item_spacing.y = 3.;
    ui.spacing_mut().button_padding.y = 2.;
    for (i, &item) in items.iter().enumerate() {
        let (name, service) = item.labels(lang);
        let row = ui.add_sized(
            [ui.available_width(), 25.],
            egui::Button::selectable(false, "")
                .left_text(format!("      {name}"))
                .right_text(RichText::new(service).weak())
                .sense(Sense::click_and_drag())
                .truncate(),
        );
        let center = row.rect.left_center() + egui::vec2(12., 0.);
        for x in [-2., 2.] {
            for y in [-4., 0., 4.] {
                ui.painter().circle_filled(
                    center + egui::vec2(x, y),
                    1.2,
                    ui.visuals().weak_text_color(),
                );
            }
        }
        drag_source(&row, || Drag(i, item));
        if row.dragged() {
            ui.painter().vline(
                row.rect.left(),
                row.rect.y_range(),
                (2., crate::theme::accent(ui)),
            );
        }
        rows.push(row.rect);
    }
    let change = DragAndDrop::payload::<Drag>(ui.ctx()).and_then(|drag| {
        if items.get(drag.0) != Some(&drag.1) {
            return None;
        }
        drop_index(ui, &rows, drag.0).map(|to| (drag.0, to))
    });
    (rows, change)
}

impl Alerts {
    fn order(&self, football: &[u8; 5]) -> Vec<Item> {
        let mut items = defaults();
        items.sort_by_key(|item| std::cmp::Reverse(item.rank(&self.rules, football)));
        items
    }

    fn apply_order(&mut self, lang: &I18n, football: &mut [u8; 5], items: &[Item]) {
        for (i, &item) in items.iter().rev().enumerate() {
            let priority = i as u8 + 1;
            match item {
                Item::Match(index) => football[index] = priority,
                Item::Alert(p, k) => {
                    self.rules
                        .entry(route(p, k))
                        .or_insert_with(|| default_rule(lang, k))
                        .priority = priority
                }
            }
        }
    }

    pub fn normalize_order(&mut self, lang: &I18n, football: &mut [u8; 5]) {
        self.apply_order(lang, football, &self.order(football));
    }

    pub fn order_ui(&mut self, ui: &mut Ui, lang: &I18n, football: &mut [u8; 5]) {
        let mut items = self.order(football);
        ui.horizontal(|ui| {
            ui.strong(lang.t("stream-priorities"));
            if ui
                .add_enabled(
                    items != defaults(),
                    egui::Button::new(lang.t("slot-delay-reset")).small(),
                )
                .clicked()
            {
                items = defaults();
                self.apply_order(lang, football, &items);
            }
        });
        ui.weak(lang.t("stream-order"));
        ui.scope(|ui| {
            if let Some((from, to)) = rows(ui, lang, &items).1 {
                let item = items.remove(from);
                items.insert(to, item);
                self.apply_order(lang, football, &items);
            }
        });
    }
}

#[test]
fn drag_across_providers_persists_without_changing_templates_or_enabling_alerts() {
    use eframe::egui::{Context, Event, PointerButton, RawInput};
    let lang = I18n::new(crate::i18n::Language::English);
    let mut alerts = Alerts::new(Rules::default());
    let mut football = [7, 9, 7, 7, 6];
    alerts.normalize_order(&lang, &mut football);
    let mut items = alerts.order(&football);
    assert_eq!(items, defaults());
    let chat = Item::Alert(Provider::Twitch, Kind::Chat);
    let i = items.iter().position(|v| *v == chat).unwrap();
    let ctx = Context::default();
    let step = |events: Vec<Event>| {
        let mut result = None;
        let _ = ctx.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                result = Some(rows(ui, &lang, &items));
            },
        );
        result.unwrap()
    };
    let (boxes, _) = step(vec![]);
    let start = boxes[i].center();
    let end = boxes[0].center_top() + egui::vec2(0., 2.);
    let press = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Default::default(),
    };
    step(vec![Event::PointerMoved(start), press(start, true)]);
    assert!(step(vec![Event::PointerMoved(end)]).1.is_none());
    let (from, to) = step(vec![press(end, false)]).1.unwrap();
    assert_eq!((from, to), (i, 0));
    let before = alerts.rules[&route(Provider::Twitch, Kind::Chat)]
        .template
        .clone();
    let moved = items.remove(from);
    items.insert(to, moved);
    alerts.apply_order(&lang, &mut football, &items);
    let saved = ron::to_string(&alerts.rules).unwrap();
    let mut restored = Alerts::new(ron::from_str(&saved).unwrap());
    restored.normalize_order(&lang, &mut football);
    assert_eq!(restored.order(&football), items);
    assert!(chat.rank(&restored.rules, &football) > football[1]);
    assert!(restored.rules.values().all(|r| !r.enabled));
    assert_eq!(
        restored.rules[&route(Provider::Chat, Kind::Chat)].template,
        before
    );
}
