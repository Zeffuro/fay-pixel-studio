use super::{Action, Arc, Entry, Events, I18n, IconData, Menu, TITLE};
use std::{cell::RefCell, collections::HashMap, sync::Mutex};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{
        CheckMenuItem, Menu as NativeMenu, MenuEvent, MenuEventHandler, MenuId, MenuItem,
        PredefinedMenuItem, Submenu,
    },
};

type Actions = HashMap<MenuId, Action>;

struct Targets {
    submenu: Submenu,
    rows: RefCell<Vec<(String, CheckMenuItem)>>,
}

impl Targets {
    fn new(label: String) -> Self {
        Self {
            submenu: Submenu::new(label, false),
            rows: RefCell::default(),
        }
    }

    fn sync(
        &self,
        label: String,
        entries: &[Entry],
        action: fn(String) -> Action,
        actions: &mut Actions,
    ) {
        self.submenu.set_text(label);
        let mut rows = self.rows.borrow_mut();
        // Never reassign a native command ID to another scene or playlist.
        let retained = rows
            .iter()
            .zip(entries)
            .take_while(|((id, _), entry)| *id == entry.id)
            .count();
        while rows.len() > retained {
            rows.pop();
            self.submenu.remove_at(rows.len());
        }
        for (index, entry) in entries.iter().enumerate() {
            let label = entry.label.replace('&', "&&");
            let item = if index < retained {
                let item = &rows[index].1;
                item.set_text(label);
                item.set_enabled(entry.enabled);
                item.set_checked(entry.active);
                item
            } else {
                let item = CheckMenuItem::new(label, entry.enabled, entry.active, None);
                if let Err(err) = self.submenu.append(&item) {
                    eprintln!("System tray: {err}");
                    break;
                }
                rows.push((entry.id.clone(), item));
                &rows[index].1
            };
            if entry.enabled {
                actions.insert(item.id().clone(), action(entry.id.clone()));
            }
        }
        self.submenu.set_enabled(!rows.is_empty());
    }
}

pub(super) struct Icon {
    tray: TrayIcon,
    show: MenuItem,
    mode: Submenu,
    manual: CheckMenuItem,
    timed: CheckMenuItem,
    scenes: Targets,
    playlists: Targets,
    stop: MenuItem,
    blank: CheckMenuItem,
    resume: MenuItem,
    quit: MenuItem,
    actions: Arc<Mutex<Actions>>,
    previous: Option<MenuEventHandler>,
}

fn label(lang: &I18n, key: &str) -> String {
    lang.t(key).replace('&', "&&")
}

impl Icon {
    pub fn new(image: &IconData, lang: &I18n, events: &Arc<Events>) -> anyhow::Result<Self> {
        let show = MenuItem::new(label(lang, "tray-show"), true, None);
        let manual = CheckMenuItem::new(label(lang, "scene-mode"), false, false, None);
        let timed = CheckMenuItem::new(label(lang, "playlist-mode"), false, false, None);
        let mode = Submenu::with_items(label(lang, "tray-mode"), true, &[&manual, &timed])?;
        let scenes = Targets::new(label(lang, "scenes"));
        let playlists = Targets::new(label(lang, "tray-playlists"));
        let stop = MenuItem::new(label(lang, "tray-stop"), false, None);
        let blank = CheckMenuItem::new(label(lang, "tray-blank"), false, false, None);
        let resume = MenuItem::new(label(lang, "tray-resume"), false, None);
        let quit = MenuItem::new(label(lang, "tray-quit"), true, None);
        let menu = NativeMenu::with_items(&[
            &show,
            &PredefinedMenuItem::separator(),
            &mode,
            &scenes.submenu,
            &playlists.submenu,
            &stop,
            &blank,
            &resume,
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;
        let image = tray_icon::Icon::from_rgba(image.rgba.clone(), image.width, image.height)?;
        let tray = TrayIconBuilder::new()
            .with_icon(image)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        // On Windows build() can succeed before Explorer accepts the icon.
        tray.set_tooltip(Some(TITLE))?;
        let tray_id = tray.id().clone();
        let clicks = Arc::downgrade(events);
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                id,
                button,
                button_state,
                ..
            } = event
                && id == tray_id
                && let Some(events) = clicks.upgrade()
            {
                match (button, button_state) {
                    (MouseButton::Left, MouseButtonState::Up) => events.send(Action::Show),
                    (MouseButton::Right, MouseButtonState::Down) => events.refresh(),
                    _ => {}
                }
            }
        }));
        let actions = Arc::new(Mutex::new(Actions::from([
            (show.id().clone(), Action::Show),
            (quit.id().clone(), Action::Quit),
        ])));
        let dispatch = actions.clone();
        let events = Arc::downgrade(events);
        let previous = MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            let action = dispatch.lock().unwrap().get(&event.id).cloned();
            if let (Some(events), Some(action)) = (events.upgrade(), action) {
                events.send(action);
            }
        })));
        Ok(Self {
            tray,
            show,
            mode,
            manual,
            timed,
            scenes,
            playlists,
            stop,
            blank,
            resume,
            quit,
            actions,
            previous,
        })
    }

    pub fn sync(&self, lang: &I18n, menu: &Menu) {
        self.show.set_text(menu.show_label(lang).replace('&', "&&"));
        self.mode.set_text(label(lang, "tray-mode"));
        self.manual.set_text(label(lang, "scene-mode"));
        self.manual.set_enabled(menu.can_manual);
        self.manual.set_checked(menu.manual);
        self.timed.set_text(label(lang, "playlist-mode"));
        self.timed.set_enabled(menu.can_timed);
        self.timed.set_checked(menu.timed);
        self.stop.set_text(label(lang, "tray-stop"));
        self.stop.set_enabled(menu.can_stop);
        self.blank.set_text(label(lang, "tray-blank"));
        self.blank.set_enabled(menu.can_blank);
        self.blank.set_checked(menu.blanked);
        self.resume.set_text(label(lang, "tray-resume"));
        self.resume.set_enabled(menu.can_resume);
        self.quit.set_text(label(lang, "tray-quit"));
        let mut actions = Actions::new();
        for (id, action, enabled) in [
            (self.show.id(), Action::Show, true),
            (self.manual.id(), Action::Manual, menu.can_manual),
            (self.timed.id(), Action::Timed, menu.can_timed),
            (self.stop.id(), Action::Stop, menu.can_stop),
            (self.blank.id(), Action::Blank, menu.can_blank),
            (self.resume.id(), Action::Resume, menu.can_resume),
            (self.quit.id(), Action::Quit, true),
        ] {
            if enabled {
                actions.insert(id.clone(), action);
            }
        }
        self.scenes.sync(
            Menu::target_label(lang, lang.t("scenes"), menu.scenes.is_empty()).replace('&', "&&"),
            &menu.scenes,
            Action::Scene,
            &mut actions,
        );
        self.playlists.sync(
            Menu::target_label(lang, lang.t("tray-playlists"), menu.playlists.is_empty())
                .replace('&', "&&"),
            &menu.playlists,
            Action::Playlist,
            &mut actions,
        );
        *self.actions.lock().unwrap() = actions;
    }

    pub fn registered(&self) -> bool {
        self.tray.set_tooltip(Some(TITLE)).is_ok()
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        MenuEvent::set_event_handler(self.previous.take());
    }
}

#[cfg(all(test, windows))]
#[test]
fn target_updates_restore_checks_and_retire_old_commands() {
    let targets = Targets::new("Scenes".into());
    let _root = NativeMenu::with_items(&[&targets.submenu]).unwrap();
    let update = |entries: &[Entry]| {
        let mut actions = Actions::new();
        targets.sync("Scenes".into(), entries, Action::Scene, &mut actions);
        actions
    };
    let mut entry = Entry {
        id: "first".into(),
        label: "A & B".into(),
        enabled: true,
        active: true,
    };
    let actions = update(std::slice::from_ref(&entry));
    assert!(targets.submenu.is_enabled());
    let original = targets.rows.borrow()[0].1.clone();
    assert_eq!(original.text(), "A && B");
    assert_eq!(actions[original.id()], Action::Scene("first".into()));

    original.set_checked(false);
    entry.enabled = false;
    entry.label = "Renamed".into();
    assert!(update(std::slice::from_ref(&entry)).is_empty());
    assert!(targets.submenu.is_enabled());
    assert!(original.is_checked());
    assert!(!original.is_enabled());
    assert_eq!(original.text(), "Renamed");

    entry.id = "second".into();
    entry.enabled = true;
    let actions = update(std::slice::from_ref(&entry));
    assert!(!actions.contains_key(original.id()));
    assert_eq!(targets.submenu.items().len(), 1);
    assert_eq!(
        actions[targets.rows.borrow()[0].1.id()],
        Action::Scene("second".into())
    );
    assert!(update(&[]).is_empty());
    assert!(targets.submenu.items().is_empty());
    assert!(!targets.submenu.is_enabled());
    update(&[entry]);
    assert!(targets.submenu.is_enabled());
    assert!(targets.rows.borrow()[0].1.is_enabled());
}
