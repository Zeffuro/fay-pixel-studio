use crate::event::{Chatter, id};
use serde_json::Value;

fn color(value: &str) -> Option<[u8; 3]> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

impl Chatter {
    fn badge(&mut self, badge: &str) {
        self.moderator |= badge == "moderator";
        self.subscriber |= matches!(badge, "subscriber" | "founder");
    }

    fn emote(&mut self, code: &str, id: &str) {
        if (1..=128).contains(&code.len())
            && (1..=128).contains(&id.len())
            && self.emotes.len() < 64
        {
            self.emotes.push((code.into(), id.into()));
        }
    }

    pub(crate) fn eventsub(&mut self, data: &Value) {
        self.user = id(&data["chatter_user_id"]);
        self.channel = id(&data["broadcaster_user_id"]);
        self.color = data["color"].as_str().and_then(color);
        for badge in data["badges"].as_array().into_iter().flatten() {
            self.badge(badge["set_id"].as_str().unwrap_or_default());
        }
        for fragment in data["message"]["fragments"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if fragment["type"] == "emote"
                && let (Some(text), Some(id)) =
                    (fragment["text"].as_str(), fragment["emote"]["id"].as_str())
            {
                self.emote(text, id);
            }
        }
    }

    pub(super) fn tag(&mut self, tag: &str, value: &str, message: &str) {
        match tag {
            "user-id" if value.len() <= 64 => self.user = value.into(),
            "room-id" if value.len() <= 64 => self.channel = value.into(),
            "color" => self.color = color(value),
            "mod" => self.moderator |= value == "1",
            "subscriber" => self.subscriber |= value == "1",
            "badges" => {
                for (badge, _) in value.split(',').filter_map(|s| s.split_once('/')) {
                    self.badge(badge);
                }
            }
            "emotes" => {
                let chars: Vec<_> = message.chars().take(512).collect();
                for (id, ranges) in value.split('/').filter_map(|s| s.split_once(':')).take(64) {
                    if let Some((start, end)) =
                        ranges.split(',').next().and_then(|s| s.split_once('-'))
                        && let (Ok(start), Ok(end)) = (start.parse::<usize>(), end.parse::<usize>())
                        && let Some(code) = chars.get(start..=end)
                    {
                        self.emote(&code.iter().collect::<String>(), id);
                    }
                }
            }
            _ => {}
        }
    }
}

#[test]
fn irc_and_eventsub_extract_matching_chat_metadata() {
    use super::{CHAT_TOPIC, irc, notification};
    use serde_json::json;
    let guest = irc("@room-id=3;user-id=7;color=#e076AF;badges=moderator/1,founder/0;emotes=25:2-6/7:1-999 :a!b PRIVMSG #room :🎵 Kappa", "room", &mut false).unwrap().unwrap();
    let auth = notification(&json!({
        "payload": {
            "subscription": {"type": CHAT_TOPIC},
            "event": {
                "chatter_user_id": "7",
                "broadcaster_user_id": "3",
                "color": "#E076AF",
                "badges": [{"set_id": "moderator"}, {"set_id": "subscriber"}],
                "message": {
                    "text": "🎵 Kappa",
                    "fragments": [
                        {"type": "text", "text": "🎵 "},
                        {"type": "emote", "text": "Kappa", "emote": {"id": "25"}}
                    ]
                }
            }
        }
    }))
    .unwrap();
    assert_eq!(guest.chatter, auth.chatter);
    assert!(auth.chatter.moderator && auth.chatter.subscriber);
    assert_eq!(auth.chatter.emotes, [("Kappa".into(), "25".into())]);
    assert_eq!(auth.chatter.color, Some([224, 118, 175]));
    assert_eq!(color("#00000z"), None);
}
