use crate::{Config, Provider, providers};
use serde_json::{Value, json};

mod migration;
pub mod obs;
pub use migration::{Migration, Saved};

pub(crate) static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn entry(provider: Provider) -> Option<keyring::Entry> {
    let name = match provider {
        Provider::StreamElements => "StreamElements",
        Provider::Tipeee => "TipeeeStream",
        Provider::YouTube => "YouTube Live Chat",
        Provider::Streamlabs => "Streamlabs",
        _ => return None,
    };
    keyring::Entry::new("Fay Pixel Studio Alerts", name).ok()
}

pub fn temporary(provider: Provider, secret: &str) -> bool {
    let value = secret.trim();
    provider == Provider::YouTube && (value.starts_with("ya29.") || value.starts_with("Bearer "))
}

fn encode(config: &Config) -> Option<(Provider, String)> {
    match config {
        Config::YouTube { video, key } if !temporary(Provider::YouTube, key) => Some((
            Provider::YouTube,
            json!({"video": video, "api_key": key}).to_string(),
        )),
        Config::Streamlabs { token } => Some((
            Provider::Streamlabs,
            json!({"socket_token": token}).to_string(),
        )),
        Config::Tipeee { key } => Some((Provider::Tipeee, json!({"key": key}).to_string())),
        Config::StreamElements {
            room,
            token,
            token_type,
        } => Some((
            Provider::StreamElements,
            json!({"room": room, "token": token, "type": token_type}).to_string(),
        )),
        _ => None,
    }
}

fn decode(provider: Provider, data: &str) -> Option<Config> {
    let value: Value = serde_json::from_str(data).ok()?;
    let mut config = match provider {
        Provider::YouTube => Config::YouTube {
            video: value["video"].as_str()?.into(),
            key: value["api_key"].as_str()?.into(),
        },
        Provider::Streamlabs => Config::Streamlabs {
            token: value["socket_token"].as_str()?.into(),
        },
        Provider::Tipeee => Config::Tipeee {
            key: value["key"].as_str()?.into(),
        },
        Provider::StreamElements => Config::StreamElements {
            room: value["room"].as_str()?.into(),
            token: value["token"].as_str()?.into(),
            token_type: value["type"].as_str()?.into(),
        },
        _ => return None,
    };
    providers::prepare(&mut config).then_some(config)
}

pub fn save(config: Config) -> bool {
    let Some((provider, data)) = encode(&config) else {
        return false;
    };
    let _guard = LOCK.lock().unwrap();
    entry(provider).is_some_and(|e| e.set_password(&data).is_ok())
}

pub fn load(provider: Provider) -> Option<Config> {
    decode(provider, &entry(provider)?.get_password().ok()?)
}

pub fn forget(provider: Provider) -> bool {
    let _guard = LOCK.lock().unwrap();
    entry(provider)
        .is_some_and(|e| matches!(e.delete_credential(), Ok(()) | Err(keyring::Error::NoEntry)))
}

#[test]
fn vault_records_are_service_specific_and_validate_before_reconnect() {
    for token in [" ya29.example", "Bearer example"] {
        assert!(
            encode(&Config::YouTube {
                video: "demo_vid123".into(),
                key: token.into()
            })
            .is_none()
        );
    }
    for config in [
        Config::YouTube {
            video: "demo_vid123".into(),
            key: "example".into(),
        },
        Config::Streamlabs {
            token: "example".into(),
        },
        Config::Tipeee {
            key: "example".into(),
        },
        Config::StreamElements {
            room: "abc123".into(),
            token: "demo".into(),
            token_type: "apikey".into(),
        },
    ] {
        let (p, record) = encode(&config).unwrap();
        let other = if p == Provider::Tipeee {
            Provider::StreamElements
        } else {
            Provider::Tipeee
        };
        assert!(decode(other, &record).is_none());
        assert_eq!(encode(&decode(p, &record).unwrap()), Some((p, record)));
    }
    assert!(decode(Provider::Tipeee, r#"{"key":"https://example.com"}"#).is_none());
    assert!(
        encode(&Config::Chat {
            channel: "test".into()
        })
        .is_none()
    );
}
