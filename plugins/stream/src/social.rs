use crate::network::HTTPS;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

mod page;
#[cfg(test)]
mod tests;
pub mod vault;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    YouTube,
    Twitch,
    Instagram,
    TikTok,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Metric {
    Subscribers,
    Views,
    Videos,
    Followers,
    Following,
    Posts,
    Likes,
}

impl Metric {
    pub fn id(self) -> &'static str {
        match self {
            Self::Followers => "followers",
            Self::Following => "following",
            Self::Posts => "posts",
            Self::Subscribers => "subscribers",
            Self::Views => "views",
            Self::Videos => "videos",
            Self::Likes => "likes",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    #[default]
    Public,
    Official,
    Blade,
}

impl Platform {
    pub const ALL: [Self; 4] = [Self::YouTube, Self::Twitch, Self::Instagram, Self::TikTok];

    pub fn name(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::Twitch => "Twitch",
            Self::Instagram => "Instagram",
            Self::TikTok => "TikTok",
        }
    }

    pub fn metrics(self) -> &'static [Metric] {
        use Metric::*;
        match self {
            Self::YouTube => &[Subscribers, Views, Videos],
            Self::Twitch => &[Followers],
            Self::Instagram => &[Followers, Following, Posts],
            Self::TikTok => &[Followers, Following, Likes, Videos],
        }
    }

    pub fn sources(self) -> &'static [Source] {
        use Source::*;
        match self {
            Self::YouTube | Self::Twitch => &[Public],
            Self::Instagram => &[Public, Official, Blade],
            Self::TikTok => &[Public, Official],
        }
    }
}

impl Source {
    pub fn interval(self) -> Duration {
        Duration::from_secs(match self {
            Self::Public => 300,
            Self::Official => 120,
            Self::Blade => 21600,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub platform: Platform,
    pub source: Source,
    pub metric: Metric,
    pub username: String,
    pub account: String,
}

#[derive(Default, Clone)]
pub struct Credentials {
    pub client: String,
    pub token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Count {
    pub value: u64,
    pub approximate: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Handle,
    Account,
    Credentials,
    Unavailable,
    Network,
    Rounded,
    File,
}

type Result<T> = std::result::Result<T, Error>;

fn private_header(raw: &str) -> Result<ureq::http::HeaderValue> {
    let mut value = ureq::http::HeaderValue::from_str(raw).map_err(|_| Error::Credentials)?;
    value.set_sensitive(true);
    Ok(value)
}

impl Profile {
    pub fn new(platform: Platform) -> Self {
        Self {
            platform,
            source: Source::Public,
            metric: platform.metrics()[0],
            username: String::new(),
            account: String::new(),
        }
    }

    pub fn normalized(&self) -> Self {
        let mut p = self.clone();
        p.username = p
            .username
            .trim()
            .trim_start_matches('@')
            .to_ascii_lowercase();
        p.account = if p.platform == Platform::Instagram && p.source == Source::Official {
            p.account.trim().to_owned()
        } else {
            String::new()
        };
        p
    }

    pub fn validate(&self, credentials: &Credentials) -> Result<()> {
        if !self.platform.metrics().contains(&self.metric)
            || !self.platform.sources().contains(&self.source)
        {
            return Err(Error::Unavailable);
        }
        let name = &self.username;
        if !(name.is_empty() && self.source == Source::Official)
            && (name.is_empty()
                || name.len() > 30
                || name.starts_with(['.', '-'])
                || !name.bytes().all(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(c, b'_' | b'.')
                        || (c == b'-' && self.platform == Platform::YouTube)
                }))
        {
            return Err(Error::Handle);
        }
        if self.platform == Platform::Instagram
            && self.source == Source::Official
            && (!(5..=30).contains(&self.account.len())
                || !self.account.bytes().all(|c| c.is_ascii_digit())
                || (!name.is_empty() && self.metric == Metric::Following))
        {
            return Err(Error::Account);
        }
        let token = credentials.token.trim();
        let client = credentials.client.trim();
        if self.source == Source::Official && token.is_empty()
            || self.source == Source::Blade
                && (token.is_empty() || client.is_empty())
                && !(name == "socialblade" && token.is_empty() && client.is_empty())
        {
            return Err(Error::Credentials);
        }
        Ok(())
    }

    pub fn fetch(&self, credentials: &Credentials, cancelled: impl Fn() -> bool) -> Result<Count> {
        self.fetch_inner(credentials, cancelled, false)
            .map(|values| values[0].1)
    }

    pub fn fetch_metrics(
        &self,
        credentials: &Credentials,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<(Metric, Count)>> {
        self.fetch_inner(credentials, cancelled, true)
    }

    fn collect_metrics(
        &self,
        all: bool,
        parse: impl Fn(&Self) -> Result<Count>,
    ) -> Result<Vec<(Metric, Count)>> {
        let mut values = vec![(self.metric, parse(self)?)];
        if all {
            for &metric in self.platform.metrics() {
                if metric != self.metric
                    && let Ok(count) = parse(&Self {
                        metric,
                        ..self.clone()
                    })
                {
                    values.push((metric, count));
                }
            }
        }
        Ok(values)
    }

    fn fetch_inner(
        &self,
        credentials: &Credentials,
        cancelled: impl Fn() -> bool,
        all: bool,
    ) -> Result<Vec<(Metric, Count)>> {
        self.validate(credentials)?;
        if cancelled() {
            return Err(Error::Unavailable);
        }
        if self.source != Source::Public {
            return self.api(credentials, all);
        }
        self.public_metrics(all, cancelled, &HTTPS)
    }

    fn public_metrics(
        &self,
        all: bool,
        cancelled: impl Fn() -> bool,
        agent: &ureq::Agent,
    ) -> Result<Vec<(Metric, Count)>> {
        let mut error = Error::Network;
        let mut pages = self.pages();
        if all && self.platform == Platform::TikTok {
            pages.reverse();
        }
        for url in pages {
            if cancelled() {
                break;
            }
            let mut request = agent.get(&url).header("Accept-Language", "en-US,en;q=0.9");
            if url.starts_with("https://www.youtube.com/") {
                // YouTube can redirect the default client identifier to an interactive consent page.
                request = request.config().user_agent("").build();
            }
            let response = request.call();
            let result = read(response, 4 * 1024 * 1024).and_then(|bytes| {
                let html = String::from_utf8_lossy(&bytes);
                self.collect_metrics(all, |p| p.public_count(&html))
            });
            match result {
                Ok(count) => return Ok(count),
                Err(e) if error != Error::Rounded => error = e,
                _ => {}
            }
        }
        Err(error)
    }

    fn public_count(&self, html: &str) -> Result<Count> {
        let count = page::parse(self, html)?;
        if self.platform == Platform::Instagram && count.approximate {
            return Err(Error::Rounded);
        }
        Ok(count)
    }

    pub fn saved_instagram(&self, html: &[u8]) -> Result<Count> {
        if self.platform != Platform::Instagram
            || self.source != Source::Public
            || html.len() > 16 * 1024 * 1024
        {
            return Err(Error::File);
        }
        self.validate(&Credentials::default())?;
        self.public_count(&String::from_utf8_lossy(html))
    }

    fn pages(&self) -> Vec<String> {
        let name = &self.username;
        match self.platform {
            Platform::YouTube => vec![
                format!("https://vidiq.com/youtube-stats/channel/@{name}/"),
                format!("https://www.youtube.com/@{name}"),
            ],
            Platform::Twitch => vec![format!("https://notwitch.tv/{name}")],
            Platform::Instagram => vec![
                format!("https://www.instagram.com/{name}/embed/"),
                format!("https://www.instagram.com/{name}/?hl=en"),
            ],
            Platform::TikTok => {
                let mut pages = Vec::new();
                if self.metric == Metric::Followers {
                    pages.push(format!("https://ttanon.com/@{name}"));
                }
                pages.push(format!("https://www.tiktok.com/embed/@{name}"));
                pages
            }
        }
    }

    fn field(&self) -> Result<&'static str> {
        use Metric::*;
        Ok(match (self.platform, self.source, self.metric) {
            (Platform::TikTok, Source::Official, Followers) => "follower_count",
            (Platform::TikTok, Source::Official, Following) => "following_count",
            (Platform::TikTok, Source::Official, Likes) => "likes_count",
            (Platform::TikTok, Source::Official, Videos) => "video_count",
            (Platform::Instagram, Source::Official, Followers) => "followers_count",
            (Platform::Instagram, Source::Official, Following) => "follows_count",
            (Platform::Instagram, Source::Official, Posts) => "media_count",
            (Platform::Instagram, Source::Blade, Followers) => "followers",
            (Platform::Instagram, Source::Blade, Following) => "following",
            (Platform::Instagram, Source::Blade, Posts) => "media",
            _ => return Err(Error::Unavailable),
        })
    }

    fn api_url(&self) -> Result<String> {
        self.api_fields(self.field()?)
    }

    fn api_fields(&self, field: &str) -> Result<String> {
        let name = &self.username;
        if self.source == Source::Blade {
            return Ok(format!(
                "https://matrix.sbapis.com/b/instagram/statistics?query={name}&history=default"
            ));
        }
        let (url, fields) = match self.platform {
            Platform::TikTok => (
                "https://open.tiktokapis.com/v2/user/info/".into(),
                if name.is_empty() {
                    field.into()
                } else {
                    format!("username,{field}")
                },
            ),
            Platform::Instagram => (
                format!("https://graph.facebook.com/v27.0/{}", self.account),
                if name.is_empty() {
                    format!("id,{field}")
                } else {
                    format!("business_discovery.username({name}){{username,{field}}}")
                },
            ),
            _ => return Err(Error::Unavailable),
        };
        let query = form_urlencoded::Serializer::new(String::new())
            .append_pair("fields", &fields)
            .finish();
        Ok(format!("{url}?{query}"))
    }

    fn api(&self, credentials: &Credentials, all: bool) -> Result<Vec<(Metric, Count)>> {
        let url = if all && self.source == Source::Official {
            let fields: Vec<_> = self
                .platform
                .metrics()
                .iter()
                .filter_map(|&metric| {
                    let p = Self {
                        metric,
                        ..self.clone()
                    };
                    p.validate(credentials).ok()?;
                    p.field().ok()
                })
                .collect();
            self.api_fields(&fields.join(","))?
        } else {
            self.api_url()?
        };
        let mut request = HTTPS.get(url);
        let token = credentials.token.trim();
        if self.source == Source::Official {
            request = request.header("Authorization", private_header(&format!("Bearer {token}"))?);
        } else if !token.is_empty() {
            request = request
                .header("clientid", private_header(credentials.client.trim())?)
                .header("token", private_header(token)?);
        }
        let bytes = read(request.call(), 1024 * 1024)?;
        let data = serde_json::from_slice(&bytes).map_err(|_| Error::Unavailable)?;
        self.collect_metrics(all, |p| p.api_count(&data))
    }

    fn api_count(&self, data: &Value) -> Result<Count> {
        let named = !self.username.is_empty();
        let values = if self.source == Source::Blade {
            if data["status"]["success"] != true || !self.matches(&data["data"]["id"]["username"]) {
                return Err(Error::Unavailable);
            }
            &data["data"]["statistics"]["total"]
        } else if self.platform == Platform::TikTok {
            let user = &data["data"]["user"];
            if !data["error"]["code"].is_null() && data["error"]["code"] != "ok"
                || (named && !self.matches(&user["username"]))
            {
                return Err(Error::Unavailable);
            }
            user
        } else if named {
            let user = &data["business_discovery"];
            if user.get("username").is_some_and(|name| !self.matches(name))
                || data
                    .get("id")
                    .is_some_and(|id| id.as_str() != Some(&self.account))
            {
                return Err(Error::Unavailable);
            }
            user
        } else {
            if data["id"] != self.account {
                return Err(Error::Unavailable);
            }
            data
        };
        Ok(Count {
            value: values[self.field()?].as_u64().ok_or(Error::Unavailable)?,
            approximate: false,
        })
    }

    fn matches(&self, name: &Value) -> bool {
        name.as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(&self.username))
    }
}

fn read(
    response: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    limit: u64,
) -> Result<Vec<u8>> {
    let mut response = response.map_err(|_| Error::Network)?;
    if response.status().as_u16() != 200 {
        return Err(Error::Network);
    }
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|_| Error::Network)
}
