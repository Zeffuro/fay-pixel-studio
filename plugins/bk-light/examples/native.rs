use anyhow::{Context, Error, Result, ensure};
use pixel_bk_light::ble::{Display, StopwatchAction};
use pixel_outputs::{ClipOutput, NativeText, PanelProgram, TextEffect, TextTile, WireFrame};
use std::env;
use std::thread::sleep;
use std::time::{Duration, Instant};

const SLOTS: &[u8] = &[1, 2, 3, 4, 5, 6];
const GROUPS: [&str; 7] = ["CLOCK", "SCORE", "TIMER", "BARS", "FRAMES", "DRAW", "RGB"];

fn label(name: &str) -> NativeText {
    let mut tiles = Vec::new();
    for letter in name.chars() {
        let rows: [u8; 7] = match letter {
            'Y' => [17, 17, 10, 4, 4, 4, 4],
            '0' => [14, 17, 19, 21, 25, 17, 14],
            '1' => [4, 12, 4, 4, 4, 4, 14],
            '2' => [14, 17, 1, 2, 4, 8, 31],
            '3' => [30, 1, 1, 14, 1, 1, 30],
            '4' => [2, 6, 10, 18, 31, 2, 2],
            '5' => [31, 16, 16, 30, 1, 1, 30],
            '6' => [14, 16, 16, 30, 17, 17, 14],
            '7' => [31, 1, 2, 4, 8, 8, 8],
            '8' => [14, 17, 17, 14, 17, 17, 14],
            '9' => [14, 17, 17, 15, 1, 1, 14],
            'A' => [14, 17, 17, 31, 17, 17, 17],
            'B' => [30, 17, 17, 30, 17, 17, 30],
            'C' => [14, 17, 16, 16, 16, 17, 14],
            'D' => [30, 17, 17, 17, 17, 17, 30],
            'E' => [31, 16, 16, 30, 16, 16, 31],
            'F' => [31, 16, 16, 30, 16, 16, 16],
            'G' => [14, 17, 16, 23, 17, 17, 14],
            'I' => [14, 4, 4, 4, 4, 4, 14],
            'K' => [17, 18, 20, 24, 20, 18, 17],
            'L' => [16, 16, 16, 16, 16, 16, 31],
            'M' => [17, 27, 21, 21, 17, 17, 17],
            'O' => [14, 17, 17, 17, 17, 17, 14],
            'R' => [30, 17, 17, 30, 20, 18, 17],
            'S' => [15, 16, 16, 14, 1, 1, 30],
            'T' => [31, 4, 4, 4, 4, 4, 4],
            'W' => [17, 17, 17, 21, 21, 21, 10],
            _ => unreachable!(),
        };
        let mut glyph = [0; 16];
        let (pairs, _) = glyph[1..15].as_chunks_mut::<2>();
        for (pair, row) in pairs.iter_mut().zip(rows) {
            pair.fill(row.reverse_bits() >> 2);
        }
        tiles.push(TextTile::Glyph(glyph));
    }
    NativeText {
        tiles,
        foreground: [175, 85, 8],
        effect: TextEffect::Fixed,
        speed: 80,
    }
}

fn bands() -> WireFrame {
    let mut pixels = vec![[0; 3]; 1024];
    let (rows, _) = pixels.as_chunks_mut::<64>();
    for row in &mut rows[2..14] {
        row[2..21].fill([95, 0, 0]);
        row[23..41].fill([0, 95, 0]);
        row[43..62].fill([0, 0, 95]);
    }
    WireFrame {
        panel_id: "bench".into(),
        width: 64,
        height: 16,
        pixels,
    }
}

fn hold(ms: u64) {
    sleep(Duration::from_millis(ms));
}

fn run(panel: &mut Display) -> Result<()> {
    use PanelProgram::*;
    let started = Instant::now();
    for group in GROUPS {
        ensure!(started.elapsed().as_secs() < 75, "Bench time limit");
        panel
            .send_text(&label(group))
            .map_err(Error::msg)
            .context(group)?;
        println!(
            "{:6.2}s  {group} label acknowledged",
            started.elapsed().as_secs_f32()
        );
        hold(1600);
        let mut show = |program| -> Result<()> {
            panel
                .send_program(&program)
                .map_err(Error::msg)
                .context(group)?;
            println!("{:6.2}s  sent {program:?}", started.elapsed().as_secs_f32());
            Ok(())
        };
        match group {
            "CLOCK" => {
                show(Clock {
                    style: 1,
                    hour24: true,
                    date: true,
                })?;
                hold(8000);
            }
            "SCORE" => {
                show(Score { home: 2, away: 1 })?;
                hold(4000);
            }
            "TIMER" => {
                show(Stopwatch)?;
                hold(4000);
                panel.stopwatch(StopwatchAction::Pause)?;
                println!("{:6.2}s  sent pause", started.elapsed().as_secs_f32());
                hold(2000);
                panel.stopwatch(StopwatchAction::Start)?;
                println!("{:6.2}s  sent start", started.elapsed().as_secs_f32());
                hold(2000);
            }
            "BARS" => {
                for style in 0..=4 {
                    show(Rhythm {
                        style,
                        levels: [2, 5, 9, 12, 15, 7, 3, 6, 14, 10, 4],
                    })?;
                    hold(750);
                }
            }
            "FRAMES" => {
                for style in 0..=1 {
                    for frame in 0..=7 {
                        show(RhythmFrame { style, frame })?;
                        hold(400);
                    }
                }
            }
            "DRAW" => {
                for i in 0..12 {
                    ensure!(started.elapsed().as_secs() < 75, "Bench time limit");
                    panel.draw_pixel(12 + i, 2 + i, [0, 155, 155])?;
                    hold(70);
                    panel.draw_pixel(51 - i, 2 + i, [150, 0, 95])?;
                    hold(70);
                }
                println!(
                    "{:6.2}s  sent two diagonals",
                    started.elapsed().as_secs_f32()
                );
                hold(2500);
            }
            "RGB" => {
                panel.send_rgb(&bands())?;
                println!("{:6.2}s  sent RGB bands", started.elapsed().as_secs_f32());
                hold(3000);
            }
            _ => unreachable!(),
        }
    }
    Ok(())
}

fn gallery(mut panel: Option<&mut Display>, first: u8) -> Result<()> {
    let start = Instant::now();
    let stamp = |name: &str| {
        println!(
            "{:6.2}s  {}  {name}",
            start.elapsed().as_secs_f32(),
            chrono::Local::now().format("%F %T%.3f %:z")
        )
    };
    let tag = |name: &str, panel: &mut Option<&mut Display>| -> Result<()> {
        ensure!(start.elapsed().as_secs() < 240, "Gallery time limit");
        let text = label(name);
        pixel_bk_light::text_packet(&text)?;
        if let Some(p) = panel {
            p.send_text(&text).map_err(Error::msg)?;
            hold(850);
        }
        stamp(name);
        Ok(())
    };
    for id in first..=25 {
        tag(&format!("CLOCK{id:02}"), &mut panel)?;
        if let Some(p) = &mut panel {
            if let Err(error) = p.test_clock_face(id) {
                if matches!(
                    error.downcast_ref::<pixel_bk_light::act1025::ProtocolError>(),
                    Some(pixel_bk_light::act1025::ProtocolError::Rejected(_))
                ) {
                    println!("CLOCK{id:02} {error}");
                    continue;
                }
                return Err(error);
            }
            hold(3850);
        }
    }
    use TextEffect::*;
    for (id, effect) in [
        (0, Fixed),
        (1, Left),
        (2, Right),
        (5, Blink),
        (6, Breathe),
        (7, Snow),
        (8, Laser),
    ] {
        tag(&format!("E{id}"), &mut panel)?;
        let mut text = label("FAY123");
        text.foreground = [28, 168, 103];
        text.effect = effect;
        pixel_bk_light::text_packet(&text)?;
        if let Some(p) = &mut panel {
            p.send_text(&text).map_err(Error::msg)?;
            hold(3800);
        }
    }
    for style in 0..=4 {
        tag(&format!("BARS{style}"), &mut panel)?;
        if let Some(p) = &mut panel {
            for step in 0..16u8 {
                let levels = std::array::from_fn(|i| (step + i as u8 * 3) % 16);
                p.send_program(&PanelProgram::Rhythm { style, levels })
                    .map_err(Error::msg)?;
                hold(165);
            }
        }
    }
    for style in 0..=1 {
        tag(&format!("FRAME{style}"), &mut panel)?;
        if let Some(p) = &mut panel {
            for frame in 0..=7 {
                p.send_program(&PanelProgram::RhythmFrame { style, frame })
                    .map_err(Error::msg)?;
                stamp(&format!("F{style}/{frame}"));
                hold(600);
            }
        }
    }
    Ok(())
}

fn connect(address: &str) -> Result<Display> {
    let panel = Display::connect(address, true)?;
    println!("{:?}", panel.info());
    ensure!(panel.info().family == 0x83, "64×16 test only");
    Ok(panel)
}

fn restore(mut panel: Display, address: &str) -> Result<()> {
    if let Err(error) = panel.play_slots(SLOTS) {
        eprintln!("Playlist selection failed ({error}). Reconnecting once.");
        drop(panel);
        panel = connect(address)?;
        panel.play_slots(SLOTS).map_err(Error::msg)?;
    }
    println!("Playlist 1–6 acknowledged");
    Ok(())
}

fn main() -> Result<()> {
    for group in GROUPS {
        pixel_bk_light::text_packet(&label(group))?;
    }
    bands().validate().map_err(Error::msg)?;
    println!(
        "Temporary 64×16 test: {}. Returns to slots 1–6.",
        GROUPS.join(", ")
    );
    if env::args().len() == 1 {
        println!("Offline only. Set FAY_PANEL and pass --run for hardware.");
        return Ok(());
    }
    let mode = env::args().nth(1).unwrap();
    let first = match mode.as_str() {
        "--gallery" => 0,
        "--remaining" => 10,
        "--effects" => 26,
        _ => 27,
    };
    let sweep = first <= 26 && env::args().skip(1).eq([mode.as_str(), "--run"]);
    if sweep || (first <= 26 && env::args().len() == 2) {
        gallery(None, first)?;
        if !sweep {
            return Ok(());
        }
    }
    ensure!(
        sweep || env::args().skip(1).eq(["--run"]),
        "Expected [--gallery] --run"
    );
    let address = env::var("FAY_PANEL").context("Set FAY_PANEL to the panel address")?;
    ensure!(!address.trim().is_empty(), "Missing FAY_PANEL address");
    let mut panel = connect(&address)?;
    let result = if sweep {
        gallery(Some(&mut panel), first)
    } else {
        run(&mut panel)
    };
    if let Err(error) = &result {
        eprintln!("Bench failed: {error:#}");
    }
    restore(panel, &address).context("Failed to restore playlist 1–6")?;
    result
}
