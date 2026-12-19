use anyhow::{Context, Result, bail, ensure};
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

mod options;
use options::{Options, Prompt};

pub const VIDEOS: &[&str] = &["mp4", "m4v", "mov", "webm", "avi", "mkv"];
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);

pub fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| VIDEOS.iter().any(|kind| ext.eq_ignore_ascii_case(kind)))
}

pub fn managed(path: &Path) -> bool {
    static ROOT: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| {
        crate::startup::dirs()
            .ok()
            .map(|dirs| dirs.data_local_dir().join("profiles"))
    });
    let Some(root) = ROOT.as_ref() else {
        return false;
    };
    let Some(directory) = path.parent() else {
        return false;
    };
    directory
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit()))
        && ["media", "video"]
            .iter()
            .any(|kind| directory.parent() == Some(root.join(kind).as_path()))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Playlist(String),
    Library,
    Intro(Box<crate::stream::IntroTarget>),
    GoalIntro(Box<crate::football::feed::GoalIntro>),
    Layer(String),
    Replace(String, usize, Box<pixel_core::Layer>),
}

#[derive(Debug)]
pub struct Imported {
    path: PathBuf,
    placement: Option<pixel_sources::ImagePlacement>,
    video: Option<Clip>,
}

#[derive(Debug)]
struct Clip {
    size: Option<(u32, u32)>,
    origin: [i32; 2],
    repeat: bool,
    cue_ms: Option<u64>,
}

impl Imported {
    pub fn cue_ms(&self, default: u64) -> u64 {
        self.video
            .as_ref()
            .and_then(|clip| clip.cue_ms)
            .unwrap_or(default)
    }

    pub fn replace_file(self, layer: &mut pixel_core::Layer) {
        layer.settings["path"] = self.path.to_string_lossy().as_ref().into();
        if let Some(duration) = self.video.and_then(|clip| clip.cue_ms) {
            layer.settings["video_ms"] = duration.into();
        } else if let Some(fields) = layer.settings.as_object_mut() {
            fields.remove("video_ms");
        }
    }

    pub fn into_scene(self) -> pixel_core::Scene {
        let mut scene = pixel_show::Project::media_scene(&self.path);
        if let Some(placement) = self.placement {
            placement.apply(&mut scene.layers[0]);
        }
        if let Some(clip) = self.video {
            let layer = &mut scene.layers[0];
            layer.size = clip.size;
            layer.origin = clip.origin;
            layer.settings["repeat"] = clip.repeat.into();
            if let Some(duration) = clip.cue_ms {
                layer.settings["video_ms"] = duration.into();
            }
        }
        scene
    }
}

pub(super) fn library_duration(scene: &pixel_core::Scene) -> Option<u64> {
    scene
        .layers
        .iter()
        .filter(|l| l.kind == "media" && l.visible && l.opacity > 0 && l.tempo > 0)
        .filter_map(|l| {
            let ms = l.settings["video_ms"]
                .as_u64()
                .filter(|n| (100..=120_000).contains(n))?;
            Some(
                (ms * 100)
                    .div_ceil(u64::from(l.tempo))
                    .clamp(100, 3_600_000),
            )
        })
        .max()
}

type Batch = (Target, Vec<Imported>);

struct Request {
    paths: Vec<PathBuf>,
    size: (u32, u32),
    target: Target,
    copy_images: bool,
    root: PathBuf,
}

#[derive(Default)]
pub struct Imports {
    pending: Option<Prompt>,
    job: Option<JoinHandle<Result<(Batch, Staged)>>>,
    cancelled: Arc<AtomicBool>,
}

impl Imports {
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.job.is_some()
    }

    pub fn start(
        &mut self,
        paths: Vec<PathBuf>,
        size: (u32, u32),
        target: Target,
        copy_images: bool,
    ) -> Result<()> {
        let root = crate::startup::dirs()?.data_local_dir().join("profiles");
        self.start_in(paths, size, target, copy_images, root)
    }

    fn start_in(
        &mut self,
        paths: Vec<PathBuf>,
        size: (u32, u32),
        target: Target,
        copy_images: bool,
        root: PathBuf,
    ) -> Result<()> {
        ensure!(!self.busy(), "Media import in progress");
        ensure!(!paths.is_empty(), "Choose media files");
        let size = match &target {
            Target::Replace(_, _, layer) => layer.size.unwrap_or(size),
            _ => size,
        };
        pixel_core::validate_size(size)?;
        let count = paths.iter().filter(|p| is_video(p)).count();
        ensure!(count <= 32, "Select up to 32 videos at a time");
        let intro = matches!(target, Target::Intro(_) | Target::GoalIntro(_));
        ensure!(
            !intro || count == 1 && paths.len() == 1,
            "Choose one intro video"
        );
        let request = Request {
            paths,
            size,
            target,
            copy_images,
            root,
        };
        if count > 0 {
            let mut options = Options::new(size);
            if intro {
                options.duration = options.duration.min(10.8);
                options.repeat = false;
                options.match_cue = false;
            }
            self.pending = Some(Prompt { request, options });
            return Ok(());
        }
        self.launch(request, None)
    }

    fn launch(&mut self, request: Request, options: Option<Options>) -> Result<()> {
        let Request {
            paths,
            size,
            target,
            copy_images,
            root,
        } = request;
        self.cancelled.store(false, Ordering::Relaxed);
        let cancelled = self.cancelled.clone();
        let worker = thread::Builder::new()
            .name("media-import".into())
            .spawn(move || {
                let mut staged = Staged::default();
                let ffmpeg = options.as_ref().map(|_| executable()).transpose()?;
                let stopped = || cancelled.load(Ordering::Relaxed);
                let mut imported = Vec::with_capacity(paths.len());
                for path in paths {
                    ensure!(!stopped(), "Import cancelled");
                    let mut path = std::path::absolute(path)?;
                    let mut placement = None;
                    let mut video = None;
                    if is_video(&path) {
                        let options = options.as_ref().context("Missing video options")?;
                        let (bytes, duration) = convert(
                            ffmpeg.as_deref().context("Missing FFmpeg")?,
                            &path,
                            options,
                            &cancelled,
                        )
                        .with_context(|| path.display().to_string())?;
                        video = Some(options.clip(size, duration));
                        ensure!(!stopped(), "Import cancelled");
                        path =
                            staged.add(&root.join("video"), &path.with_extension("gif"), &bytes)?;
                    } else {
                        let name = path.to_str().context("Unsupported image file name")?;
                        let bytes = if let Target::Replace(_, _, layer) = &target {
                            pixel_sources::validated_image(name, size, &layer.settings, stopped)
                                .with_context(|| name.to_owned())?
                        } else {
                            let (bytes, fit) = pixel_sources::import_image(name, size, stopped)
                                .with_context(|| name.to_owned())?;
                            placement = Some(fit);
                            bytes
                        };
                        if copy_images {
                            path = staged.add(&root.join("media"), &path, &bytes)?;
                        }
                    }
                    imported.push(Imported {
                        path,
                        placement,
                        video,
                    });
                }
                Ok(((target, imported), staged))
            })?;
        self.job = Some(worker);
        Ok(())
    }

    pub fn poll(
        &mut self,
        accept: impl FnOnce(&Target, &[Imported]) -> Result<()>,
    ) -> Option<Result<Batch>> {
        if !self.job.as_ref()?.is_finished() {
            return None;
        }
        let result = self
            .job
            .take()?
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Media worker failed")));
        (!self.cancelled.load(Ordering::Relaxed)).then(|| {
            result.and_then(|(batch, staged)| {
                accept(&batch.0, &batch.1)?;
                staged.finish()?;
                Ok(batch)
            })
        })
    }

    pub fn cancel(&mut self) {
        self.pending = None;
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Drop for Imports {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.job.take() {
            let _ = worker.join();
        }
    }
}

fn executable() -> Result<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| {
            dir.join(if cfg!(windows) {
                "ffmpeg.exe"
            } else {
                "ffmpeg"
            })
        })
        .find(|path| path.is_file())
        .context("Install FFmpeg with fd input support and add it to PATH")
}

fn local_file(path: &Path) -> Result<File> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            bail!("Choose a local video");
        };
        ensure!(
            matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
            "Choose a local video"
        );
    }
    ensure!(
        path.is_absolute() && path.is_file(),
        "Choose a local video file"
    );
    File::open(path).context("Cannot open video")
}

fn convert(
    ffmpeg: &Path,
    path: &Path,
    options: &Options,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, u64)> {
    options.validate()?;
    ensure!(!cancel.load(Ordering::Relaxed), "Import cancelled");
    let file = local_file(path)?;
    let filter = options.filter();
    let duration = format!("{}ms", options.duration_ms());
    let mut command = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    // The only input protocol is the already-open seekable file on stdin.
    command
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-xerror",
            "-protocol_whitelist",
            "fd",
        ])
        .args([
            "-format_whitelist",
            "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi",
        ])
        .args(["-max_alloc", "134217728", "-max_pixels", "16777216"])
        .args(["-threads", "2", "-ss"])
        .arg(format!("{}ms", options.start_ms()))
        .args([
            "-t", &duration, "-i", "fd:", "-map", "0:V:0", "-an", "-sn", "-dn",
        ])
        .args(["-filter_threads", "1", "-vf", &filter, "-frames:v"])
        .arg(options.frames().to_string())
        .arg("-final_delay")
        .arg(options.final_delay().to_string())
        .args(["-f", "gif", "pipe:1"])
        .stdin(file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().context("Cannot start FFmpeg")?;
    let started = Instant::now();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    thread::scope(|scope| {
        let output = scope.spawn(|| read_pipe(stdout, MAX_BYTES + 1));
        let errors = scope.spawn(|| read_pipe(stderr, 4096));
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if !cancel.load(Ordering::Relaxed) && started.elapsed() < TIMEOUT => {
                    thread::sleep(Duration::from_millis(25));
                }
                other => {
                    let _ = child.kill();
                    let _ = child.wait();
                    other?;
                    bail!("FFmpeg timed out or was cancelled");
                }
            }
        };
        let stderr = errors.join().unwrap()?;
        ensure!(
            status.success(),
            "FFmpeg ({status}): {}",
            String::from_utf8_lossy(&stderr).trim()
        );
        let data = output.join().unwrap()?;
        ensure!(
            data.len() as u64 <= MAX_BYTES,
            "Video output exceeds 64 MiB"
        );
        ensure!(
            data.starts_with(b"GIF") && data.last() == Some(&0x3b),
            "No complete GIF from FFmpeg"
        );
        let duration = options.inspect(&data, cancel)?;
        Ok((data, duration))
    })
}

fn read_pipe(mut stream: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = vec![];
    stream.by_ref().take(limit).read_to_end(&mut bytes)?;
    io::copy(&mut stream, &mut io::sink())?;
    Ok(bytes)
}

#[derive(Default)]
struct Staged(std::collections::BTreeMap<PathBuf, tempfile::TempPath>);

impl Staged {
    fn add(&mut self, root: &Path, source: &Path, bytes: &[u8]) -> Result<PathBuf> {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        let directory = root.join(format!("{:016x}", hasher.finish()));
        let path = directory.join(source.file_name().context("Missing file name")?);
        ensure!(path.to_str().is_some(), "Unsupported media file name");
        let existing = self.0.get(&path).map_or(path.as_path(), |tmp| tmp.as_ref());
        match existing.symlink_metadata() {
            Ok(meta) => {
                ensure!(
                    meta.is_file() && meta.len() == bytes.len() as u64,
                    "Conflicting media import"
                );
                let mut cached = Vec::new();
                File::open(existing)?
                    .take(meta.len() + 1)
                    .read_to_end(&mut cached)?;
                ensure!(
                    cached == bytes,
                    "Existing media import has different contents"
                );
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir_all(&directory)?;
                let mut file = tempfile::NamedTempFile::new_in(&directory)?;
                file.write_all(bytes)?;
                file.as_file().sync_all()?;
                self.0.insert(path.clone(), file.into_temp_path());
            }
            Err(error) => return Err(error.into()),
        }
        Ok(path)
    }

    fn finish(self) -> Result<()> {
        for (path, tmp) in self.0 {
            tmp.persist_noclobber(path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
fn store(root: &Path, source: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let mut staged = Staged::default();
    let path = staged.add(root, &source.with_extension("gif"), bytes)?;
    staged.finish()?;
    Ok(path)
}

#[cfg(test)]
mod tests;

#[test]
fn intro_video_requires_one_movie_and_cancels_without_replacing_the_rule() -> Result<()> {
    let alerts = crate::stream::Alerts::new(ron::from_str(r#"{"Twitch.chat":()}"#)?);
    let target = Target::Intro(Box::new(alerts.intro_target()));
    let root = tempfile::tempdir()?;
    let mut imports = Imports::default();
    let start = |imports: &mut Imports, paths: Vec<PathBuf>| {
        imports.start_in(paths, (64, 16), target.clone(), false, root.path().into())
    };
    assert!(start(&mut imports, vec!["a.png".into()]).is_err());
    assert!(start(&mut imports, vec!["a.mp4".into(), "b.avi".into()]).is_err());
    start(&mut imports, vec!["a.mp4".into()])?;
    let options = &imports.pending.as_ref().unwrap().options;
    assert_eq!((options.duration_ms(), options.fps), (10_800, 20));
    assert!(!options.repeat && !options.match_cue);
    imports.cancel();
    assert!(!imports.busy());
    assert!(imports.poll(|_, _| unreachable!()).is_none());
    assert!(root.path().read_dir()?.next().is_none());
    Ok(())
}

#[test]
#[ignore = "requires FFmpeg with fd and lavfi support"]
fn ffmpeg_intro_video_trims_a_black_lead_in_after_import_and_reload() -> Result<()> {
    let mut alerts = crate::stream::Alerts::new(ron::from_str(
        r#"{"Twitch.chat":(trim_intro:true,intro_ms:1750)}"#,
    )?);
    let target = alerts.intro_target();
    let root = tempfile::tempdir()?;
    let movie = root.path().join("intro clip.mp4");
    let input = Command::new(executable()?)
        .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("color=black:s=64x16:r=20:d=1,drawbox=color=red:t=fill:enable='gte(t,0.3)'")
        .args(["-c:v", "mpeg4"])
        .arg(&movie)
        .output()?;
    ensure!(
        input.status.success(),
        "{}",
        String::from_utf8_lossy(&input.stderr)
    );
    let original = fs::read(&movie)?;
    let mut imports = Imports::default();
    imports.start_in(
        vec![movie.clone()],
        (64, 16),
        Target::Intro(Box::new(target.clone())),
        false,
        root.path().into(),
    )?;
    imports.confirm()?;
    let item = loop {
        if let Some(result) = imports.poll(|destination, items| {
            assert!(matches!(destination, Target::Intro(t) if alerts.accepts_intro(t)));
            assert_eq!(items.len(), 1);
            Ok(())
        }) {
            break result?.1.pop().unwrap();
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert!(item.path.starts_with(root.path().join("video")));
    assert_eq!(fs::read(&movie)?, original);
    alerts.install_intro(&target, item.into_scene());
    let mut restored = crate::stream::Alerts::new(ron::from_str(&ron::to_string(&alerts.rules)?)?);
    let rule = restored.rules.get_mut("Twitch.chat").unwrap();
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    for trim in [true, false] {
        let sequence = rule.sequence(pixel_show::playback::Interrupt {
            scene: pixel_core::Scene {
                name: "message".into(),
                layers: vec![],
            },
            duration_ms: 3000,
            slot: None,
        });
        assert_eq!(sequence[0].duration_ms, 1750);
        assert_eq!(sequence[1].scene.name, "message");
        let prepared = sequence[0].scene.prepare(&registry, (64, 16))?;
        assert!(prepared.holds_last_frame());
        let mut canvas = pixel_core::Canvas::default();
        prepared.render(0, &mut canvas);
        assert_eq!(canvas.rgb[0][0] > 220, trim);
        prepared.render(1749, &mut canvas);
        assert!(canvas.rgb[0][0] > 220);
        rule.trim_intro = false;
    }
    Ok(())
}
