use eframe::egui::{self, Color32, ColorImage, Mesh, Painter, Rect, TextureHandle, pos2, vec2};
use serde::{Deserialize, Serialize};

pub fn mini_size((w, h): (u32, u32), limit: egui::Vec2) -> egui::Vec2 {
    let dims = vec2(w.max(1) as f32, h.max(1) as f32);
    let pitch = (limit / dims).min_elem();
    dims * if pitch >= 2. { pitch.floor() } else { pitch }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default = "Spacing::classic")]
pub struct Spacing {
    pub enabled: bool,
    pub gap: u8,
    pub light: u16,
    pub dark_off: bool,
    pub vivid: bool,
    pub bloom: u8,
}

impl Default for Spacing {
    fn default() -> Self {
        Self::bk_light()
    }
}

impl Spacing {
    pub(crate) fn classic() -> Self {
        Self {
            enabled: true,
            gap: 52,
            light: 155,
            dark_off: false,
            vivid: false,
            bloom: 0,
        }
    }
}

fn mask(profile: impl Fn(f32) -> f32) -> ColorImage {
    let mut image = ColorImage::filled([48, 48], Color32::TRANSPARENT);
    for y in 0..48 {
        for x in 0..48 {
            let r = vec2(x as f32 - 23.5, y as f32 - 23.5).length() / 48.;
            image[(x, y)] =
                Color32::from_white_alpha((profile(r).clamp(0., 1.) * 255.).round() as u8);
        }
    }
    image
}

fn lens(gap: u8, pitch: f32) -> ColorImage {
    let radius = ((100 - gap.clamp(10, 75)) as f32 * 0.005).max(0.8 / pitch);
    mask(|r| (radius - r) * pitch + 0.5)
}

fn coverage(image: &ColorImage) -> f32 {
    image.pixels.iter().map(|p| p.a() as f32).sum::<f32>() / (255. * image.pixels.len() as f32)
}

fn glow(core: &ColorImage) -> ColorImage {
    let falloff = |r: f32| (-19. * r * r).exp();
    let gain = (0.75 - coverage(core)).max(0.10) / (9. * coverage(&mask(falloff)));
    mask(|r| gain * falloff(r))
}

fn colors([r, g, b]: [u8; 3], light: u16) -> (Color32, Color32, Color32) {
    let peak = r.max(g).max(b);
    if peak == 0 {
        return (
            Color32::from_rgb(16, 20, 27),
            Color32::TRANSPARENT,
            Color32::TRANSPARENT,
        );
    }
    let gain = light.clamp(50, 250) as f32 / 100.;
    let lift = ((peak as f32 * gain - 135.).max(0.) * 0.42).min(140.) as u8;
    let exposure = gain.min(255. / f32::from(peak));
    let hot = |c: u8| (c as f32 * exposure).round() as u8;
    let tint = |c: u8| (c as f32 * gain * 0.78).round() as u8;
    (
        Color32::from_rgb(hot(r), hot(g), hot(b)),
        Color32::from_rgb_additive(tint(r), tint(g), tint(b)),
        Color32::from_rgb_additive(lift, lift, lift),
    )
}

impl Spacing {
    pub fn bk_light() -> Self {
        Self {
            enabled: true,
            gap: 50,
            light: 180,
            dark_off: true,
            vivid: true,
            bloom: 50,
        }
    }

    pub(crate) fn emit(self, rgb: [u8; 3]) -> (Color32, Color32, Color32, Color32) {
        let (core, halo, highlight) = self.lens_colors(rgb);
        let amount = f32::from(self.bloom.min(100)) / 100.;
        if self.vivid && amount > 0. && halo != Color32::TRANSPARENT {
            // Preserve hue in the halo when the brightest channel clips.
            let [r, g, b] = rgb;
            let peak = f32::from(r.max(g).max(b));
            let intensity = f32::from(halo.r().max(halo.g()).max(halo.b())) * amount * amount;
            let channel = |value: u8| (intensity * (f32::from(value) / peak).powi(2)).round() as u8;
            let near = Color32::from_rgb_additive(channel(r), channel(g), channel(b));
            return (
                core,
                near,
                highlight.gamma_multiply(amount),
                near.gamma_multiply(0.35 * amount),
            );
        }
        let soft = halo.gamma_multiply(amount * amount);
        (
            core,
            soft,
            highlight.gamma_multiply(amount),
            soft.gamma_multiply(amount),
        )
    }

    fn lens_colors(self, rgb: [u8; 3]) -> (Color32, Color32, Color32) {
        let peak = rgb[0].max(rgb[1]).max(rgb[2]);
        if !self.dark_off || peak >= 68 {
            return colors(rgb, self.light);
        }
        let dim = Color32::from_rgb(7 + rgb[0] / 12, 9 + rgb[1] / 12, 13 + rgb[2] / 12);
        if peak <= 42 {
            return (dim, Color32::TRANSPARENT, Color32::TRANSPARENT);
        }
        let t = f32::from(peak - 42) / 26.;
        let fade = t * t * (3. - 2. * t);
        let (core, glow, spot) = colors(rgb, self.light);
        (
            dim.lerp_to_gamma(core, fade),
            glow.gamma_multiply(fade),
            spot.gamma_multiply(fade),
        )
    }
}

struct Optics {
    key: (u8, u32, bool),
    core: TextureHandle,
    glow: TextureHandle,
    highlight: TextureHandle,
    spill: TextureHandle,
}

#[derive(Default)]
pub struct Leds {
    pub spacing: Spacing,
    cache: Option<Optics>,
}

impl Leds {
    pub fn draw(&mut self, painter: &Painter, rect: Rect, width: usize, pixels: &[[u8; 3]]) {
        let pitch = rect.width() / width as f32;
        let key = (
            self.spacing.gap,
            (pitch * painter.ctx().pixels_per_point()).round() as u32,
            self.spacing.vivid,
        );
        if self.cache.as_ref().is_none_or(|last| last.key != key) {
            let core = lens(key.0, key.1.max(3) as f32);
            let halo = if self.spacing.vivid {
                mask(|r| (-42. * r * r).exp() * 0.88)
            } else {
                glow(&core)
            };
            let radius = (coverage(&core) / std::f32::consts::PI).sqrt();
            let highlight = mask(|r| (-3.5 * (r / radius).powi(2)).exp());
            let load = |name: &str, image| {
                painter
                    .ctx()
                    .load_texture(name, image, egui::TextureOptions::LINEAR)
            };
            self.cache = Some(Optics {
                key,
                core: load("LED lens", core),
                glow: load("LED glow", halo),
                highlight: load("LED highlight", highlight),
                spill: load("LED bloom", mask(|r| (-24. * r * r).exp() * 0.13)),
            });
        }
        let optics = self.cache.as_ref().unwrap();
        let mut mesh = Mesh::with_texture(optics.core.id());
        let mut halos = Mesh::with_texture(optics.glow.id());
        let mut highlights = Mesh::with_texture(optics.highlight.id());
        let mut bloom = Mesh::with_texture(optics.spill.id());
        let uv = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
        painter.rect_filled(rect.expand(4.), 3., Color32::from_rgb(5, 8, 13));
        for (i, &rgb) in pixels.iter().enumerate() {
            let corner = rect.min + vec2((i % width) as f32, (i / width) as f32) * pitch;
            let (core, halo, highlight, spill) = self.spacing.emit(rgb);
            let cell = Rect::from_min_size(corner, vec2(pitch, pitch));
            mesh.add_rect_with_uv(cell, uv, core);
            if halo != Color32::TRANSPARENT {
                halos.add_rect_with_uv(cell.expand(pitch), uv, halo);
                if spill != Color32::TRANSPARENT {
                    bloom.add_rect_with_uv(cell.expand(3. * pitch), uv, spill);
                }
            }
            if highlight != Color32::TRANSPARENT {
                highlights.add_rect_with_uv(cell, uv, highlight);
            }
        }
        painter.add(mesh);
        if !halos.is_empty() {
            painter.add(halos);
        }
        if !bloom.is_empty() {
            painter.with_clip_rect(rect).add(bloom);
        }
        if !highlights.is_empty() {
            painter.add(highlights);
        }
    }
}

#[test]
fn new_previews_use_the_panel_preset_without_overwriting_saved_values() {
    let style = Spacing::default();
    assert!(style.enabled && style.dark_off && style.vivid);
    assert_eq!((style.gap, style.light, style.bloom), (50, 180, 50));
    let saved: Spacing = ron::from_str("(enabled:false,gap:62,light:120,bloom:38)").unwrap();
    assert!(!saved.enabled && !saved.dark_off && !saved.vivid);
    assert_eq!((saved.gap, saved.light, saved.bloom), (62, 120, 38));
}

#[test]
fn vivid_reduces_color_bleed_and_keeps_white_neutral() {
    let vivid = Spacing::bk_light();
    let previous = Spacing {
        vivid: false,
        bloom: 50,
        ..vivid
    };
    let red = [255, 40, 85];
    let (core, halo, _, spill) = vivid.emit(red);
    let (before, old_halo, _, old_spill) = previous.emit(red);
    assert_eq!(core, before);
    assert!(halo.r() > 0 && halo.b() * 3 < old_halo.b());
    assert!(spill.r() < old_spill.r());
    let white = vivid.emit([255; 3]).1;
    assert_eq!((white.r(), white.g()), (white.b(), white.b()));
    assert!(
        !ron::from_str::<Spacing>("(enabled:true,light:180,bloom:50)")
            .unwrap()
            .vivid
    );
}

#[test]
fn zero_bloom_is_core_only_and_exposure_preserves_red() {
    let mut look = Spacing::bk_light();
    let red = [255, 40, 62];
    let (core, near, _, far) = look.emit(red);
    assert_eq!(core, Color32::from_rgb(255, 40, 62));
    assert!(near.r() > far.r() && far.r() > 0);
    look.bloom = 0;
    for light in [50, 135, 175, 250] {
        look.light = light;
        for rgb in [red, [255; 3], [48, 0, 0], [0; 3]] {
            let (_, near, spot, far) = look.emit(rgb);
            assert_eq!([near, spot, far], [Color32::TRANSPARENT; 3]);
        }
    }
}

#[test]
fn dark_lenses_ignore_gain_without_dimming_bright_ink() {
    let legacy: Spacing = ron::from_str("(enabled:true,gap:48,light:165)").unwrap();
    assert!(!legacy.dark_off);
    for light in 50..=250 {
        let dark = Spacing {
            light,
            dark_off: true,
            ..legacy
        };
        for rgb in [[0, 0, 0], [6, 11, 41], [3, 6, 21]] {
            let (core, halo, spot) = dark.lens_colors(rgb);
            assert_eq!(core, Spacing { light: 50, ..dark }.lens_colors(rgb).0);
            assert!(core.b() <= 16);
            assert_eq!((halo, spot), (Color32::TRANSPARENT, Color32::TRANSPARENT));
        }
        for rgb in [[3, 67, 68], [255, 18, 55], [97, 220, 255]] {
            assert_eq!(dark.lens_colors(rgb), colors(rgb, light));
        }
    }
}

#[test]
fn gap_changes_lens_diameter_while_retaining_bright_centers() {
    let wide = lens(70, 10.);
    let narrow = lens(20, 10.);
    assert_eq!(wide[(24, 24)], Color32::WHITE);
    assert_eq!(narrow[(0, 0)], Color32::TRANSPARENT);
    assert!(wide[(12, 24)].a() < narrow[(12, 24)].a());
}

#[test]
fn smaller_lenses_preserve_light_and_unlit_pixels_stay_dark() {
    for pitch in [3., 4., 6., 10., 20.] {
        for gap in [10, 30, 50, 65, 75] {
            let core = lens(gap, pitch);
            let total = coverage(&core) + 9. * coverage(&glow(&core));
            assert!(
                (total - 0.75).abs() < 0.035,
                "pitch {pitch} gap {gap} = {total}"
            );
        }
    }
    assert_eq!(colors([0; 3], 250), colors([0; 3], 50));
    assert!(colors([99, 32, 12], 155).0.r() > colors([99, 32, 12], 100).0.r());
}
