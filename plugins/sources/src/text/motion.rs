use super::Text;

pub(super) const DIRECTIONS: &[(&str, &str)] = &[
    ("right", "sources-scroll-right"),
    ("right-up", "sources-scroll-right-up"),
    ("up-right", "sources-scroll-up-right"),
    ("up-steep-right", "sources-scroll-up-steep-right"),
    ("up", "sources-scroll-up"),
    ("up-steep-left", "sources-scroll-up-steep-left"),
    ("up-left", "sources-scroll-up-left"),
    ("left-up", "sources-scroll-left-up"),
    ("left", "sources-scroll-left"),
    ("left-down", "sources-scroll-left-down"),
    ("down-left", "sources-scroll-down-left"),
    ("down-steep-left", "sources-scroll-down-steep-left"),
    ("down", "sources-scroll-down"),
    ("down-steep-right", "sources-scroll-down-steep-right"),
    ("down-right", "sources-scroll-down-right"),
    ("right-down", "sources-scroll-right-down"),
];

pub(super) fn vector(name: Option<&str>) -> (f64, f64) {
    let index = DIRECTIONS
        .iter()
        .position(|&(id, _)| Some(id) == name)
        .unwrap_or(8);
    match index {
        0 => (1., 0.),
        4 => (0., -1.),
        8 => (-1., 0.),
        12 => (0., 1.),
        _ => {
            let angle = index as f64 * std::f64::consts::FRAC_PI_8;
            (angle.cos(), -angle.sin())
        }
    }
}

impl Text {
    pub(super) fn travel(&self) -> u64 {
        // A centered pass ends as soon as either axis fully clears the panel.
        let w = f64::from(self.size.0) + f64::from(self.style.width);
        let h = f64::from(self.size.1) + f64::from(self.style.height);
        (w / self.direction.0.abs())
            .min(h / self.direction.1.abs())
            .ceil() as u64
    }

    pub(super) fn period(&self) -> u64 {
        if !self.continuous {
            return self.travel() + self.gap;
        }
        let w = f64::from(self.style.width) / self.direction.0.abs();
        let h = f64::from(self.style.height) / self.direction.1.abs();
        w.min(h).ceil() as u64 + self.gap
    }

    pub(super) fn positions(&self, ms: u64, mut paint: impl FnMut((i32, i32))) {
        if !self.continuous || self.speed == 0 {
            paint(self.position(ms));
            return;
        }
        let travel = self.travel();
        let period = self.period();
        let offset = match self.direction {
            (_, 0.) => u64::from(self.size.0),
            (0., _) => u64::from(self.size.1),
            _ => travel / 2,
        };
        let distance = u128::from(ms) * u128::from(self.speed) / 1000;
        let first = ((distance + u128::from(offset)) % u128::from(period)) as u64;
        for step in (first..travel).step_by(period as usize) {
            paint(self.origin(step, travel));
        }
    }

    pub(super) fn position(&self, ms: u64) -> (i32, i32) {
        let x = self.size.0 as i32 - self.style.width;
        let y = self.size.1 as i32 - self.style.height;
        if self.speed == 0 {
            return ((x / 2).max(0), y.div_euclid(2));
        }
        let travel = self.travel();
        let distance = u128::from(ms) * u128::from(self.speed) / 1000;
        let step = if self.repeat {
            distance % u128::from(travel + self.gap)
        } else {
            distance.min(u128::from(travel))
        };
        self.origin(step as u64, travel)
    }

    fn origin(&self, step: u64, travel: u64) -> (i32, i32) {
        let x = self.size.0 as i32 - self.style.width;
        let y = self.size.1 as i32 - self.style.height;
        let t = step as f64 - travel as f64 / 2.;
        let axis = |span: i32, v: f64| {
            if v == 0. {
                span.div_euclid(2)
            } else {
                (f64::from(span) / 2. + v * t).round() as i32
            }
        };
        (axis(x, self.direction.0), axis(y, self.direction.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::Source;
    use serde_json::json;

    fn frame(text: &Text, ms: u64) -> Vec<[u8; 4]> {
        let mut pixels = vec![[0; 4]; (text.size.0 * text.size.1) as usize];
        text.paint(ms, &mut pixels);
        pixels
    }

    #[test]
    fn continuous_scroll_moves_one_pixel_through_the_seam_in_both_axes() {
        for (dir, dx, dy) in [
            ("left", -1, 0),
            ("right", 1, 0),
            ("up", 0, -1),
            ("down", 0, 1),
        ] {
            for label in ["F", "FAY PIXEL STUDIO"] {
                for gap in [0, 3] {
                    let text = Text::new(
                        &json!({
                            "text": label, "font": "tiny", "ticker": true, "repeat": true,
                            "repeat_mode": "continuous", "gap": gap, "speed": 100, "direction": dir,
                            "outline": 1, "shadow": true, "shadow_x": 2, "shadow_y": -2, "opacity": 50
                        }),
                        (32, 24),
                    );
                    let extent = if dx == 0 {
                        text.style.height
                    } else {
                        text.style.width
                    };
                    let steps = (extent + gap) as u64;
                    assert_eq!(text.duration_ms(), Some(steps * 10));
                    let mut previous = frame(&text, 0);
                    for step in 1..=steps {
                        let pixels = frame(&text, step * 10);
                        assert!(pixels.iter().any(|p| p[3] > 0));
                        for y in 0..24 {
                            for x in 0..32 {
                                let (i, j) = (x - dx, y - dy);
                                if (0..32).contains(&i) && (0..24).contains(&j) {
                                    assert_eq!(
                                        pixels[(y * 32 + x) as usize],
                                        previous[(j * 32 + i) as usize]
                                    );
                                }
                            }
                        }
                        previous = pixels;
                    }
                    assert_eq!(previous, frame(&text, 0));
                }
            }
        }
    }

    #[test]
    fn continuous_repeat_keeps_the_gap_and_respects_scroll_and_repeat_switches() {
        let mut cfg = json!({
            "font": "tiny",
            "text": "F",
            "repeat": true,
            "repeat_mode": "continuous",
            "gap": 2,
            "scroll": true,
            "speed": 100
        });
        let fixed = Text::new(&cfg, (32, 5));
        assert_eq!(fixed.duration_ms(), None);
        assert_eq!(frame(&fixed, 0), frame(&fixed, u64::MAX));
        cfg["ticker"] = true.into();
        let text = Text::new(&cfg, (32, 5));
        let row: Vec<_> = frame(&text, 0)[..32].iter().map(|p| p[3] > 0).collect();
        assert_eq!(row, (0..32).map(|x| x % 5 < 3).collect::<Vec<_>>());
        assert_eq!(frame(&text, u64::MAX), frame(&text, u64::MAX % 50));
        cfg["repeat"] = false.into();
        let once = Text::new(&cfg, (32, 5));
        assert_eq!(once.duration_ms(), Some(590));
        assert!(frame(&once, 350).iter().all(|p| p[3] == 0));
    }

    #[test]
    fn continuous_repeats_keep_each_styled_copy_separate_in_all_directions() {
        for &(name, _) in DIRECTIONS {
            let text = Text::new(
                &json!({
                    "font": "tiny",
                    "text": "ABCDE",
                    "repeat": true,
                    "repeat_mode": "continuous",
                    "ticker": true,
                    "gap": 0,
                    "direction": name,
                    "speed": 23,
                    "outline": 1,
                    "shadow": true,
                    "opacity": 50
                }),
                (64, 32),
            );
            let duration = text.duration_ms().unwrap();
            assert_eq!(frame(&text, 0), frame(&text, duration));
            for ms in (0..duration).step_by(40) {
                let pixels = frame(&text, ms);
                assert!(pixels.iter().any(|p| p[3] != 0), "{name} {ms}");
                assert!(
                    pixels.iter().all(|p| matches!(p[3], 0 | 128)),
                    "{name} {ms}"
                );
            }
        }
    }

    #[test]
    fn all_directions_cross_center_and_clear_including_spread() {
        let mut distinct = std::collections::BTreeSet::new();
        for &(name, _) in DIRECTIONS {
            let mut cfg = json!({
                "text": "A",
                "font": "tiny",
                "direction": name,
                "ticker": true,
                "speed": 100,
                "outline": 1,
                "shadow": true,
                "shadow_size": 2,
                "shadow_y": -3,
                "shadow_x": 2
            });
            let text = Text::new(&cfg, (64, 16));
            let last = text.travel() * 10;
            let (x, y) = text.position(0);
            let (end_x, end_y) = text.position(last);
            distinct.insert((end_x - x, end_y - y));
            let mut pixels = vec![[0; 4]; 1024];
            for time in [0, last, u64::MAX, last / 2] {
                pixels.fill([0; 4]);
                text.paint(time, &mut pixels);
                assert_eq!(
                    pixels.iter().any(|p| p[3] > 0),
                    time == last / 2,
                    "{name} at {time}"
                );
            }
            cfg["repeat"] = true.into();
            let repeated = Text::new(&cfg, (64, 16));
            assert_eq!(repeated.position(repeated.duration_ms().unwrap()), (x, y));
        }
        assert_eq!(distinct.len(), 16);
    }
}
