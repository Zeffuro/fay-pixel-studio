use super::*;
use crate::settings::EditorDefaults;

fn binding(key: &str) -> Binding {
    Binding {
        key: key.into(),
        ..Default::default()
    }
}

#[test]
fn legacy_settings_are_unbound_and_disabled_bindings_round_trip_without_registering() {
    let mut defaults: EditorDefaults = ron::from_str("()").unwrap();
    assert_eq!(defaults.hotkeys, Options::default());
    defaults
        .hotkeys
        .bindings
        .insert(Control::Stop, binding("F8"));
    let saved: EditorDefaults = ron::from_str(&ron::to_string(&defaults).unwrap()).unwrap();
    assert_eq!(saved.hotkeys, defaults.hotkeys);
    let state = Registrations::apply(&saved.hotkeys, |_| panic!("disabled"));
    assert!(state.active.is_empty() && state.errors.is_empty());
}

#[test]
fn picker_only_offers_unique_modified_nonrepeating_shortcuts() {
    let mut ids = std::collections::BTreeSet::new();
    for modifier in MODIFIERS {
        for &key in KEYS {
            let key = Binding {
                modifiers: modifier.into(),
                key: key.into(),
            }
            .hotkey()
            .unwrap();
            assert!(!key.repeat && key.mods.bits().count_ones() >= 2 && ids.insert(key.id()));
        }
    }
    assert!(binding("MediaPlayPause").hotkey().is_none());
    assert!(
        Binding {
            modifiers: "".into(),
            key: "A".into()
        }
        .hotkey()
        .is_none()
    );
}

#[test]
fn ambiguous_and_reserved_bindings_never_dispatch_or_block_unrelated_controls() {
    let options = Options {
        enabled: true,
        bindings: BTreeMap::from([
            (Control::Manual, binding("F5")),
            (Control::Stop, binding("F5")),
            (Control::Blank, binding("F6")),
            (Control::Next, binding("F7")),
            (Control::Show, binding("invalid")),
        ]),
    };
    let taken = binding("F6").hotkey().unwrap();
    let next = binding("F7").hotkey().unwrap();
    let mut attempted = Vec::new();
    let state = Registrations::apply(&options, |key| {
        attempted.push(key);
        key != taken
    });
    assert_eq!(attempted, [next, taken]);
    assert_eq!(state.active, [(next, Control::Next)]);
    for control in [Control::Manual, Control::Stop] {
        assert_eq!(state.errors[&control], "hotkeys-conflict");
    }
    for control in [Control::Blank, Control::Show] {
        assert_eq!(state.errors[&control], "hotkeys-failed");
    }
    let retry = Registrations::apply(&options, |_| true);
    assert!(retry.active.contains(&(taken, Control::Blank)));
}

#[test]
fn presses_wake_root_once_and_disable_discards_queued_input() {
    let ctx = Context::default();
    for _ in 0..3 {
        let _ = ctx.run_ui(Default::default(), |_| {});
    }
    let (tx, rx) = std::sync::mpsc::channel();
    ctx.set_request_repaint_callback(move |info| tx.send(info.viewport_id).unwrap());
    let key = binding("F3").hotkey().unwrap();
    let inbox = Arc::new(Inbox {
        ctx,
        state: Mutex::new(State {
            active: vec![(key, Control::Resume)],
            ..Default::default()
        }),
    });
    let mut shortcuts = Shortcuts {
        inbox: Some(inbox.clone()),
        errors: Default::default(),
        manager: None,
    };
    let press = GlobalHotKeyEvent {
        id: key.id(),
        state: HotKeyState::Pressed,
    };
    inbox.receive(GlobalHotKeyEvent {
        state: HotKeyState::Released,
        ..press
    });
    assert!(rx.try_recv().is_err());
    assert_eq!(shortcuts.take(), Presses::default());
    inbox.receive(press);
    assert_eq!(rx.try_recv().unwrap(), ViewportId::ROOT);
    assert_eq!(shortcuts.take().command, Some(Control::Resume));
    assert_eq!(shortcuts.take(), Presses::default());
    inbox.receive(press);
    shortcuts.configure(&Options::default());
    assert_eq!(shortcuts.take(), Presses::default());
    inbox.receive(press);
    assert_eq!(shortcuts.take(), Presses::default());
    shortcuts.stop();
    assert!(shortcuts.inbox.is_none());
}

#[test]
fn focus_and_transport_survive_either_order_and_never_cross_a_rebind() {
    let stop = binding("F3").hotkey().unwrap();
    let show = binding("F5").hotkey().unwrap();
    let inbox = Arc::new(Inbox {
        ctx: Context::default(),
        state: Mutex::new(State {
            active: vec![(stop, Control::Stop), (show, Control::Show)],
            ..Default::default()
        }),
    });
    let mut shortcuts = Shortcuts {
        inbox: Some(inbox.clone()),
        errors: Default::default(),
        manager: None,
    };
    let press = |key: HotKey| {
        inbox.receive(GlobalHotKeyEvent {
            id: key.id(),
            state: HotKeyState::Pressed,
        })
    };
    for pair in [[stop, show], [show, stop]] {
        pair.into_iter().for_each(press);
        assert_eq!(
            shortcuts.take(),
            Presses {
                show: true,
                command: Some(Control::Stop)
            }
        );
        assert_eq!(shortcuts.take(), Presses::default());
    }
    press(stop);
    press(show);
    shortcuts.unregister();
    press(stop);
    inbox.state.lock().unwrap().active = vec![(stop, Control::Resume)];
    assert_eq!(shortcuts.take(), Presses::default());
    press(stop);
    assert_eq!(shortcuts.take().command, Some(Control::Resume));
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires xvfb-run and xdotool"]
fn isolated_x11_registration_dispatch_and_release() {
    use std::{process::Command, time::Duration};
    const FIXTURE: &str = "FAY_HOTKEY_XVFB";
    if std::env::var_os(FIXTURE).is_none() {
        let status = Command::new("xvfb-run")
            .arg("-a")
            .arg(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "hotkeys::tests::isolated_x11_registration_dispatch_and_release",
            ])
            .env_remove("WAYLAND_DISPLAY")
            .env("XDG_SESSION_TYPE", "x11")
            .env(FIXTURE, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let mut shortcuts = Shortcuts::default();
    let options = Options {
        enabled: true,
        bindings: BTreeMap::from([(Control::Show, binding("J"))]),
    };
    shortcuts.start(&Context::default(), &options);
    let key = binding("J").hotkey().unwrap();
    let inbox = shortcuts.inbox.clone().unwrap();
    assert_eq!(inbox.state.lock().unwrap().active, [(key, Control::Show)]);
    let other = GlobalHotKeyManager::new().unwrap();
    assert!(other.register(key).is_err());
    assert!(
        Command::new("xdotool")
            .args(["key", "ctrl+alt+j"])
            .status()
            .unwrap()
            .success()
    );
    let received = (0..100).find_map(|_| {
        std::thread::sleep(Duration::from_millis(10));
        shortcuts.take().show.then_some(Control::Show)
    });
    assert_eq!(received, Some(Control::Show));
    shortcuts.configure(&Options::default());
    assert!((0..20).any(|_| other.register(key).is_ok()));
    shortcuts.configure(&options);
    assert_eq!(shortcuts.errors[&Control::Show], "hotkeys-failed");
    drop(other);
    assert!((0..20).any(|_| {
        std::thread::sleep(Duration::from_millis(10));
        shortcuts.configure(&options);
        inbox.state.lock().unwrap().active == [(key, Control::Show)]
    }));
    shortcuts.stop();
    let other = GlobalHotKeyManager::new().unwrap();
    assert!((0..20).any(|_| other.register(key).is_ok()));
    other.unregister(key).unwrap();
}
