fn main() {
    println!(
        "cargo:rustc-env=FAY_TARGET={}",
        std::env::var("TARGET").unwrap()
    );
    stream_deck_plugin();
    println!("cargo:rerun-if-changed=assets/studio.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/studio.ico")
            .set("ProductName", "Fay Pixel Studio")
            .set("FileDescription", "Fay Pixel Studio")
            .compile()
            .expect("Windows application resources");
    }
}

fn stream_deck_plugin() {
    println!("cargo:rustc-check-cfg=cfg(bundled_stream_deck)");
    println!("cargo:rerun-if-env-changed=FAY_STREAM_DECK_PLUGIN");
    let Some(path) = std::env::var_os("FAY_STREAM_DECK_PLUGIN") else {
        return;
    };
    let path = std::path::Path::new(&path);
    assert!(
        path.is_absolute()
            && path.file_name().and_then(|name| name.to_str())
                == Some("com.zeffuro.fay-pixel-studio.streamDeckPlugin")
            && path.is_file(),
        "Set FAY_STREAM_DECK_PLUGIN to the absolute path of the packaged Fay Pixel Studio plugin"
    );
    println!("cargo:rerun-if-changed={}", path.display());
    let bytes = std::fs::read(path).expect("Could not read the Stream Deck plugin");
    let manifest = b"com.zeffuro.fay-pixel-studio.sdPlugin/manifest.json";
    assert!(
        bytes.starts_with(b"PK\x03\x04") && bytes.windows(manifest.len()).any(|s| s == manifest),
        "Expected a Fay Pixel Studio Stream Deck package"
    );
    println!("cargo:rustc-cfg=bundled_stream_deck");
}
