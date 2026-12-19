use super::*;
use crate::deck::{Config, Deck, actions};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
}

fn plugin(server: &Server, token: &str, path: &str) -> JoinHandle<String> {
    let host = server.host.clone();
    let deadline = if path.starts_with("/native/run/") {
        format!("X-Fay-Deadline: {}\r\n", now_ms() + 2500)
    } else {
        String::new()
    };
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nX-Fay-Session: {token}\r\n{deadline}\r\n");
    thread::spawn(move || send_to(&host, &request))
}

fn wait_event(server: &Server) -> Event {
    let start = Instant::now();
    loop {
        if let Some(event) = server.next() {
            return event;
        }
        assert!(start.elapsed() < Duration::from_secs(1));
        thread::sleep(Duration::from_millis(5));
    }
}

fn send_to(host: &str, request: &str) -> String {
    let mut stream = TcpStream::connect(host).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.contains("Cache-Control: no-store"));
    response
}

fn send(server: &Server, request: &str) -> String {
    send_to(&server.host, request)
}

fn website_command(server: &Server) -> Command {
    let Some(Event::Website(command, _)) = server.next() else {
        panic!("Expected a Website button");
    };
    command
}

fn get(server: &Server, path: &str) -> String {
    send(
        server,
        &format!("GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n", server.host),
    )
}

fn repaint_context() -> (Context, Receiver<ViewportId>) {
    let ctx = Context::default();
    for _ in 0..3 {
        let _ = ctx.run_ui(Default::default(), |_| {});
    }
    let (tx, rx) = mpsc::channel();
    ctx.set_request_repaint_callback(move |info| tx.send(info.viewport_id).unwrap());
    (ctx, rx)
}

#[test]
fn loopback_button_is_bound_to_one_target_and_can_be_revoked_while_queued() {
    let item = "Café + A & B / 2";
    let (path, key) = button("cue", item).unwrap();
    assert!(path.ends_with("/cue?item=Caf%C3%A9+%2B+A+%26+B+%2F+2"));
    let (ctx, rx) = repaint_context();
    let dir = tempfile::tempdir().unwrap();
    let server = Server::bind(&ctx, 0, Grants::from([key]), dir.path()).unwrap();
    assert!(server.host.starts_with("127.0.0.1:"));
    assert!(get(&server, &path).starts_with("HTTP/1.1 204"));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap(),
        ViewportId::ROOT
    );
    assert_eq!(
        website_command(&server),
        Command {
            action: "cue",
            item: item.into()
        }
    );
    assert!(get(&server, &path).starts_with("HTTP/1.1 204"));
    server.update(Grants::new());
    assert!(server.next().is_none());
    assert!(get(&server, &path).starts_with("HTTP/1.1 404"));
    let host = server.host.clone();
    drop(server);
    assert!(TcpStream::connect(host).is_err());
}

#[test]
fn rejects_browser_requests_ambiguous_headers_modified_targets_and_extra_fields() {
    let (path, key) = button("playlist", "Main").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let server = Server::bind(&Context::default(), 0, Grants::from([key]), dir.path()).unwrap();
    let host = &server.host;
    for headers in [
        "Host: localhost".to_owned(),
        format!("Host: {host}\r\nORIGIN: https://example.com"),
        format!("hOSt: {host}\r\norigin:"),
        format!("Host: {host}\r\nHost: {host}"),
        format!("Host: {host}\r\nTransfer-Encoding: chunked"),
        format!("Host: {host}\r\nContent-Length: 1"),
        String::new(),
    ] {
        let request = format!("GET {path} HTTP/1.1\r\n{headers}\r\n\r\n");
        assert!(!send(&server, &request).starts_with("HTTP/1.1 204"));
    }
    let post = format!("POST {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    assert!(send(&server, &post).starts_with("HTTP/1.1 403"));
    for changed in [
        path.replace("Main", "Extra"),
        path.replace("playlist", "scene"),
        format!("{path}&item=Main"),
        format!("http://{host}{path}"),
        button("playlist", "Main").unwrap().0,
        "x".repeat(MAX_TARGET + 1),
    ] {
        assert!(get(&server, &changed).starts_with("HTTP/1.1 404"));
    }
    assert!(server.next().is_none());
}

#[test]
fn full_queue_rejects_work_and_shutdown_drops_incomplete_requests() {
    let (path, key) = button("pause", "").unwrap();
    let ctx = Context::default();
    let dir = tempfile::tempdir().unwrap();
    let server = Server::bind(&ctx, 0, Grants::from([key]), dir.path()).unwrap();
    for _ in 0..16 {
        assert!(get(&server, &path).starts_with("HTTP/1.1 204"));
    }
    assert!(get(&server, &path).starts_with("HTTP/1.1 503"));
    let token = fs::read_to_string(dir.path().join("stream-deck.session")).unwrap();
    let response = plugin(&server, &token, "/native/run/pause").join().unwrap();
    assert!(response.starts_with("HTTP/1.1 503"));
    let mut slow = TcpStream::connect(&server.host).unwrap();
    slow.write_all(b"GET /").unwrap();
    let start = Instant::now();
    drop(server);
    assert!(start.elapsed() < TIMEOUT);
}

#[test]
fn session_rotates_on_restart_without_changing_the_website_grants() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let config = dir.path().join("stream-deck.json");
    let session = config.with_extension("session");
    fs::write(&session, "stale")?;
    let (path, key) = button("pause", "").unwrap();
    let settings = Config {
        enabled: true,
        grants: Grants::from([key]),
    };
    fs::write(&config, serde_json::to_vec(&settings)?)?;
    let ctx = Context::default();
    let server = Server::bind(&ctx, 0, settings.grants, dir.path())?;
    let old = fs::read_to_string(&session)?;
    assert_eq!(old.len(), 36);
    assert!(
        old.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(session.metadata()?.permissions().mode() & 0o777, 0o600);
    }
    let port = server.host.parse::<SocketAddrV4>()?.port();
    assert!(Server::bind(&ctx, port, Grants::new(), dir.path()).is_err());
    assert!(fs::read_to_string(&session)? == old);
    assert!(!fs::read_to_string(&config)?.contains(&old));
    drop(server);
    assert!(!session.exists());
    let server = Server::bind(&ctx, 0, Config::read(&config)?.grants, dir.path())?;
    let current = fs::read_to_string(&session)?;
    assert!(current != old);
    assert!(
        plugin(&server, &old, "/native/run/pause")
            .join()
            .unwrap()
            .starts_with("HTTP/1.1 403")
    );
    assert!(get(&server, &path).starts_with("HTTP/1.1 204"));
    assert_eq!(website_command(&server).action, "pause");
    server.update(Grants::new());
    assert!(get(&server, &path).starts_with("HTTP/1.1 404"));
    let call = plugin(&server, &current, "/native/run/pause");
    let Event::Run(command, reply) = wait_event(&server) else {
        panic!("Expected a plugin action");
    };
    assert_eq!(command.action, "pause");
    reply.try_send(false)?;
    assert!(call.join().unwrap().starts_with("HTTP/1.1 409"));
    drop(server);
    assert!(!session.exists());
    fs::create_dir(&session)?;
    assert!(Server::bind(&ctx, 0, Grants::new(), dir.path()).is_err());
    assert!(session.is_dir());
    Ok(())
}

#[test]
fn scene_previews_use_the_same_named_target_and_cannot_trigger_playback() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let server = Server::bind(&Context::default(), 0, Grants::new(), dir.path())?;
    let token = fs::read_to_string(dir.path().join("stream-deck.session"))?;
    let mut deck = Deck::default();
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    let registry = Arc::new(registry);
    let mut doc = crate::Project::default();
    let id = doc.insert_scene(pixel_core::Scene {
        name: "One + Café".into(),
        layers: vec![pixel_core::Layer::new("date", serde_json::json!({}))],
    });
    let item = format!("{id} / One + Café");
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("item", &item)
        .finish();
    let path = format!("/native/preview?{query}");
    assert!(get(&server, &path).starts_with("HTTP/1.1 403"));
    let bad = plugin(&server, &token, &format!("{path}&item=other"));
    assert!(bad.join().unwrap().starts_with("HTTP/1.1 400"));
    for (name, expected) in [("One + Café", 200), ("Renamed", 404)] {
        doc.scenes.get_mut(&id).unwrap().name = name.into();
        let call = plugin(&server, &token, &path);
        let Event::Preview(target, reply) = wait_event(&server) else {
            panic!("Expected preview request")
        };
        assert_eq!(item, target);
        deck.preview(&doc, &registry, &target, reply);
        let response = call.join().unwrap();
        assert!(
            response.starts_with(&format!("HTTP/1.1 {expected}")),
            "{:?}",
            response.lines().next()
        );
        if expected == 200 {
            let body: serde_json::Value =
                serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1)?;
            assert_eq!(body["live"], true);
            assert!(
                body["image"]
                    .as_str()
                    .unwrap()
                    .starts_with("data:image/png;base64,")
            );
        }
        assert!(server.next().is_none());
    }
    Ok(())
}

#[test]
fn toggle_state_requires_a_session_and_reads_current_settings_each_time() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let server = Server::bind(&Context::default(), 0, Grants::new(), dir.path())?;
    let token = fs::read_to_string(dir.path().join("stream-deck.session"))?;
    assert!(get(&server, "/native/state").starts_with("HTTP/1.1 403"));
    assert!(server.next().is_none());
    for (football, alerts) in [(true, false), (false, true), (false, false), (true, true)] {
        let call = plugin(&server, &token, "/native/state");
        let Event::State(reply) = wait_event(&server) else {
            panic!("Expected a state request")
        };
        reply.try_send(Toggles { football, alerts })?;
        let response = call.join().unwrap();
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200"));
        assert!(headers.contains("Cache-Control: no-store"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(body)?,
            serde_json::json!({"football-toggle": football, "alerts-toggle": alerts})
        );
    }
    Ok(())
}

#[test]
fn plugin_lists_and_runs_named_items_only_with_a_ui_reply() -> anyhow::Result<()> {
    use crate::{I18n, Project, i18n::Language};
    use pixel_core::Scene;

    let dir = tempfile::tempdir()?;
    let server = Server::bind(&Context::default(), 0, Grants::new(), dir.path())?;
    let token = fs::read_to_string(dir.path().join("stream-deck.session"))?;
    let mut doc = Project::default();
    doc.add_scene(
        Scene {
            name: "Café + A & B".into(),
            layers: vec![],
        },
        5_000,
    );
    let lang = I18n::new(Language::Dutch);
    for action in ["scene", "cue", "playlist", "test-alert", "social"] {
        let call = plugin(&server, &token, &format!("/native/targets/{action}"));
        let Event::Targets(id, reply) = wait_event(&server) else {
            panic!("Expected a target list");
        };
        assert_eq!(id, action);
        let expected = actions::targets(&doc, id, &lang);
        reply.try_send(expected.clone())?;
        let response = call.join().unwrap();
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200"));
        assert!(headers.contains("Content-Type: application/json"));
        assert!(headers.contains(&format!("Content-Length: {}", body.len())));
        let options: Targets = serde_json::from_str(body)?;
        assert_eq!(options, expected);
        if action == "social" {
            assert_eq!(
                options.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(),
                ["YouTube", "Twitch", "Instagram", "TikTok"]
            );
        }
        let item = &options[0].0;
        let query = form_urlencoded::Serializer::new(String::new())
            .append_pair("item", item)
            .finish();
        let call = plugin(&server, &token, &format!("/native/run/{id}?{query}"));
        let Event::Run(command, reply) = wait_event(&server) else {
            panic!("Expected a plugin action");
        };
        assert_eq!(
            command,
            Command {
                action: id,
                item: item.clone()
            }
        );
        assert!(!call.is_finished());
        reply.try_send(true)?;
        assert!(call.join().unwrap().starts_with("HTTP/1.1 204"));
    }
    Ok(())
}

#[test]
fn feed_actions_work_through_both_local_routes() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let server = Server::bind(&Context::default(), 0, Grants::new(), dir.path())?;
    let token = fs::read_to_string(dir.path().join("stream-deck.session"))?;
    for action in [
        "weather",
        "weather-refresh",
        "formations",
        "lineups",
        "twitch-chat",
        "social",
    ] {
        let item = if action == "social" { "Twitch" } else { "" };
        let (path, key) = button(action, item).unwrap();
        server.update(Grants::from([key]));
        assert!(get(&server, &path).starts_with("HTTP/1.1 204"));
        let expected = Command {
            action,
            item: item.to_owned(),
        };
        assert_eq!(website_command(&server), expected);
        if item.is_empty() {
            let call = plugin(&server, &token, &format!("/native/run/{action}"));
            let Event::Run(command, reply) = wait_event(&server) else {
                panic!("missing command")
            };
            assert_eq!(command, expected);
            reply.try_send(true)?;
            assert!(call.join().unwrap().starts_with("HTTP/1.1 204"));
        }
    }
    Ok(())
}

#[test]
fn native_routes_require_one_session_header_and_an_unambiguous_action() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let (path, grant) = button("pause", "").unwrap();
    let server = Server::bind(&Context::default(), 0, Grants::from([grant]), dir.path())?;
    let token = fs::read_to_string(dir.path().join("stream-deck.session"))?;
    let host = &server.host;
    let valid = format!("X-Fay-Session: {token}");
    for headers in [
        "User-Agent: test".to_string(),
        format!("X-Fay-Session: {}", path.split('/').nth(2).unwrap()),
        format!("{valid}\r\nx-fay-session: {token}"),
        format!("{valid}\r\nOrigin: https://example.com"),
        format!("{valid}\r\nContent-Length: 1"),
        format!("{valid}\r\nHost: {host}"),
    ] {
        let request =
            format!("GET /native/run/pause HTTP/1.1\r\nHost: {host}\r\n{headers}\r\n\r\n");
        assert!(send(&server, &request).starts_with("HTTP/1.1 403"));
    }
    assert!(get(&server, "/native/targets/scene").starts_with("HTTP/1.1 403"));
    assert!(get(&server, "/native/ping").starts_with("HTTP/1.1 403"));
    assert!(
        plugin(&server, &token, "/native/ping")
            .join()
            .unwrap()
            .starts_with("HTTP/1.1 204")
    );
    assert!(get(&server, &format!("/action/{token}/pause")).starts_with("HTTP/1.1 404"));
    let end = now_ms() + 2000;
    for extra in [
        String::new(),
        "X-Fay-Deadline: invalid\r\n".into(),
        format!("X-Fay-Deadline: {}\r\n", now_ms() - 500),
        format!("X-Fay-Deadline: {}\r\n", now_ms() + 60000),
        format!("X-Fay-Deadline: {end}\r\nx-fay-deadline: {end}\r\n"),
    ] {
        let request =
            format!("GET /native/run/pause HTTP/1.1\r\nHost: {host}\r\n{valid}\r\n{extra}\r\n");
        assert!(send(&server, &request).starts_with("HTTP/1.1 408"));
    }
    for path in [
        "/native/unknown/pause",
        "/native/run/unknown",
        "/native/run/scene",
        "/native/run/scene?item=",
        "/native/run/scene?item=a&item=b",
        "/native/run/scene?item=a&",
        "/native/run/pause?item=a",
        "/native/run/pause?",
        "/native/targets/pause",
        "/native/targets/cue?item=x",
    ] {
        assert!(
            plugin(&server, &token, path)
                .join()
                .unwrap()
                .starts_with("HTTP/1.1 4")
        );
    }
    assert!(server.next().is_none());
    Ok(())
}

#[test]
fn timed_out_actions_do_not_run_and_shutdown_cancels_pending_replies() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let (ctx, rx) = repaint_context();
    let server = Server::bind(&ctx, 0, Grants::new(), dir.path())?;
    let session = dir.path().join("stream-deck.session");
    let token = fs::read_to_string(&session)?;
    let call = plugin(&server, &token, "/native/run/next");
    assert_eq!(rx.recv_timeout(Duration::from_secs(1))?, ViewportId::ROOT);
    let host = &server.host;
    let deadline = now_ms() + 400;
    let request = format!(
        "GET /native/run/pause HTTP/1.1\r\nHost: {host}\r\nX-Fay-Session: {token}\r\nX-Fay-Deadline: {deadline}\r\n\r\n"
    );
    assert!(send(&server, &request).starts_with("HTTP/1.1 408"));
    assert!(call.join().unwrap().starts_with("HTTP/1.1 504"));
    assert!(server.next().is_none());
    let start = Instant::now();
    let request = request.replace(&deadline.to_string(), &(now_ms() + 500).to_string());
    assert!(send(&server, &request).starts_with("HTTP/1.1 504"));
    assert!(start.elapsed() < MAX_AGE);
    assert!(server.next().is_none());
    let call = plugin(&server, &token, "/native/run/next");
    let Event::Run(_, reply) = wait_event(&server) else {
        panic!("Expected a plugin action");
    };
    let start = Instant::now();
    drop(server);
    assert!(start.elapsed() < TIMEOUT);
    assert!(reply.try_send(true).is_err());
    assert!(call.join().unwrap().starts_with("HTTP/1.1 503"));
    assert!(!session.exists());
    Ok(())
}

#[test]
fn refuses_to_issue_invalid_or_oversized_actions() {
    assert!(button("scene", "").is_none());
    assert!(button("pause", "anything").is_none());
    assert!(button("unknown", "").is_none());
    assert!(button("scene", &"!".repeat(2000)).is_none());
}

#[test]
fn copied_url_survives_reload_without_saving_its_secret_and_reaches_the_named_cue()
-> anyhow::Result<()> {
    use pixel_core::{Layer, Registry, Scene};
    use pixel_show::{Project, playback::Playback};

    let mut doc = Project::default();
    for (name, red) in [("First", 1), ("Second", 42)] {
        doc.add_scene(
            Scene {
                name: name.into(),
                layers: vec![Layer::new(
                    "solid",
                    serde_json::json!({"color": [red, 2, 3]}),
                )],
            },
            5000,
        );
    }
    doc.playlist_mut().looped = true;
    doc.playlists.insert("A / B".into(), doc.playlist().clone());
    let item = "A / B / 2";
    let before = doc.clone();
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("deck.json");
    let mut deck = Deck {
        file: Some(file.clone()),
        target: item.into(),
        config: Config::read(&file)?,
        ..Default::default()
    };
    assert!(!deck.config.enabled && deck.config.grants.is_empty());
    let ctx = Context::default();
    deck.config.enabled = true;
    let out = ctx.run_ui(Default::default(), |_| deck.copy(&ctx, "cue"));
    let path = out
        .platform_output
        .commands
        .iter()
        .find_map(|command| match command {
            eframe::egui::OutputCommand::CopyText(url) => {
                url.strip_prefix("http://127.0.0.1:18714")
            }
            _ => None,
        })
        .unwrap();
    let config = Config::read(&file)?;
    assert!(config.enabled);
    assert_eq!(config.grants.len(), 1);
    assert!(!std::fs::read_to_string(&file)?.contains(path.split('/').nth(2).unwrap()));
    let server = Server::bind(&ctx, 0, config.grants, dir.path())?;
    assert!(get(&server, path).starts_with("HTTP/1.1 204"));
    let command = website_command(&server);
    let selected = actions::program(&doc, &command).unwrap();
    assert_eq!(doc, before);
    assert_eq!(selected.playlist().items.len(), 1);
    assert!(!selected.playlist().looped);
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    let player = Playback::new(Arc::new(registry));
    player.play(selected, vec![])?;
    let start = Instant::now();
    while player.status().frame[0] != [42, 2, 3] {
        assert!(start.elapsed() < Duration::from_secs(3));
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(player.status().scene, "Second");
    player.stop();
    doc.playlists.remove("A / B");
    assert!(actions::program(&doc, &command).is_none());
    Ok(())
}

#[test]
fn failed_storage_never_grants_access() {
    let dir = tempfile::tempdir().unwrap();
    let mut deck = Deck {
        file: Some(dir.path().into()),
        ..Default::default()
    };
    let ctx = Context::default();
    let out = ctx.run_ui(Default::default(), |_| deck.copy(&ctx, "next"));
    assert!(
        !out.platform_output
            .commands
            .iter()
            .any(|c| matches!(c, eframe::egui::OutputCommand::CopyText(_)))
    );
    assert!(deck.config.grants.is_empty());
    assert_eq!(deck.notice, "deck-save-error");
    assert!(Config::read(dir.path()).is_err());
}
