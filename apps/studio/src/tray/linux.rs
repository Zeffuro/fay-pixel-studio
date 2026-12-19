use super::{Action, Arc, Events, I18n, IconData, TITLE};
use ksni::{
    MenuItem,
    blocking::{Handle, TrayMethods},
    menu::StandardItem,
};

pub(super) struct Icon(Handle<Item>);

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
            show: lang.t("tray-show"),
            quit: lang.t("tray-quit"),
            events: events.clone(),
        };
        Ok(Self(item.spawn()?))
    }

    pub fn localize(&self, lang: &I18n) {
        self.0.update(|item| {
            item.show = lang.t("tray-show");
            item.quit = lang.t("tray-quit");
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
    show: String,
    quit: String,
    events: Arc<Events>,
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
        vec![
            StandardItem {
                label: self.show.clone(),
                activate: Box::new(|item: &mut Self| item.events.send(Action::Show)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: self.quit.clone(),
                activate: Box::new(|item: &mut Self| item.events.send(Action::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }

    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        false
    }
}
