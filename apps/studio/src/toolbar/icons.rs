use crate::theme;
use eframe::egui::{
    self, Atom, Button, Color32, Id, Pos2, Rect, Response, RichText, Shape, Stroke, Ui, vec2,
};

#[derive(Clone, Copy)]
pub(crate) enum Icon {
    Profile,
    Search,
    Project,
    Undo,
    Redo,
    Actions,
    Refresh,
    Reset,
    Plugins,
    Display,
    Studio,
    Blank,
    Settings,
    Play,
    PlayList,
    Pause,
    Next,
    Stop,
    Text,
    New,
    Media,
    AddToList,
    Delete,
}

fn icon_space() -> Atom<'static> {
    Atom::custom(Id::new("action-icon"), [16., 16.])
}

impl Icon {
    pub fn menu(self, ui: &mut Ui, label: String, contents: impl FnOnce(&mut Ui)) {
        let menu = ui.menu_button((icon_space(), label.as_str()), contents);
        let response = menu.response.on_hover_text(label);
        let center = response.rect.left_center() + vec2(ui.spacing().button_padding.x + 8., 0.);
        self.paint(ui, center, ui.style().interact(&response).fg_stroke.color);
    }

    pub fn compact(self, ui: &mut Ui, label: String, enabled: bool) -> Response {
        ui.add_enabled(enabled, |ui: &mut Ui| {
            let (rect, response) = ui.allocate_exact_size(vec2(32., 26.), egui::Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &label)
            });
            let style = ui.style().interact(&response);
            ui.painter().rect(
                rect.expand(style.expansion),
                style.corner_radius,
                style.weak_bg_fill,
                style.bg_stroke,
                egui::StrokeKind::Inside,
            );
            self.paint(ui, rect.center(), style.fg_stroke.color);
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        })
        .on_hover_text(&label)
        .on_disabled_hover_text(label)
    }

    pub fn toggle(self, ui: &mut Ui, label: String, on: bool) -> Response {
        let button = Button::new((icon_space(), label)).selected(on).frame(true);
        self.draw_button(ui, button, None)
    }

    pub fn button(self, ui: &mut Ui, label: String) -> Response {
        self.enabled(ui, label, true)
    }

    pub fn enabled(self, ui: &mut Ui, label: String, enabled: bool) -> Response {
        ui.add_enabled(enabled, |ui: &mut Ui| {
            let button = Button::new((icon_space(), label.as_str()));
            self.draw_button(ui, button, None)
        })
        .on_hover_text(label)
    }

    pub fn primary(self, ui: &mut Ui, label: String, enabled: bool) -> Response {
        ui.add_enabled(enabled, |ui: &mut Ui| {
            let color = theme::on_accent(ui);
            let button = Button::new((icon_space(), RichText::new(&label).strong().color(color)))
                .fill(theme::accent(ui));
            self.draw_button(ui, button, Some(color))
        })
        .on_hover_text(label)
    }

    fn draw_button(self, ui: &mut Ui, button: Button<'_>, color: Option<Color32>) -> Response {
        let button = button.atom_ui(ui);
        if let Some(rect) = button.rect(Id::new("action-icon")) {
            let color =
                color.unwrap_or_else(|| ui.style().interact(&button.response).fg_stroke.color);
            self.paint(ui, rect.center(), color);
        }
        button.response
    }

    fn paint(self, ui: &Ui, center: Pos2, color: Color32) {
        let p = ui.painter();
        let stroke = Stroke::new(1.6, color);
        let at = |x, y| center + vec2(x, y);
        let path = |points: &[(f32, f32)]| {
            p.add(Shape::line(
                points.iter().map(|&(x, y)| at(x, y)).collect(),
                stroke,
            ));
        };
        let outline = |x, y, w, h| {
            p.rect_stroke(
                Rect::from_min_size(at(x, y), vec2(w, h)),
                2.,
                stroke,
                egui::StrokeKind::Middle,
            );
        };
        let solid = |x, y, w, h| {
            p.rect_filled(Rect::from_min_size(at(x, y), vec2(w, h)), 1., color);
        };
        let play = |x: f32, y: f32, size: f32| {
            p.add(Shape::convex_polygon(
                vec![at(x, y - size), at(x, y + size), at(x + size * 1.6, y)],
                color,
                Stroke::NONE,
            ));
        };
        match self {
            Self::Studio => {
                outline(-7., -5., 14., 10.);
                path(&[(0., -5.), (0., 5.)]);
                solid(2., -3., 3., 6.);
            }
            Self::Search => {
                p.circle_stroke(at(-1.5, -1.5), 4.8, stroke);
                path(&[(2., 2.), (6.5, 6.5)]);
            }
            Self::Profile => {
                p.circle_stroke(at(0., -3.5), 3., stroke);
                path(&[
                    (-6., 6.),
                    (-6., 4.),
                    (-4., 2.),
                    (4., 2.),
                    (6., 4.),
                    (6., 6.),
                ]);
            }
            Self::Project => {
                path(&[
                    (-7., -3.),
                    (-7., -6.),
                    (-2., -6.),
                    (0., -4.),
                    (6., -4.),
                    (6., -2.),
                ]);
                path(&[(-7., -3.), (-7., 5.), (5., 5.), (7., -2.), (-7., -2.)]);
            }
            Self::Undo | Self::Redo => {
                let d = if matches!(self, Self::Undo) { 1. } else { -1. };
                path(&[(-2. * d, -7.), (-6. * d, -3.), (-2. * d, 1.)]);
                let mut curve = vec![at(-6. * d, -3.)];
                curve.extend((0..=16).map(|i| {
                    let a = std::f32::consts::PI * i as f32 / 16.;
                    at((1.5 + 4.5 * a.sin()) * d, 1.5 - 4.5 * a.cos())
                }));
                curve.push(at(-3. * d, 6.));
                p.add(Shape::line(curve, stroke));
            }
            Self::Actions => {
                path(&[
                    (1., -7.),
                    (-5., 1.),
                    (0., 1.),
                    (-1., 7.),
                    (5., -1.),
                    (0., -1.),
                    (1., -7.),
                ]);
            }
            Self::Refresh | Self::Reset => {
                let d = if matches!(self, Self::Refresh) {
                    1.
                } else {
                    -1.
                };
                let arc = (0..=20)
                    .map(|i| {
                        let a = 0.4 + i as f32 * 0.26;
                        at(5.5 * a.cos() * d, 5.5 * a.sin())
                    })
                    .collect();
                p.add(Shape::line(arc, stroke));
                path(&[(5. * d, -7.), (5. * d, -3.), (d, -3.)]);
            }
            Self::Plugins => {
                path(&[
                    (-5., -2.),
                    (-5., 1.),
                    (-2., 4.),
                    (2., 4.),
                    (5., 1.),
                    (5., -2.),
                    (-5., -2.),
                ]);
                for x in [-2.5, 2.5] {
                    path(&[(x, -7.), (x, -2.)]);
                }
                path(&[(0., 4.), (0., 7.)]);
            }
            Self::Display | Self::Blank => {
                outline(-7., -6., 14., 10.);
                path(&[(0., 4.), (0., 7.)]);
                path(&[(-4., 7.), (4., 7.)]);
                if matches!(self, Self::Blank) {
                    path(&[(-7., -8.), (7., 6.)]);
                }
            }
            Self::Settings => {
                let teeth = (0..32)
                    .map(|i| {
                        let angle = (i as f32 - 0.5) * std::f32::consts::TAU / 32.;
                        let radius = if i % 4 < 2 { 7. } else { 5.4 };
                        at(radius * angle.cos(), radius * angle.sin())
                    })
                    .collect();
                p.add(Shape::closed_line(teeth, stroke));
                p.circle_stroke(center, 2.3, stroke);
            }
            Self::Play => play(-4., 0., 6.),
            Self::PlayList | Self::AddToList => {
                for (y, right) in [(-5., 6.), (0., 0.), (5., -1.)] {
                    path(&[(-6., y), (right, y)]);
                }
                if matches!(self, Self::PlayList) {
                    play(2., 3., 3.5);
                } else {
                    path(&[(1., 3.), (7., 3.)]);
                    path(&[(4., 0.), (4., 6.)]);
                }
            }
            Self::Pause => {
                solid(-5., -6., 3.5, 12.);
                solid(1.5, -6., 3.5, 12.);
            }
            Self::Next => {
                play(-6., 0., 5.5);
                solid(4., -5.5, 2.5, 11.);
            }
            Self::Stop => solid(-5.5, -5.5, 11., 11.),
            Self::Text => {
                path(&[(-6., -3.), (-6., -6.), (6., -6.), (6., -3.)]);
                path(&[(0., -6.), (0., 6.)]);
                path(&[(-3., 6.), (3., 6.)]);
            }
            Self::New => {
                path(&[(-6., 0.), (6., 0.)]);
                path(&[(0., -6.), (0., 6.)]);
            }
            Self::Media => {
                outline(-7., -6., 14., 12.);
                p.circle_filled(at(-3., -2.), 1.4, color);
                path(&[(-6., 4.), (-3., 1.), (-1., 3.), (3., -1.), (7., 3.)]);
            }
            Self::Delete => {
                path(&[(-6., -4.), (6., -4.)]);
                path(&[(-2., -6.5), (2., -6.5)]);
                path(&[(-5., -4.), (-4., 6.), (4., 6.), (5., -4.)]);
                for x in [-1.5, 1.5] {
                    path(&[(x, -1.), (x, 3.)]);
                }
            }
        }
    }
}

#[test]
fn compact_actions_ignore_disabled_clicks_and_report_one_localized_action() {
    use egui::{Event, Modifiers, PointerButton, RawInput, output::OutputEvent};

    for enabled in [false, true] {
        let ctx = egui::Context::default();
        let frame = |events| {
            let mut clicked = false;
            let output = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    clicked = Icon::Undo
                        .compact(ui, "Ongedaan maken".into(), enabled)
                        .clicked();
                },
            );
            let labels = output
                .platform_output
                .events
                .into_iter()
                .filter_map(|event| {
                    if let OutputEvent::Clicked(info) = event {
                        Some(info.label)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            (clicked, labels)
        };
        let pos = egui::pos2(16., 13.);
        let press = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(vec![]);
        frame(vec![Event::PointerMoved(pos), press(true)]);
        let (clicked, labels) = frame(vec![press(false)]);
        assert_eq!(clicked, enabled);
        if enabled {
            assert_eq!(labels, [Some("Ongedaan maken".to_owned())]);
        } else {
            assert!(labels.is_empty());
        }
    }
}
