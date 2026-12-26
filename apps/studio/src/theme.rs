use crate::i18n::{I18n, Language};
use eframe::egui::{self, Color32, Response, Ui};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    preset: Preset,
    edits: BTreeMap<Preset, BTreeMap<Role, [u8; 3]>>,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
enum Preset {
    #[default]
    Fay,
    HighContrast,
    Retro,
    Graphite,
    Frost,
    Abyss,
    Cyberpunk,
    Dracula,
    Gruvbox,
    Midnight,
    Monokai,
    Paper,
    Sakura,
    Snow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Accent,
    Text,
    Background,
    Panel,
    Control,
    Selection,
}

impl Role {
    pub fn text(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Accent => ("theme-accent", "theme-accent-hint", "accent highlights"),
            Self::Text => ("theme-text", "theme-text-hint", "foreground voorgrond"),
            Self::Background => ("theme-background", "theme-background-hint", "backdrop"),
            Self::Panel => ("theme-panel", "theme-panel-hint", "window venster dock"),
            Self::Control => ("theme-control", "theme-control-hint", "button knop"),
            Self::Selection => (
                "theme-selection",
                "theme-selection-hint",
                "selected geselecteerd",
            ),
        }
    }
}

impl Preset {
    const ALL: [Self; 14] = [
        Self::Fay,
        Self::HighContrast,
        Self::Retro,
        Self::Graphite,
        Self::Frost,
        Self::Abyss,
        Self::Cyberpunk,
        Self::Dracula,
        Self::Gruvbox,
        Self::Midnight,
        Self::Monokai,
        Self::Paper,
        Self::Sakura,
        Self::Snow,
    ];

    fn name(self, lang: &I18n, language: Language) -> String {
        match self {
            Self::Fay => lang.format_in(language, "theme-fay", None),
            Self::HighContrast => lang.format_in(language, "theme-contrast", None),
            Self::Retro => "Retro".into(),
            Self::Graphite => "Graphite".into(),
            Self::Frost => "Frost".into(),
            Self::Abyss => "Abyss".into(),
            Self::Cyberpunk => "Cyberpunk".into(),
            Self::Dracula => "Dracula".into(),
            Self::Gruvbox => "Gruvbox Dark".into(),
            Self::Midnight => "Midnight".into(),
            Self::Monokai => "Monokai".into(),
            Self::Paper => "Paper".into(),
            Self::Sakura => "Sakura".into(),
            Self::Snow => "Snow".into(),
        }
    }

    fn light(self) -> bool {
        matches!(self, Self::Paper | Self::Sakura | Self::Snow)
    }

    fn color(self, role: Role) -> Color32 {
        let [accent, text, background, panel, control, selection] = match self {
            Self::Fay => [0x63e7c3, 0xdae4ed, 0x0d1118, 0x181e28, 0x2b3544, 0x195252],
            Self::HighContrast => [0xffe87b, 0xffffff, 0x000000, 0x080808, 0x222222, 0x154486],
            Self::Retro => [0xffca54, 0x94ec9f, 0x10160e, 0x141612, 0x1c221a, 0x1e4632],
            Self::Graphite => [0x91bef5, 0xe4ebf3, 0x191b1f, 0x26282d, 0x353941, 0x2e4564],
            Self::Frost => [0x91bef5, 0xe4ebf3, 0x1a222f, 0x2e3746, 0x394659, 0x2e4872],
            Self::Abyss => [0x76ceff, 0xeaf4ff, 0x0b0e14, 0x11151c, 0x1a2331, 0x1d3b53],
            Self::Cyberpunk => [0x5dedf5, 0xf3edff, 0x100922, 0x1e1040, 0x312056, 0x4c1d75],
            Self::Dracula => [0xd7b8ff, 0xf8f8f2, 0x191a21, 0x282a36, 0x343748, 0x483958],
            Self::Gruvbox => [0xffb166, 0xf4e8ce, 0x1d2021, 0x282522, 0x3c3836, 0x594738],
            Self::Midnight => [0x75baff, 0xf5f6fa, 0x070709, 0x121214, 0x1d1d23, 0x15344a],
            Self::Monokai => [0xb8e854, 0xf8f8f2, 0x171814, 0x272822, 0x35362d, 0x39432e],
            Self::Paper => [0x6c4a00, 0x302a20, 0xfdf6e3, 0xf3efdf, 0xe9e1cb, 0xe5d6a8],
            Self::Sakura => [0x892449, 0x462733, 0xfff8fa, 0xfceef2, 0xf6e2e8, 0xf1cad9],
            Self::Snow => [0x234f81, 0x273342, 0xffffff, 0xf0f2f6, 0xe1e7ef, 0xccdef2],
        };
        let value: u32 = match role {
            Role::Accent => accent,
            Role::Text => text,
            Role::Background => background,
            Role::Panel => panel,
            Role::Control => control,
            Role::Selection => selection,
        };
        let [_, r, g, b] = value.to_be_bytes();
        Color32::from_rgb(r, g, b)
    }
}

pub fn preset_names(lang: &I18n) -> String {
    let mut names = String::new();
    for preset in Preset::ALL {
        for language in lang.search_languages() {
            names.push_str(&preset.name(lang, language));
            names.push(' ');
        }
    }
    names
}

pub(crate) fn section_tab(ui: &mut Ui, selected: bool, label: egui::RichText) -> egui::Response {
    let button = if selected {
        egui::Button::new(label.strong().color(on_accent(ui))).fill(accent(ui))
    } else {
        egui::Button::new(label)
    };
    ui.add(
        button
            .selected(selected)
            .corner_radius(3)
            .min_size(egui::vec2(0., 26.)),
    )
}

pub(crate) fn sub_tab(ui: &mut Ui, selected: bool, label: String) -> egui::Response {
    let response = ui.selectable_label(selected, label);
    if selected {
        ui.painter().hline(
            response.rect.shrink(3.).x_range(),
            response.rect.bottom(),
            (2., accent(ui)),
        );
    }
    response
}

pub(crate) fn tab_value<T: PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    value: T,
    title: impl Into<egui::RichText>,
) -> Response {
    let selected = *current == value;
    let mut response = section_tab(ui, selected, title.into());
    if !selected && response.clicked() {
        *current = value;
        response.mark_changed();
    }
    response
}

pub fn accent(ui: &Ui) -> Color32 {
    ui.visuals().selection.stroke.color
}

pub fn on_accent(ui: &Ui) -> Color32 {
    button_text(accent(ui))
}

fn button_text(fill: Color32) -> Color32 {
    let ink = Preset::Fay.color(Role::Background);
    if contrast(fill, ink) >= 4.5 {
        ink
    } else if contrast(fill, Color32::WHITE) >= 4.5 {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

fn luminance(color: Color32) -> f32 {
    let rgb = egui::Rgba::from(color);
    0.2126 * rgb.r() + 0.7152 * rgb.g() + 0.0722 * rgb.b()
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn readable(color: Color32, toward: Color32, against: Color32, ratio: f32) -> Color32 {
    let target_lighter = toward == Color32::WHITE;
    (0..20)
        .map(|step| color.lerp_to_gamma(toward, step as f32 / 20.))
        .find(|&candidate| {
            (luminance(candidate) > luminance(against)) == target_lighter
                && contrast(candidate, against) >= ratio
        })
        .unwrap_or(toward)
}

pub(crate) fn hex_label([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn hex_rgb(input: &str) -> Option<[u8; 3]> {
    let digits = input.strip_prefix('#').unwrap_or(input);
    if !matches!(digits.len(), 3 | 6) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let color = Color32::from_hex(&format!("#{digits}")).ok()?;
    Some([color.r(), color.g(), color.b()])
}

pub(crate) fn hex_editor(ui: &mut Ui, lang: &I18n, rgb: &mut [u8; 3], id: egui::Id, width: f32) {
    let mut draft = ui
        .data_mut(|data| data.remove_temp::<([u8; 3], String)>(id))
        .filter(|(source, _)| source == rgb)
        .map(|(_, text)| text)
        .unwrap_or_else(|| hex_label(*rgb));
    let response = ui.add(
        egui::TextEdit::singleline(&mut draft)
            .id(id)
            .font(egui::TextStyle::Monospace)
            .desired_width(width),
    );
    let text = draft.trim();
    if let Some(value) = hex_rgb(text) {
        if response.lost_focus() || (response.changed() && text.len() >= 6) {
            *rgb = value;
        }
    } else {
        ui.painter().hline(
            response.rect.x_range(),
            response.rect.bottom(),
            (1., ui.visuals().error_fg_color),
        );
    }
    if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(id, (*rgb, draft)));
    }
    response.on_hover_text(lang.t("theme-hex"));
}

impl Theme {
    fn color(&self, preset: Preset, role: Role) -> Color32 {
        match self.edits.get(&preset).and_then(|edits| edits.get(&role)) {
            Some(&[r, g, b]) => Color32::from_rgb(r, g, b),
            None => preset.color(role),
        }
    }

    fn edit(&mut self, role: Role, value: Color32) {
        let edits = self.edits.entry(self.preset).or_default();
        if value == self.preset.color(role) {
            edits.remove(&role);
            if edits.is_empty() {
                self.edits.remove(&self.preset);
            }
        } else {
            edits.insert(role, [value.r(), value.g(), value.b()]);
        }
    }

    fn visuals(&self) -> egui::Visuals {
        let light = self.preset.light();
        let (fg, bg) = if light {
            (Color32::BLACK, Color32::WHITE)
        } else {
            (Color32::WHITE, Color32::BLACK)
        };
        let get = |role| self.color(self.preset, role);
        let surface = |role| readable(get(role), bg, fg, 5.);
        let background = surface(Role::Background);
        let panel = surface(Role::Panel);
        let control = surface(Role::Control);
        let selection = surface(Role::Selection);
        let nearest = [background, panel, control, selection]
            .into_iter()
            .min_by(|&a, &b| contrast(a, fg).total_cmp(&contrast(b, fg)))
            .unwrap();
        let text = readable(get(Role::Text), fg, nearest, 4.5);
        let accent = readable(get(Role::Accent), fg, nearest, 3.);
        let mut v = if light {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        v.panel_fill = background;
        v.extreme_bg_color = background;
        v.window_fill = panel;
        v.selection.bg_fill = selection;
        v.selection.stroke.color = accent;
        v.hyperlink_color = accent;
        v.override_text_color = Some(text);
        v.widgets.inactive.bg_fill = control;
        v.widgets.inactive.weak_bg_fill = control;
        let original = self.preset == Preset::Fay && !self.edits.contains_key(&self.preset);
        v.faint_bg_color = if original {
            Color32::from_rgb(33, 40, 52)
        } else {
            panel.lerp_to_gamma(control, 0.5)
        };
        let hover = if original {
            Color32::from_rgb(56, 73, 87)
        } else {
            readable(control.lerp_to_gamma(accent, 0.15), bg, text, 4.5)
        };
        let high_contrast = self.preset == Preset::HighContrast;
        let border = panel.lerp_to_gamma(text, if high_contrast { 0.65 } else { 0.24 });
        v.window_stroke.color = border;
        v.widgets.noninteractive.bg_stroke.color = border;
        v.widgets.noninteractive.bg_fill = panel;
        v.widgets.noninteractive.weak_bg_fill = panel;
        v.widgets.noninteractive.fg_stroke.color = text;
        v.widgets.inactive.fg_stroke.color = text;
        if high_contrast {
            v.widgets.inactive.bg_stroke = egui::Stroke::new(1., border);
        }
        for widget in [
            &mut v.widgets.hovered,
            &mut v.widgets.open,
            &mut v.widgets.active,
        ] {
            widget.bg_fill = hover;
            widget.weak_bg_fill = hover;
            widget.fg_stroke.color = text;
            widget.bg_stroke.color = accent;
        }
        v.weak_text_color = Some(readable(text.lerp_to_gamma(panel, 0.24), fg, panel, 4.5));
        (v.warn_fg_color, v.error_fg_color) = if light {
            (
                Color32::from_rgb(117, 73, 0),
                Color32::from_rgb(154, 37, 46),
            )
        } else {
            (Color32::from_rgb(251, 190, 108), Color32::LIGHT_RED)
        };
        v
    }

    pub fn apply(&self, ctx: &egui::Context) {
        ctx.set_theme(if self.preset.light() {
            egui::Theme::Light
        } else {
            egui::Theme::Dark
        });
        ctx.set_visuals(self.visuals());
        ctx.request_repaint();
    }

    pub fn picker(&mut self, ui: &mut Ui, lang: &I18n) -> Response {
        let old = self.preset;
        let mut response = egui::ComboBox::from_id_salt("theme")
            .selected_text(old.name(lang, lang.choice))
            .width(165.)
            .show_ui(ui, |ui| {
                for preset in Preset::ALL {
                    if preset == Preset::Paper {
                        ui.separator();
                    }
                    ui.horizontal(|ui| {
                        let (rect, swatch) =
                            ui.allocate_exact_size(egui::vec2(30., 15.), egui::Sense::click());
                        ui.painter()
                            .rect_filled(rect, 3., self.color(preset, Role::Panel));
                        ui.painter().circle_filled(
                            rect.center(),
                            4.,
                            self.color(preset, Role::Accent),
                        );
                        if swatch.clicked() {
                            self.preset = preset;
                        }
                        ui.selectable_value(
                            &mut self.preset,
                            preset,
                            preset.name(lang, lang.choice),
                        );
                    });
                }
            })
            .response;
        if self.preset != old {
            self.apply(ui.ctx());
            response.mark_changed();
        }
        response
    }

    pub fn color_editor(&mut self, ui: &mut Ui, lang: &I18n, role: Role) -> Response {
        let old = self.color(self.preset, role);
        let default = self.preset.color(role);
        let mut rgb = [old.r(), old.g(), old.b()];
        let mut response = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.;
                ui.spacing_mut().button_padding.x = 6.;
                ui.spacing_mut().interact_size.x = 32.;
                let picker = ui.color_edit_button_srgb(&mut rgb);
                let id = ui.make_persistent_id((self.preset, role));
                hex_editor(ui, lang, &mut rgb, id, 60.);
                if ui
                    .add_enabled(old != default, egui::Button::new(lang.t("theme-reset")))
                    .clicked()
                {
                    rgb = [default.r(), default.g(), default.b()];
                }
                picker
            })
            .inner;
        let value = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        if value != old {
            self.edit(role, value);
            self.apply(ui.ctx());
            response.mark_changed();
        }
        response
    }

    pub fn reset_button(&mut self, ui: &mut Ui, lang: &I18n) -> Response {
        let mut response = ui.add_enabled(
            self.edits.contains_key(&self.preset),
            egui::Button::new(lang.t("theme-reset")),
        );
        if response.clicked() {
            self.edits.remove(&self.preset);
            self.apply(ui.ctx());
            response.mark_changed();
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_input_accepts_only_complete_opaque_rgb_values() {
        assert_eq!(hex_rgb("#f9A"), Some([255, 153, 170]));
        assert_eq!(hex_rgb("63E7c3"), Some([99, 231, 195]));
        for invalid in ["", "#", "#0123", "#11223355", "4🦊B", "00z000", "+bcdef"] {
            assert_eq!(hex_rgb(invalid), None);
        }
    }

    #[test]
    fn legacy_palette_survives_switching_to_light_and_back() {
        let ctx = egui::Context::default();
        let mut theme = Theme::default();
        theme.apply(&ctx);
        let original = ctx.global_style();
        let visuals = &original.visuals;
        assert_eq!(visuals.panel_fill, Color32::from_rgb(13, 17, 24));
        assert_eq!(visuals.window_fill, Color32::from_rgb(24, 30, 40));
        assert_eq!(visuals.text_color(), Color32::from_rgb(218, 228, 237));
        assert_eq!(
            visuals.selection.stroke.color,
            Color32::from_rgb(99, 231, 195)
        );
        assert_eq!(visuals.selection.bg_fill, Color32::from_rgb(25, 82, 82));
        theme.preset = Preset::Paper;
        theme.apply(&ctx);
        assert!(!ctx.global_style().visuals.dark_mode);
        assert_eq!(
            ctx.global_style().visuals.panel_fill,
            Color32::from_rgb(253, 246, 227)
        );
        theme.preset = Preset::Fay;
        theme.apply(&ctx);
        assert_eq!(ctx.global_style().visuals, *visuals);
    }

    #[test]
    fn edits_persist_per_preset_and_reset_independently() {
        let mut theme = Theme::default();
        let orange = Color32::from_rgb(252, 180, 90);
        theme.edit(Role::Accent, orange);
        theme.preset = Preset::Snow;
        assert_eq!(
            theme.visuals().selection.stroke.color,
            Preset::Snow.color(Role::Accent)
        );
        theme.edit(Role::Accent, Color32::BLACK);
        theme.edit(Role::Panel, Color32::WHITE);
        let saved = ron::to_string(&theme).unwrap();
        let mut theme: Theme = ron::from_str(&saved).unwrap();
        assert_eq!(theme.preset, Preset::Snow);
        assert_eq!(theme.visuals().selection.stroke.color, Color32::BLACK);
        theme.edit(Role::Accent, Preset::Snow.color(Role::Accent));
        assert_eq!(theme.visuals().window_fill, Color32::WHITE);
        theme.edit(Role::Panel, Preset::Snow.color(Role::Panel));
        assert!(!theme.edits.contains_key(&Preset::Snow));
        theme.preset = Preset::Fay;
        assert_eq!(theme.visuals().selection.stroke.color, orange);
    }

    #[test]
    fn clicking_reset_repaints_and_marks_only_the_active_preset_changed() {
        let ctx = egui::Context::default();
        let lang = I18n::new(Language::Dutch);
        let mut theme = Theme::default();
        theme.edit(Role::Text, Color32::WHITE);
        theme.preset = Preset::Paper;
        theme.edit(Role::Accent, Color32::BLACK);
        theme.apply(&ctx);
        let mut center = egui::Pos2::ZERO;
        let _ = ctx.run_ui(Default::default(), |ui| {
            center = theme.reset_button(ui, &lang).rect.center();
        });
        let click = |pressed| egui::Event::PointerButton {
            pos: center,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let input = egui::RawInput {
            events: vec![egui::Event::PointerMoved(center), click(true), click(false)],
            ..Default::default()
        };
        let mut changed = false;
        let _ = ctx.run_ui(input, |ui| {
            changed |= theme.reset_button(ui, &lang).changed();
        });
        assert!(changed);
        assert_eq!(
            ctx.global_style().visuals.selection.stroke.color,
            Preset::Paper.color(Role::Accent)
        );
        assert_eq!(theme.edits.len(), 1);
        assert_eq!(theme.color(Preset::Fay, Role::Text), Color32::WHITE);
    }

    #[test]
    fn presets_and_conflicting_overrides_keep_the_settings_legible() {
        for preset in Preset::ALL {
            let mut theme = Theme {
                preset,
                ..Default::default()
            };
            for override_color in [None, Some(Color32::WHITE), Some(Color32::BLACK)] {
                if let Some(color) = override_color {
                    for role in [
                        Role::Accent,
                        Role::Text,
                        Role::Panel,
                        Role::Control,
                        Role::Selection,
                    ] {
                        theme.edit(role, color);
                    }
                }
                let v = theme.visuals();
                let accent = v.selection.stroke.color;
                assert_eq!(v.dark_mode, !preset.light());
                assert!(contrast(accent, button_text(accent)) >= 4.5);
                for surface in [
                    v.window_fill,
                    v.panel_fill,
                    v.widgets.inactive.bg_fill,
                    v.selection.bg_fill,
                ] {
                    assert!(contrast(v.text_color(), surface) >= 4.5, "{preset:?}");
                    assert!(contrast(accent, surface) >= 3., "{preset:?}");
                }
                assert!(
                    contrast(v.text_color(), v.widgets.hovered.bg_fill) >= 4.5,
                    "{preset:?}"
                );
            }
        }
    }
}
