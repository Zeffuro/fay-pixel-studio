use serde::Deserialize;
use std::collections::HashMap;

const MAX_CATALOG_BYTES: u64 = 6 * 1024 * 1024;
const MAX_EMOTES: usize = 4096;

pub(super) type Catalog = HashMap<String, Asset>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Asset {
    Twitch(String),
    Better(String),
    Seven(String),
    Franker(u64, bool),
}

fn numeric_id(id: &str) -> Option<u64> {
    if id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()) {
        id.parse().ok().filter(|n| *n != 0)
    } else {
        None
    }
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

impl Asset {
    pub(super) fn twitch(id: &str) -> Option<Self> {
        (numeric_id(id).is_some() || id.strip_prefix("emotesv2_").is_some_and(valid_id))
            .then(|| Self::Twitch(id.into()))
    }

    pub(super) fn url(&self) -> String {
        match self {
            Self::Twitch(id) => {
                format!("https://static-cdn.jtvnw.net/emoticons/v2/{id}/default/dark/1.0")
            }
            Self::Better(id) => format!("https://cdn.betterttv.net/emote/{id}/1x"),
            Self::Seven(id) => format!("https://cdn.7tv.app/emote/{id}/1x.webp"),
            Self::Franker(id, true) => {
                format!("https://cdn.frankerfacez.com/emote/{id}/animated/1")
            }
            Self::Franker(id, false) => format!("https://cdn.frankerfacez.com/emote/{id}/1"),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub(super) enum Source {
    Better(Option<u64>),
    Seven(Option<u64>),
    Franker(Option<u64>),
}

impl Source {
    pub(super) fn catalogs(channel: &str) -> impl Iterator<Item = Self> {
        numeric_id(channel)
            .map(Some)
            .into_iter()
            .chain([None])
            .flat_map(|id| [Self::Better(id), Self::Seven(id), Self::Franker(id)])
    }

    fn url(self) -> String {
        match self {
            Self::Better(None) => "https://api.betterttv.net/3/cached/emotes/global".into(),
            Self::Better(Some(id)) => {
                format!("https://api.betterttv.net/3/cached/users/twitch/{id}")
            }
            Self::Seven(None) => "https://7tv.io/v3/emote-sets/global".into(),
            Self::Seven(Some(id)) => format!("https://7tv.io/v3/users/twitch/{id}"),
            Self::Franker(None) => "https://api.frankerfacez.com/v1/set/global".into(),
            Self::Franker(Some(id)) => format!("https://api.frankerfacez.com/v1/room/id/{id}"),
        }
    }

    pub(super) fn load(self) -> Option<Catalog> {
        self.response(super::request(&self.url())?)
    }

    pub(super) fn response(self, response: ureq::http::Response<ureq::Body>) -> Option<Catalog> {
        if response.status().as_u16() == 404
            && matches!(
                self,
                Self::Better(Some(_)) | Self::Seven(Some(_)) | Self::Franker(Some(_))
            )
        {
            return Some(Catalog::new());
        }
        let bytes = super::download(response, MAX_CATALOG_BYTES)?;
        self.parse(&bytes)
    }

    pub(super) fn parse(self, bytes: &[u8]) -> Option<Catalog> {
        let mut catalog = Catalog::new();
        let mut add = |code: String, asset| {
            if (1..=128).contains(&code.len()) && catalog.len() < MAX_EMOTES {
                catalog.entry(code).or_insert(asset);
            }
        };
        match self {
            Self::Better(channel) => {
                let entries = if channel.is_some() {
                    let mut channel: BetterChannel = serde_json::from_slice(bytes).ok()?;
                    channel.channel_emotes.extend(channel.shared_emotes);
                    channel.channel_emotes
                } else {
                    serde_json::from_slice(bytes).ok()?
                };
                for Named { id, name } in entries {
                    if valid_id(&id) {
                        add(name, Asset::Better(id));
                    }
                }
            }
            Self::Seven(channel) => {
                let set: SevenSet = if channel.is_some() {
                    match serde_json::from_slice::<SevenChannel>(bytes)
                        .ok()?
                        .emote_set
                    {
                        Some(set) => set,
                        None => return Some(Catalog::new()),
                    }
                } else {
                    serde_json::from_slice(bytes).ok()?
                };
                for Named { id, name } in set.emotes {
                    if valid_id(&id) {
                        add(name, Asset::Seven(id));
                    }
                }
            }
            Self::Franker(id) => {
                let mut data: Franker = serde_json::from_slice(bytes).ok()?;
                let sets = match id {
                    Some(_) => vec![data.room?.set],
                    None => data.default_sets?,
                };
                for key in sets {
                    if let Some(set) = data.sets.remove(&key.to_string()) {
                        for emote in set.emoticons {
                            if emote.id != 0 {
                                add(
                                    emote.name,
                                    Asset::Franker(emote.id, emote.animated.get("1").is_some()),
                                );
                            }
                        }
                    }
                }
            }
        }
        Some(catalog)
    }
}

#[derive(Deserialize)]
struct Named {
    id: String,
    #[serde(alias = "code")]
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BetterChannel {
    channel_emotes: Vec<Named>,
    shared_emotes: Vec<Named>,
}

#[derive(Deserialize)]
struct SevenChannel {
    emote_set: Option<SevenSet>,
}

#[derive(Deserialize)]
struct SevenSet {
    emotes: Vec<Named>,
}

#[derive(Deserialize)]
struct Franker {
    default_sets: Option<Vec<u64>>,
    room: Option<Room>,
    sets: HashMap<String, FrankerSet>,
}

#[derive(Deserialize)]
struct Room {
    set: u64,
}

#[derive(Deserialize)]
struct FrankerSet {
    emoticons: Vec<FrankerEmote>,
}

#[derive(Deserialize)]
struct FrankerEmote {
    id: u64,
    name: String,
    #[serde(default)]
    animated: serde_json::Value,
}
