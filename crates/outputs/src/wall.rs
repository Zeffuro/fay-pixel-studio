use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Panel {
    pub id: String,
    pub name: String,
    pub slot: u8,
    pub width: u32,
    pub height: u32,
    /// Counterclockwise degrees from stage pixels to wire pixels.
    pub rotation: u16,
    pub address: String,
    pub brightness: u8,
}

impl Panel {
    fn adjust(&self, rgb: [u8; 3]) -> [u8; 3] {
        rgb.map(|v| (u16::from(v) * u16::from(self.brightness) / 100) as u8)
    }

    pub fn new(id: impl Into<String>, slot: u8, width: u32, height: u32) -> Self {
        Self {
            id: id.into(),
            name: format!("Panel {}", u16::from(slot) + 1),
            slot,
            width,
            height,
            rotation: 0,
            address: String::new(),
            brightness: 50,
        }
    }

    pub fn stage_size(&self) -> (u32, u32) {
        match self.rotation {
            90 | 270 => (self.height, self.width),
            _ => (self.width, self.height),
        }
    }

    fn grid_position(&self) -> (usize, usize) {
        (usize::from(self.slot % 2), usize::from(self.slot / 2))
    }
}

/// Row-major opaque RGB, already rotated and brightness-adjusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireFrame {
    pub panel_id: String,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 3]>,
}

impl WireFrame {
    pub fn validate(&self) -> Result<(), String> {
        if self.pixels.len() != pixel_count(self.width, self.height)? {
            return Err("Wire frame length does not match panel dimensions".into());
        }
        Ok(())
    }
}

fn pixel_count(width: u32, height: u32) -> Result<usize, String> {
    let count = u64::from(width) * u64::from(height);
    if count == 0 || count > (isize::MAX as u64) / 3 {
        return Err("Invalid RGB frame dimensions".into());
    }
    Ok(count as usize)
}

#[derive(Debug, Clone)]
pub struct Wall {
    panels: Vec<Panel>,
    columns: [u32; 2],
    rows: [u32; 2],
}

impl Wall {
    pub fn panel_program(&self, scene: &pixel_core::PreparedScene) -> Option<crate::PanelProgram> {
        let [panel] = self.panels.as_slice() else {
            return None;
        };
        if panel.rotation != 0 || panel.brightness == 0 || scene.size() != self.size() {
            return None;
        }
        scene.panel_program()
    }

    pub fn native_text(&self, scene: &pixel_core::PreparedScene) -> Option<crate::NativeText> {
        let [panel] = self.panels.as_slice() else {
            return None;
        };
        if panel.rotation != 0 || scene.size() != self.size() {
            return None;
        }
        let mut run = scene.native_text()?.clone();
        run.foreground = panel.adjust(run.foreground);
        for tile in &mut run.tiles {
            if let crate::TextTile::Image(pixels) = tile {
                for pixel in pixels.iter_mut() {
                    *pixel = panel.adjust(*pixel);
                }
            }
        }
        Some(run)
    }

    pub fn timed_text(
        &self,
        scene: &pixel_core::PreparedScene,
        duration_ms: Option<u64>,
    ) -> Option<crate::NativeText> {
        let run = self.native_text(scene)?;
        // Inline banners have a finite blank tail. An edited cue needs the rendered path.
        if run.has_images()
            && (duration_ms.is_none() || duration_ms != scene.suggested_duration_ms())
        {
            return None;
        }
        Some(run)
    }

    pub fn new(mut panels: Vec<Panel>) -> Result<Self, String> {
        if !(1..=4).contains(&panels.len()) {
            return Err("Choose one to four panels".into());
        }
        panels.sort_by_key(|panel| panel.slot);
        let mut columns = [0; 2];
        let mut rows = [0; 2];
        for (index, panel) in panels.iter().enumerate() {
            let previous = &panels[..index];
            if panel.slot >= 4 || previous.iter().any(|p| p.slot == panel.slot) {
                return Err("Each panel needs a different slot from 0 to 3".into());
            }
            if panel.id.trim().is_empty() || previous.iter().any(|p| p.id == panel.id) {
                return Err("Each panel needs a unique, nonempty ID".into());
            }
            let address = panel.address.trim();
            if !address.is_empty()
                && previous
                    .iter()
                    .any(|p| p.address.trim().eq_ignore_ascii_case(address))
            {
                return Err("Each connected panel needs a different address".into());
            }
            if !matches!(panel.rotation, 0 | 90 | 180 | 270) {
                return Err("Panel rotation must be a quarter turn".into());
            }
            if panel.brightness > 100 {
                return Err("Panel brightness must be between 0 and 100".into());
            }
            let (width, height) = panel.stage_size();
            pixel_count(width, height)?;
            let (col, row) = panel.grid_position();
            columns[col] = columns[col].max(width);
            rows[row] = rows[row].max(height);
        }
        let width = columns[0]
            .checked_add(columns[1])
            .ok_or("Wall is too wide")?;
        let height = rows[0].checked_add(rows[1]).ok_or("Wall is too tall")?;
        pixel_count(width, height)?;
        Ok(Self {
            panels,
            columns,
            rows,
        })
    }

    pub fn panels(&self) -> &[Panel] {
        &self.panels
    }

    pub fn size(&self) -> (u32, u32) {
        (self.columns.iter().sum(), self.rows.iter().sum())
    }

    fn origin(&self, panel: &Panel) -> (u32, u32) {
        let (col, row) = panel.grid_position();
        (
            self.columns[..col].iter().sum(),
            self.rows[..row].iter().sum(),
        )
    }

    /// Stage rectangle as (left, top, width, height).
    pub fn bounds(&self, id: &str) -> Option<(u32, u32, u32, u32)> {
        let panel = self.panels.iter().find(|panel| panel.id == id)?;
        let (x, y) = self.origin(panel);
        let (w, h) = panel.stage_size();
        Some((x, y, w, h))
    }

    pub fn moved(&self, id: &str, slot: u8) -> Result<Self, String> {
        let from = self
            .panels
            .iter()
            .find(|p| p.id == id)
            .ok_or("Unknown panel")?
            .slot;
        let mut panels = self.panels.clone();
        for panel in &mut panels {
            if panel.slot == from {
                panel.slot = slot;
            } else if panel.slot == slot {
                panel.slot = from;
            }
        }
        Self::new(panels)
    }

    pub fn split(&self, stage: &[[u8; 3]]) -> Result<Vec<WireFrame>, String> {
        let (width, height) = self.size();
        if stage.len() != pixel_count(width, height)? {
            return Err("Stage pixel count does not match wall dimensions".into());
        }
        let mut frames = Vec::with_capacity(self.panels.len());
        for panel in &self.panels {
            let (left, top) = self.origin(panel);
            let mut pixels = Vec::with_capacity(pixel_count(panel.width, panel.height)?);
            for y in 0..panel.height {
                for x in 0..panel.width {
                    let (sx, sy) = match panel.rotation {
                        90 => (panel.height - 1 - y, x),
                        180 => (panel.width - 1 - x, panel.height - 1 - y),
                        270 => (y, panel.width - 1 - x),
                        _ => (x, y),
                    };
                    let pixel = stage[(top + sy) as usize * width as usize + (left + sx) as usize];
                    pixels.push(panel.adjust(pixel));
                }
            }
            frames.push(WireFrame {
                panel_id: panel.id.clone(),
                width: panel.width,
                height: panel.height,
                pixels,
            });
        }
        Ok(frames)
    }
}
