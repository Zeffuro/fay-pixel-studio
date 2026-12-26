use super::{I18n, Server, setup_url};
use eframe::egui;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(super) struct Source {
    pub name: &'static str,
    pub suffix: &'static str,
}

pub(super) const SOURCES: [Source; 4] = [
    Source {
        name: "Fay-LED",
        suffix: "?led",
    },
    Source {
        name: "Fay-LED-Overlay",
        suffix: "?led&transparent",
    },
    Source {
        name: "Fay-Pixels",
        suffix: "",
    },
    Source {
        name: "Fay-Pixels-Overlay",
        suffix: "?transparent",
    },
];

impl Source {
    pub fn label(&self, lang: &I18n) -> String {
        let style = if self.suffix.contains("led") {
            "obs-leds"
        } else {
            "obs-pixels"
        };
        let background = if self.suffix.contains("transparent") {
            "obs-alpha"
        } else {
            "obs-black"
        };
        format!("{} · {}", lang.t(style), lang.t(background))
    }
}

struct Ticket {
    path: String,
    location: String,
    created: Instant,
}

#[derive(Clone, Default)]
pub(super) struct Launch(Arc<Mutex<Option<Ticket>>>);

impl Launch {
    // Keep the reusable source URL out of the browser's command line.
    pub(super) fn issue(&self, base: &str, location: String) -> std::io::Result<String> {
        let path = format!("/open/{}", crate::local_http::token()?);
        let url = format!(
            "{}{}",
            base.trim_end_matches('/').rsplit_once('/').unwrap().0,
            path
        );
        *self.0.lock().unwrap() = Some(Ticket {
            path,
            location,
            created: Instant::now(),
        });
        Ok(url)
    }

    pub fn take(&self, route: &str) -> Option<String> {
        let mut slot = self.0.lock().unwrap();
        if slot.as_ref()?.path != route {
            return None;
        }
        let ticket = slot.take()?;
        (ticket.created.elapsed() < Duration::from_secs(60)).then_some(ticket.location)
    }
}

impl Server {
    pub(super) fn open_setup(&self, ctx: &egui::Context, lang: &I18n, width: u32, height: u32) {
        let mut location = setup_url(&self.url, "?led", width, height);
        location.push('#');
        let mut text = url::form_urlencoded::Serializer::new(String::new());
        text.append_pair("how", &lang.t("obs-how"))
            .append_pair("tip", &lang.t("obs-tip"));
        for source in SOURCES {
            text.append_pair(source.name, &source.label(lang));
        }
        location.push_str(&text.finish());
        let Ok(url) = self.launch.issue(&self.url, location) else {
            return;
        };
        #[cfg(windows)]
        if popup(&url) {
            return;
        }
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }
}

#[cfg(windows)]
fn popup(url: &str) -> bool {
    ["ProgramFiles(x86)", "ProgramFiles"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|dir| std::path::PathBuf::from(dir).join("Microsoft/Edge/Application/msedge.exe"))
        .any(|edge| {
            edge.is_file()
                && std::process::Command::new(edge)
                    .arg(format!("--app={url}"))
                    .arg("--window-size=660,520")
                    .spawn()
                    .is_ok()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tickets_hide_the_key_and_expire_after_one_use() {
        let launch = Launch::default();
        let base = "http://127.0.0.1:1234/private/";
        let ticket = launch.issue(base, base.to_owned()).unwrap();
        assert!(!ticket.contains("private"));
        let url = url::Url::parse(&ticket).unwrap();
        assert!(launch.take("/").is_none());
        assert_eq!(launch.take(url.path()).as_deref(), Some(base));
        assert!(launch.take(url.path()).is_none());
        let ticket = launch.issue(base, base.to_owned()).unwrap();
        launch.0.lock().unwrap().as_mut().unwrap().created -= Duration::from_secs(61);
        assert!(
            launch
                .take(url::Url::parse(&ticket).unwrap().path())
                .is_none()
        );
    }
}
