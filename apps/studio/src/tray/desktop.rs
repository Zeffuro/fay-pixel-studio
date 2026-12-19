use super::{Action, Arc, Events, I18n, IconData, TITLE};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuEventHandler, MenuItem},
};

pub(super) struct Icon {
    tray: TrayIcon,
    show: MenuItem,
    quit: MenuItem,
    previous: Option<MenuEventHandler>,
}

impl Icon {
    pub fn new(image: &IconData, lang: &I18n, events: &Arc<Events>) -> anyhow::Result<Self> {
        let show = MenuItem::new(lang.t("tray-show"), true, None);
        let quit = MenuItem::new(lang.t("tray-quit"), true, None);
        let menu = Menu::with_items(&[&show, &quit])?;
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
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
                && id == tray_id
                && let Some(events) = clicks.upgrade()
            {
                events.send(Action::Show);
            }
        }));
        let show_id = show.id().clone();
        let quit_id = quit.id().clone();
        let events = Arc::downgrade(events);
        let previous = MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            if let Some(events) = events.upgrade() {
                if event.id == show_id {
                    events.send(Action::Show);
                } else if event.id == quit_id {
                    events.send(Action::Quit);
                }
            }
        })));
        Ok(Self {
            tray,
            show,
            quit,
            previous,
        })
    }

    pub fn localize(&self, lang: &I18n) {
        self.show.set_text(lang.t("tray-show"));
        self.quit.set_text(lang.t("tray-quit"));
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
