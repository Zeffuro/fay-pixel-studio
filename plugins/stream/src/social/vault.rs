use super::{Credentials, Platform, Source};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Account {
    Instagram,
    TikTok,
    SocialBlade,
}

impl Account {
    pub fn for_source(platform: Platform, source: Source) -> Option<Self> {
        match (platform, source) {
            (Platform::Instagram, Source::Official) => Some(Self::Instagram),
            (Platform::TikTok, Source::Official) => Some(Self::TikTok),
            (Platform::Instagram, Source::Blade) => Some(Self::SocialBlade),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Instagram => "Instagram",
            Self::TikTok => "TikTok",
            Self::SocialBlade => "SocialBlade",
        }
    }

    pub(crate) fn key(self) -> keyring::Result<keyring::Entry> {
        keyring::Entry::new("Fay Pixel Studio Counters", self.name())
    }

    fn encode(self, id: u64, credentials: &Credentials) -> Option<String> {
        if credentials.token.trim().is_empty()
            || (self == Self::SocialBlade && credentials.client.trim().is_empty())
        {
            return None;
        }
        let client = if self == Self::SocialBlade {
            credentials.client.as_str()
        } else {
            ""
        };
        Some(
            json!({
                "id": id,
                "service": self.name(),
                "client": client,
                "token": credentials.token
            })
            .to_string(),
        )
    }

    fn decode(self, raw: &str) -> Option<(u64, Credentials)> {
        let data: Value = serde_json::from_str(raw).ok()?;
        if data["service"] != self.name() {
            return None;
        }
        let credentials = Credentials {
            client: data["client"].as_str()?.into(),
            token: data["token"].as_str()?.into(),
        };
        let id = data["id"].as_u64()?;
        self.encode(id, &credentials)?;
        Some((id, credentials))
    }

    pub fn saved_login(self, raw: &str) -> Option<(u64, Credentials)> {
        let (id, credentials) = self.decode(raw)?;
        super::private_header(credentials.token.trim()).ok()?;
        super::private_header(credentials.client.trim()).ok()?;
        (self.encode(id, &credentials)? == raw).then_some((id, credentials))
    }

    pub fn save(self, id: u64, credentials: &Credentials) -> bool {
        let _guard = crate::accounts::LOCK.lock().unwrap();
        self.encode(id, credentials)
            .is_some_and(|s| self.key().and_then(|k| k.set_password(&s)).is_ok())
    }

    pub fn load(self) -> Option<(u64, Credentials)> {
        self.decode(&self.key().and_then(|k| k.get_password()).ok()?)
    }

    pub fn forget(self) -> bool {
        let _guard = crate::accounts::LOCK.lock().unwrap();
        matches!(
            self.key().and_then(|k| k.delete_credential()),
            Ok(()) | Err(keyring::Error::NoEntry)
        )
    }
}

#[test]
fn counter_secrets_are_isolated_by_api_and_never_used_for_public_lookups() {
    for platform in Platform::ALL {
        assert!(Account::for_source(platform, Source::Public).is_none());
    }
    let credentials = Credentials {
        client: "example-client".into(),
        token: "example-token".into(),
    };
    let services = [Account::Instagram, Account::TikTok, Account::SocialBlade];
    for service in services {
        let record = service.encode(234, &credentials).unwrap();
        assert_eq!(service.decode(&record).unwrap().0, 234);
        assert_eq!(
            record.contains("example-client"),
            service == Account::SocialBlade
        );
        for other in services {
            assert_eq!(other.decode(&record).is_some(), service == other);
        }
        assert!(service.encode(234, &Credentials::default()).is_none());
    }
}
