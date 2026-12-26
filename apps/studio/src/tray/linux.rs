use super::{Action, Arc, Entry, Events, I18n, IconData, Menu, TITLE};
use ksni::{
    MenuItem,
    blocking::{Handle, TrayMethods},
    menu::{CheckmarkItem, StandardItem, SubMenu},
};

pub(super) struct Icon(Handle<Item>);

struct Labels {
    show: String,
    mode: String,
    manual: String,
    timed: String,
    scenes: String,
    playlists: String,
    stop: String,
    blank: String,
    resume: String,
    quit: String,
}

impl Labels {
    fn new(lang: &I18n, menu: &Menu) -> Self {
        let label = |key| lang.t(key).replace('_', "__");
        Self {
            show: menu.show_label(lang).replace('_', "__"),
            mode: label("tray-mode"),
            manual: label("scene-mode"),
            timed: label("playlist-mode"),
            scenes: Menu::target_label(lang, lang.t("scenes"), menu.scenes.is_empty())
                .replace('_', "__"),
            playlists: Menu::target_label(
                lang,
                lang.t("tray-playlists"),
                menu.playlists.is_empty(),
            )
            .replace('_', "__"),
            stop: label("tray-stop"),
            blank: label("tray-blank"),
            resume: label("tray-resume"),
            quit: label("tray-quit"),
        }
    }
}

impl Icon {
    pub fn new(image: &IconData, lang: &I18n, events: &Arc<Events>) -> anyhow::Result<Self> {
        let mut data = image.rgba.clone();
        for pixel in data.as_chunks_mut::<4>().0 {
            pixel.rotate_right(1);
        }
        let item = Item {
            image: ksni::Icon {
                width: image.width.try_into()?,
                height: image.height.try_into()?,
                data,
            },
            labels: Labels::new(lang, &Menu::default()),
            state: Menu::default(),
            events: events.clone(),
        };
        Ok(Self(item.spawn()?))
    }

    pub fn sync(&self, lang: &I18n, menu: &Menu) {
        self.0.update(|item| {
            item.labels = Labels::new(lang, menu);
            item.state.clone_from(menu);
        });
    }

    pub fn registered(&self) -> bool {
        !self.0.is_closed()
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        self.0.shutdown();
    }
}

struct Item {
    image: ksni::Icon,
    labels: Labels,
    state: Menu,
    events: Arc<Events>,
}

fn command(label: &str, action: Action, enabled: bool, checked: Option<bool>) -> MenuItem<Item> {
    let activate = Box::new(move |item: &mut Item| {
        if enabled {
            item.events.send(action.clone());
        }
    });
    if let Some(checked) = checked {
        CheckmarkItem {
            label: label.to_owned(),
            enabled,
            checked,
            activate,
            ..Default::default()
        }
        .into()
    } else {
        StandardItem {
            label: label.to_owned(),
            enabled,
            activate,
            ..Default::default()
        }
        .into()
    }
}

fn submenu(label: &str, submenu: Vec<MenuItem<Item>>) -> MenuItem<Item> {
    SubMenu {
        label: label.to_owned(),
        enabled: !submenu.is_empty(),
        submenu,
        ..Default::default()
    }
    .into()
}

fn targets(label: &str, entries: &[Entry], action: fn(String) -> Action) -> MenuItem<Item> {
    let items = entries
        .iter()
        .map(|entry| {
            command(
                &entry.label.replace('_', "__"),
                action(entry.id.clone()),
                entry.enabled,
                Some(entry.active),
            )
        })
        .collect();
    submenu(label, items)
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        env!("CARGO_PKG_NAME").into()
    }

    fn title(&self) -> String {
        TITLE.into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.image.clone()]
    }

    fn activate(&mut self, _: i32, _: i32) {
        self.events.send(Action::Show);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let labels = &self.labels;
        let state = &self.state;
        vec![
            command(&labels.show, Action::Show, true, None),
            MenuItem::Separator,
            submenu(
                &labels.mode,
                vec![
                    command(
                        &labels.manual,
                        Action::Manual,
                        state.can_manual,
                        Some(state.manual),
                    ),
                    command(
                        &labels.timed,
                        Action::Timed,
                        state.can_timed,
                        Some(state.timed),
                    ),
                ],
            ),
            targets(&labels.scenes, &state.scenes, Action::Scene),
            targets(&labels.playlists, &state.playlists, Action::Playlist),
            command(&labels.stop, Action::Stop, state.can_stop, None),
            command(
                &labels.blank,
                Action::Blank,
                state.can_blank,
                Some(state.blanked),
            ),
            command(&labels.resume, Action::Resume, state.can_resume, None),
            MenuItem::Separator,
            command(&labels.quit, Action::Quit, true, None),
        ]
    }

    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        false
    }
}

#[test]
fn menu_preserves_target_ids_and_ignores_disabled_clicks() {
    use ksni::Tray;

    let mut item = Item {
        image: ksni::Icon {
            width: 1,
            height: 1,
            data: vec![0; 4],
        },
        labels: Labels::new(&I18n::new(crate::i18n::Language::English), &Menu::default()),
        state: Menu {
            playlists: vec![Entry {
                id: "summer".into(),
                label: "Sun_day".into(),
                enabled: true,
                active: true,
            }],
            blanked: true,
            ..Menu::default()
        },
        events: Arc::new(Events {
            ctx: Default::default(),
            pending: Default::default(),
        }),
    };
    let menu = item.menu();
    let MenuItem::SubMenu(scenes) = &menu[3] else {
        panic!()
    };
    assert!(!scenes.enabled);
    let MenuItem::SubMenu(playlists) = &menu[4] else {
        panic!()
    };
    let MenuItem::Checkmark(playlist) = &playlists.submenu[0] else {
        panic!()
    };
    assert_eq!(playlist.label, "Sun__day");
    assert!(playlist.checked && playlist.enabled);
    let MenuItem::Checkmark(blank) = &menu[6] else {
        panic!()
    };
    assert!(blank.checked && !blank.enabled);
    (blank.activate)(&mut item);
    assert!(item.events.pending.lock().unwrap().command.is_none());
    (playlist.activate)(&mut item);
    assert_eq!(
        item.events.pending.lock().unwrap().command.take(),
        Some(Action::Playlist("summer".into()))
    );
}
