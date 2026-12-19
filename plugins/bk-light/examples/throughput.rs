use anyhow::{Context, Result, ensure};
use pixel_bk_light::{
    act1025::{Kind, WINDOW, png_payload},
    animation::encode,
    ble::Display,
};
use pixel_outputs::WireFrame;
use std::{
    env,
    time::{Duration, Instant},
};

const DIGITS: [u16; 10] = [
    0b111_101_101_101_111,
    0b010_110_010_010_111,
    0b111_001_111_100_111,
    0b111_001_111_001_111,
    0b101_101_111_001_001,
    0b111_100_111_001_111,
    0b111_100_111_101_111,
    0b111_001_010_010_010,
    0b111_101_111_101_111,
    0b111_101_111_001_111,
];

fn frame(run: usize, n: usize, dense: bool) -> WireFrame {
    let mut pixels = vec![[0, 0, 0]; 1024];
    let mint = [10, 130, 86];
    for (offset, digit, color) in [
        (2, run, [170, 65, 4]),
        (22, n / 100, mint),
        (31, n / 10 % 10, mint),
        (40, n % 10, mint),
    ] {
        for y in 0..10 {
            for x in 0..6 {
                if DIGITS[digit] & (1 << (14 - (y / 2 * 3 + x / 2))) != 0 {
                    pixels[(y + 2) * 64 + offset + x] = color;
                }
            }
        }
    }
    for i in 0..64 {
        pixels[14 * 64 + i] = [6, 14, 24];
        if (n + 64 - i) % 64 < 5 {
            pixels[14 * 64 + i] = [35, 92, 190];
        }
    }
    for i in 0..if dense { 216 } else { 45 } {
        let x = if i % 2 == 0 {
            10 + i / 2 % 10
        } else {
            49 + i / 2 % 14
        };
        let y = 1 + i / 24;
        let v = ((i + 7 * n) % 53) as u8;
        pixels[y * 64 + x] = [v, 13, 72 - v];
    }
    WireFrame {
        panel_id: "bench".into(),
        width: 64,
        height: 16,
        pixels,
    }
}

#[cfg(windows)]
struct Boost(windows::Devices::Bluetooth::BluetoothLEPreferredConnectionParametersRequest);

#[cfg(windows)]
impl Boost {
    fn request(address: &str) -> Result<Self> {
        use windows::Devices::Bluetooth::{
            BluetoothLEDevice, BluetoothLEPreferredConnectionParameters as Params,
            BluetoothLEPreferredConnectionParametersRequestStatus as Status,
        };
        let address = u64::from_str_radix(&address.replace(':', ""), 16)?;
        let device = BluetoothLEDevice::FromBluetoothAddressAsync(address)?.get()?;
        let interval = || device.GetConnectionParameters()?.ConnectionInterval();
        let before = interval()?;
        let guard =
            Self(device.RequestPreferredConnectionParameters(&Params::ThroughputOptimized()?)?);
        let status = guard.0.Status()?;
        ensure!(
            status == Status::Success,
            "Throughput request failed: {status:?}"
        );
        std::thread::sleep(Duration::from_secs(1));
        println!("Connection interval units: {before} -> {}", interval()?);
        Ok(guard)
    }
}

#[cfg(windows)]
impl Drop for Boost {
    fn drop(&mut self) {
        match self.0.Close() {
            Ok(()) => println!("Released throughput request"),
            Err(error) => eprintln!("Releasing throughput request failed: {error}"),
        }
    }
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let suite = args.next().context("png, dense, gif or sustained")?;
    let count = match suite.as_str() {
        "png" | "dense" => 64,
        "gif" => 96,
        "sustained" => 360,
        _ => anyhow::bail!("Unknown suite"),
    };
    let mut trials = Vec::new();
    for spec in args {
        let (mode, size) = spec.split_at_checked(1).context("Expected c244 or f244")?;
        ensure!(
            matches!(mode, "c" | "f"),
            "Expected c for confirmed or f for fast"
        );
        let chunk = size.parse::<usize>()?;
        ensure!((20..=512).contains(&chunk), "Invalid chunk");
        trials.push((chunk, mode == "c"));
    }
    ensure!((1..=9).contains(&trials.len()), "Expected 1 to 9 trials");
    let mut tests = Vec::new();
    for (i, (chunk, confirmed)) in trials.into_iter().enumerate() {
        let run = i + 1;
        let frames: Vec<_> = (0..count)
            .map(|n| (frame(run, n, matches!(suite.as_str(), "dense" | "gif")), 5))
            .collect();
        let data = if suite == "gif" {
            let clip = encode(&frames)?;
            ensure!(clip.data.len() > WINDOW, "Expected multiple windows");
            vec![clip.data]
        } else {
            frames
                .iter()
                .map(|(f, _)| png_payload(f))
                .collect::<Result<Vec<_>, _>>()?
        };
        let kind = if suite == "gif" { Kind::Gif } else { Kind::Png };
        let sizes: Vec<_> = data
            .iter()
            .map(|d| d.len() + 15 * d.len().div_ceil(WINDOW))
            .collect();
        println!(
            "Run {run}: {kind:?} {chunk} confirmed={confirmed} framed bytes {}..{}",
            sizes.iter().min().unwrap(),
            sizes.iter().max().unwrap()
        );
        tests.push((run, kind, chunk, confirmed, data));
    }
    let Ok(address) = env::var("FAY_PANEL") else {
        println!("Offline only. Set FAY_PANEL for temporary playback.");
        return Ok(());
    };
    let mut panel = Display::connect(&address, true)?;
    let info = panel.info();
    println!("{info:?} max chunk {}", info.max_chunk());
    ensure!(info.dimensions() == Some((64, 16)), "64x16 test only");
    for (_, _, chunk, confirmed, _) in &tests {
        panel.check_probe(*chunk, *confirmed)?;
    }
    #[cfg(windows)]
    let _boost = if env::var_os("FAY_BENCH_BOOST").is_some() {
        ensure!(tests.len() <= 3 && count == 64, "Use a short PNG trial");
        Some(Boost::request(&address)?)
    } else {
        None
    };
    let warmup = png_payload(&frame(0, 0, false))?;
    panel.upload(Kind::Png, &warmup)?;
    let started = Instant::now();
    for (run, kind, chunk, confirmed, data) in tests {
        let mut times = Vec::new();
        let start = Instant::now();
        for (n, item) in data.iter().enumerate() {
            ensure!(started.elapsed().as_secs() < 120, "Test time limit");
            #[cfg(windows)]
            ensure!(
                _boost.is_none() || started.elapsed().as_secs() < 30,
                "Boost time limit"
            );
            let now = Instant::now();
            panel
                .probe_upload(kind, item, chunk, confirmed)
                .with_context(|| format!("Run {run} frame {n}"))?;
            times.push(now.elapsed().as_secs_f64() * 1000.);
        }
        let elapsed = start.elapsed().as_secs_f64();
        times.sort_by(f64::total_cmp);
        let len = times.len();
        println!(
            "Run {run} {chunk} confirmed={confirmed} ack={len} seconds={elapsed:.3} uploads/s={:.2} p50={:.1}ms p95={:.1}ms max={:.1}ms",
            len as f64 / elapsed,
            times[len / 2],
            times[(len * 95).div_ceil(100) - 1],
            times[len - 1]
        );
        if kind == Kind::Gif {
            std::thread::sleep(Duration::from_secs(10));
        }
    }
    Ok(())
}
