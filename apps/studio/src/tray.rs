use crate::hotkeys::{Control, Presses};
use crate::i18n::{I18n, Language};
use eframe::egui::{Context, IconData, ViewportCommand, ViewportId};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

mod transport;
pub(crate) use transport::Stopped;
use transport::{Entry, Menu};

#[cfg(any(windows, target_os = "macos"))]
#[path = "tray/desktop.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "tray/linux.rs"]
mod platform;

const TITLE: &str = "Fay Pixel Studio";
const CHECK_INTERVAL: Duration = Duration::from_secs(5);
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    Show,
    Manual,
    Timed,
    Scene(String),
    Playlist(String),
    Stop,
    Blank,
    Resume,
    Quit,
}

#[derive(Debug, PartialEq)]
enum Input {
    Tray(Action),
    Shortcut(Control),
}

struct Events {
    ctx: Context,
    pending: Mutex<Pending>,
}

#[derive(Default)]
struct Pending {
    show: bool,
    refresh: bool,
    command: Option<Action>,
}

impl Events {
    #[cfg(any(windows, target_os = "macos", test))]
    fn refresh(&self) {
        self.pending.lock().unwrap().refresh = true;
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn send(&self, action: Action) {
        let mut pending = self.pending.lock().unwrap();
        if action == Action::Show {
            pending.show = true;
        } else if pending.command != Some(Action::Quit) {
            pending.command = Some(action);
        }
        drop(pending);
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }
}

pub struct Tray {
    icon: Option<platform::Icon>,
    events: Arc<Events>,
    language: Language,
    menu: Option<Menu>,
    refresh: Instant,
    next_check: Option<Instant>,
}

impl Tray {
    pub fn new(cc: &eframe::CreationContext<'_>, image: &IconData, lang: &I18n) -> Self {
        let events = Arc::new(Events {
            ctx: cc.egui_ctx.clone(),
            pending: Mutex::default(),
        });
        // winit cannot hide or query window visibility on Wayland.
        let icon = cc.winit_window().and_then(|window| {
            window.is_visible()?;
            platform::Icon::new(image, lang, &events)
                .inspect_err(|err| eprintln!("System tray: {err}"))
                .ok()
        });
        Self {
            icon,
            events,
            language: lang.choice,
            menu: None,
            refresh: Instant::now(),
            next_check: None,
        }
    }

    pub fn available(&self) -> bool {
        self.icon.is_some()
    }

    pub fn show(&self) {
        self.events.send(Action::Show);
    }

    pub fn hide(&mut self, ctx: &Context) {
        if self.available() {
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            self.next_check = Some(Instant::now() + CHECK_INTERVAL);
            ctx.request_repaint_after(CHECK_INTERVAL);
        }
    }

    fn input(&mut self, ctx: &Context, presses: Presses) -> Option<Input> {
        if presses.show {
            self.show();
        }
        match (self.update(ctx), presses.command) {
            (None | Some(Action::Show), Some(control)) => Some(Input::Shortcut(control)),
            (action, _) => action.map(Input::Tray),
        }
    }

    pub fn poll(&mut self, ctx: &Context, editor: &mut crate::Editor) -> bool {
        let input = self.input(ctx, editor.settings.hotkeys.take());
        let quit = input == Some(Input::Tray(Action::Quit));
        let clicked = input.is_some();
        if let Some(input) = input {
            match input {
                Input::Tray(action) => editor.tray_action(action, "output-tray"),
                Input::Shortcut(control) => editor.shortcut_action(control),
            }
            editor.refresh_playback();
            ctx.request_repaint();
        }
        self.sync(ctx, editor, clicked);
        quit
    }

    pub fn sync(&mut self, ctx: &Context, editor: &crate::Editor, force: bool) {
        let Some(icon) = &self.icon else { return };
        let now = Instant::now();
        let force = force || self.language != editor.lang.choice;
        if !self.refresh_due(ctx, now, force) {
            return;
        }
        let menu = Menu::new(editor);
        if force || self.menu.as_ref() != Some(&menu) {
            icon.sync(&editor.lang, &menu);
            self.language = editor.lang.choice;
            self.menu = Some(menu);
        }
        self.refresh = now + REFRESH_INTERVAL;
        if force
            || editor.snapshot.playing
            || editor.busy()
            || ctx.input(|i| !i.raw.events.is_empty() || !i.raw.dropped_files.is_empty())
        {
            ctx.request_repaint_after(REFRESH_INTERVAL);
        }
    }

    fn refresh_due(&self, ctx: &Context, now: Instant, force: bool) -> bool {
        if force || now >= self.refresh {
            return true;
        }
        let remaining = self.refresh - now;
        // egui wakes one predicted frame early. Accept that frame instead of spinning.
        if remaining.as_secs_f32() <= ctx.input(|i| i.predicted_dt) {
            return true;
        }
        ctx.request_repaint_after(remaining);
        false
    }

    fn update(&mut self, ctx: &Context) -> Option<Action> {
        let Pending {
            show,
            command,
            refresh,
        } = std::mem::take(&mut *self.events.pending.lock().unwrap());
        let now = Instant::now();
        if refresh {
            self.refresh = now;
        }
        if self.next_check.is_some_and(|deadline| now >= deadline)
            || ctx.input(|i| i.viewport().close_requested())
        {
            if !self.icon.as_ref().is_some_and(platform::Icon::registered) {
                self.icon = None;
            } else if self.next_check.is_some() {
                self.next_check = Some(now + CHECK_INTERVAL);
            }
        }
        if show || command == Some(Action::Quit) || (self.next_check.is_some() && !self.available())
        {
            self.next_check = None;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        } else if let Some(deadline) = self.next_check {
            ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
        }
        command.or_else(|| show.then_some(Action::Show))
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod platform {
    use super::*;

    pub(super) struct Icon;

    impl Icon {
        pub fn new(_: &IconData, _: &I18n, _: &Arc<Events>) -> anyhow::Result<Self> {
            anyhow::bail!("System tray unsupported")
        }

        pub fn sync(&self, _: &I18n, _: &Menu) {}

        pub fn registered(&self) -> bool {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headless() -> (Context, Tray) {
        let ctx = Context::default();
        let lang = I18n::new(Language::English);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let tray = Tray::new(&cc, &crate::artwork::icon(), &lang);
        (ctx, tray)
    }

    #[test]
    fn throttled_refresh_schedules_a_follow_up_even_when_hidden() {
        let (ctx, mut tray) = headless();
        for _ in 0..3 {
            let _ = ctx.run_ui(Default::default(), |_| {});
        }
        let now = Instant::now();
        tray.next_check = Some(now + CHECK_INTERVAL);
        tray.refresh = now + REFRESH_INTERVAL;
        let output = ctx.run_ui(Default::default(), |_| {
            assert!(!tray.refresh_due(&ctx, now, false));
        });
        let delay = output.viewport_output[&ViewportId::ROOT].repaint_delay;
        assert!(delay > Duration::ZERO && delay <= REFRESH_INTERVAL);
        assert!(tray.refresh_due(&ctx, tray.refresh - Duration::from_millis(1), false));
        assert!(tray.refresh_due(&ctx, tray.refresh, false));
        assert!(tray.refresh_due(&ctx, now, true));
    }

    #[test]
    fn opening_the_tray_bypasses_the_delay_without_showing_studio_or_losing_commands() {
        let (ctx, mut tray) = headless();
        tray.refresh = Instant::now() + CHECK_INTERVAL;
        tray.events.send(Action::Stop);
        tray.events.refresh();
        let output = ctx.run_ui(Default::default(), |_| {
            assert_eq!(tray.update(&ctx), Some(Action::Stop));
            assert!(tray.refresh_due(&ctx, Instant::now(), false));
        });
        assert!(
            output.viewport_output[&ViewportId::ROOT]
                .commands
                .is_empty()
        );
        assert_eq!(tray.update(&ctx), None);
    }

    #[test]
    fn unavailable_tray_never_hides_and_lost_tray_restores() {
        let (ctx, mut tray) = headless();
        assert!(!tray.available());
        let output = ctx.run_ui(Default::default(), |_| tray.hide(&ctx));
        let commands = &output.viewport_output[&ViewportId::ROOT].commands;
        assert!(!commands.contains(&ViewportCommand::Visible(false)));
        tray.next_check = Some(Instant::now());
        let output = ctx.run_ui(Default::default(), |_| assert!(tray.update(&ctx).is_none()));
        assert!(
            output.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::Visible(true))
        );
        assert!(tray.next_check.is_none());
    }

    #[test]
    fn show_wakes_an_idle_root_viewport_without_quitting() {
        let (ctx, mut tray) = headless();
        for _ in 0..3 {
            let _ = ctx.run_ui(Default::default(), |_| {});
        }
        let (tx, rx) = std::sync::mpsc::channel();
        ctx.set_request_repaint_callback(move |info| tx.send(info).unwrap());
        tray.events.send(Action::Show);
        let wake = rx.try_recv().unwrap();
        assert_eq!(
            (wake.viewport_id, wake.delay),
            (ViewportId::ROOT, Duration::ZERO)
        );
        let output = ctx.run_ui(Default::default(), |_| {
            assert_eq!(tray.update(&ctx), Some(Action::Show))
        });
        assert!(
            output.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::Focus)
        );
    }

    #[test]
    fn quit_survives_a_second_click_and_restores_before_prompt() {
        let (ctx, mut tray) = headless();
        tray.events.send(Action::Quit);
        tray.events.send(Action::Show);
        let mut quits = 0;
        let output = ctx.run_ui(Default::default(), |_| {
            quits += usize::from(tray.update(&ctx) == Some(Action::Quit));
        });
        assert_eq!(quits, 1);
        let commands = &output.viewport_output[&ViewportId::ROOT].commands;
        assert!(commands.starts_with(&[
            ViewportCommand::Visible(true),
            ViewportCommand::Minimized(false),
            ViewportCommand::Focus,
        ]));
        assert!(tray.update(&ctx).is_none());
    }

    #[test]
    fn focus_from_either_source_preserves_a_stop_and_quit_keeps_priority() {
        let (ctx, mut tray) = headless();
        for show in [false, true] {
            if !show {
                tray.show();
            }
            let mut input = None;
            let output = ctx.run_ui(Default::default(), |_| {
                input = tray.input(
                    &ctx,
                    Presses {
                        show,
                        command: Some(Control::Stop),
                    },
                );
            });
            assert_eq!(input, Some(Input::Shortcut(Control::Stop)));
            assert!(
                output.viewport_output[&ViewportId::ROOT]
                    .commands
                    .contains(&ViewportCommand::Focus)
            );
            assert_eq!(tray.input(&ctx, Presses::default()), None);
        }
        tray.events.send(Action::Quit);
        assert_eq!(
            tray.input(
                &ctx,
                Presses {
                    show: true,
                    command: Some(Control::Resume)
                }
            ),
            Some(Input::Tray(Action::Quit))
        );
        assert_eq!(tray.input(&ctx, Presses::default()), None);
    }

    #[test]
    fn opening_studio_does_not_swallow_stop() {
        let (ctx, mut tray) = headless();
        tray.events.send(Action::Stop);
        tray.show();
        let output = ctx.run_ui(Default::default(), |_| {
            assert_eq!(tray.update(&ctx), Some(Action::Stop));
        });
        assert!(
            output.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::Focus)
        );
    }

    #[test]
    fn playback_commands_leave_the_window_hidden() {
        let (ctx, mut tray) = headless();
        for action in [
            Action::Manual,
            Action::Timed,
            Action::Blank,
            Action::Resume,
            Action::Stop,
            Action::Scene("snow".into()),
            Action::Playlist("Winter".into()),
        ] {
            tray.events.send(action.clone());
            let mut received = None;
            let output = ctx.run_ui(Default::default(), |_| {
                received = tray.update(&ctx);
            });
            assert_eq!(received, Some(action));
            assert!(
                !output.viewport_output[&ViewportId::ROOT]
                    .commands
                    .iter()
                    .any(|c| matches!(c, ViewportCommand::Visible(true) | ViewportCommand::Focus))
            );
        }
    }
}
