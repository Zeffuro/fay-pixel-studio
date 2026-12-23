use super::*;
use windows_registry::Transaction;

const EXE: &str = r"C:\My Apps\照明\fay-pixel-studio.exe";

#[test]
fn sign_in_restores_the_managed_profile_in_both_modes() -> Result<()> {
    for tray in [false, true] {
        let value = command(Path::new(EXE), tray)?;
        let flag = value.strip_prefix(&format!("\"{EXE}\" ")).unwrap();
        let launch = Launch::parse(Some(flag.into()));
        assert!(launch.at_sign_in() && launch.managed());
        assert_eq!(
            launch,
            if tray {
                Launch::SignInTray
            } else {
                Launch::SignIn
            }
        );
        assert_eq!(launch.project(), None);
    }
    Ok(())
}

#[test]
fn unchanged_or_invalid_choices_never_request_write_access() -> Result<()> {
    let path = Path::new(EXE);
    let no_write = || panic!("unexpected write");
    Options::default().apply(path, no_write)?;
    Options::from_value(Some(command(path, true)?), path)?.apply(path, no_write)?;
    assert!(Options::from_value(Some("another program".into()), path).is_err());
    let other = Path::new(r"D:\Studio.exe");
    let mut moved = Options::from_value(Some(command(other, false)?), path)?;
    assert!(!moved.enabled);
    moved.apply(path, no_write)?;
    moved.enabled = true;
    let long = format!(r"C:\{}\Studio.exe", "🌠".repeat(125));
    assert!(moved.apply(Path::new(&long), no_write).is_err());
    Ok(())
}

#[test]
fn changes_only_our_entry_and_rejects_stale_changes() -> Result<()> {
    let transaction = Transaction::new()?;
    let test_key = format!(r"Software\Fay Pixel Studio Test {}", std::process::id());
    let open = || {
        CURRENT_USER
            .options()
            .read()
            .write()
            .create()
            .transaction(&transaction)
            .open(&test_key)
    };
    let key = open()?;
    key.set_string("Other", "untouched")?;
    let path = Path::new(EXE);
    let load = || Options::from_value(read(key.get_string(NAME))?, path);
    let mut options = load()?;
    assert!(!options.enabled && !options.tray);
    options.enabled = true;
    options.apply(path, open)?;
    let mut window = load()?;
    assert!(window.enabled && !window.tray);
    window.tray = true;
    window.apply(path, open)?;
    assert!(options.apply(path, open).is_err());
    let mut tray = load()?;
    assert!(tray.enabled && tray.tray);
    tray.enabled = false;
    tray.apply(path, open)?;
    assert_eq!(read(key.get_string(NAME))?, None);
    assert_eq!(key.get_string("Other")?, "untouched");
    Ok(())
}
