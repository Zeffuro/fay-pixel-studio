fn entry(port: u16) -> Option<keyring::Entry> {
    keyring::Entry::new("Fay Pixel Studio OBS", &format!("127.0.0.1:{port}")).ok()
}

pub fn load(port: u16) -> Option<String> {
    entry(port)?.get_password().ok()
}

pub fn save(port: u16, password: &str) -> bool {
    !password.is_empty() && entry(port).is_some_and(|key| key.set_password(password).is_ok())
}

pub fn forget(port: u16) -> bool {
    entry(port).is_some_and(|key| {
        matches!(
            key.delete_credential(),
            Ok(()) | Err(keyring::Error::NoEntry)
        )
    })
}
