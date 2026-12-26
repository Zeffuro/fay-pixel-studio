use super::*;
use pixel_timeline::Cue;
use serde_json::{Value, json};
use std::net::{Ipv4Addr, TcpListener};
use tungstenite::{Message, WebSocket, protocol::CloseFrame};

type Socket = WebSocket<TcpStream>;

fn wait_for(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline, "OBS test server timed out");
        thread::sleep(Duration::from_millis(5));
    }
}

fn connect() -> (TcpListener, Link) {
    connect_with_password(false)
}

fn connect_with_password(remember: bool) -> (TcpListener, Link) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let link = Link::start(
        egui::Context::default(),
        port,
        Zeroizing::new("maïs".into()),
        remember,
        None,
    )
    .unwrap();
    (listener, link)
}

fn accept(listener: &TcpListener) -> TcpStream {
    let mut stream = None;
    wait_for(|| {
        stream = listener.accept().ok();
        stream.is_some()
    });
    let (stream, peer) = stream.unwrap();
    assert!(peer.ip().is_loopback());
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    stream
}

fn write(socket: &mut Socket, packet: Value) {
    socket
        .send(Message::Text(packet.to_string().into()))
        .unwrap();
}

fn read(socket: &mut Socket) -> Value {
    let text = socket.read().unwrap().into_text().unwrap();
    assert!(!text.contains("maïs"));
    serde_json::from_str(&text).unwrap()
}

fn authenticate(listener: &TcpListener) -> Socket {
    let mut socket = tungstenite::accept(accept(listener)).unwrap();
    write(
        &mut socket,
        json!({"op":0,"d":{
            "rpcVersion":1,"authentication":{"salt":"SALT","challenge":"example"}
        }}),
    );
    assert_eq!(
        read(&mut socket),
        json!({"op":1,"d":{
            "rpcVersion":1,"eventSubscriptions":6,
            "authentication":"A0xLK/pOC/zPXStehNWZOUcp4O+IVFKO7k891pqSJao="
        }})
    );
    socket
}

fn expect_scene_request(socket: &mut Socket) {
    expect_scene_request_in(socket, "Main collection");
}

fn expect_scene_request_in(socket: &mut Socket, collection: &str) {
    assert_eq!(
        read(socket),
        json!({"op":6,"d":{"requestType":"GetSceneCollectionList","requestId":"collection"}})
    );
    write(
        socket,
        json!({"op":7,"d":{
            "requestType":"GetSceneCollectionList","requestId":"collection",
            "requestStatus":{"result":true,"code":100},
            "responseData":{"currentSceneCollectionName":collection}
        }}),
    );
    assert_eq!(
        read(socket),
        json!({"op":6,"d":{
            "requestType":"GetSceneList","requestId":"scenes"
        }})
    );
}

fn scene_list(socket: &mut Socket, program: &str) {
    expect_scene_request(socket);
    reply(socket, program);
}

fn reply(socket: &mut Socket, program: &str) {
    reply_with_id(socket, program, "game-1");
}

fn reply_with_id(socket: &mut Socket, program: &str, game_id: &str) {
    write(
        socket,
        json!({"op":7,"d":{
            "requestType":"GetSceneList","requestId":"scenes",
            "requestStatus":{"result":true,"code":100},
            "responseData":{"currentProgramSceneName":program,"scenes":[
                {"sceneName":"Break"}, {"sceneName":"Game","sceneUuid":game_id}, {"sceneName":"Intro"}
            ]}
        }}),
    );
}

fn event(socket: &mut Socket, ty: &str, scene: &str) {
    write(
        socket,
        json!({"op":5,"d":{"eventType":ty,"eventData":{"sceneName":scene}}}),
    );
}

fn online(listener: &TcpListener, link: &Link, program: &str) -> Socket {
    let mut socket = authenticate(listener);
    write(&mut socket, json!({"op":2,"d":{"negotiatedRpcVersion":1}}));
    scene_list(&mut socket, program);
    wait_for(|| link.state.lock().unwrap().view.phase == Phase::Connected);
    let state = link.state.lock().unwrap();
    assert_eq!(
        state
            .view
            .scenes
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["Break", "Game", "Intro"]
    );
    assert_eq!(state.view.program, program);
    assert!(state.pending.is_none());
    socket
}

fn doc() -> Project {
    let mut doc = Project::default();
    doc.scenes.insert(
        "blue".into(),
        pixel_core::Scene {
            name: "Blue".into(),
            layers: vec![],
        },
    );
    doc.playlists.get_mut("Main").unwrap().items.push(Cue {
        target: Target::Scene("blue".into()),
        duration_ms: 1000,
    });
    doc
}

fn map(link: &Link) {
    let mut state = link.state.lock().unwrap();
    state
        .view
        .mappings
        .insert("Game".into(), Target::Scene("blue".into()));
    state
        .view
        .mappings
        .insert("Break".into(), Target::Playlist("Main".into()));
}

#[test]
fn removing_a_scene_before_rediscovery_drops_its_name_only_link() {
    let (listener, link) = connect();
    let mut socket = online(&listener, &link, "Intro");
    map(&link);
    link.state.lock().unwrap().view.follow = true;
    event(&mut socket, "CurrentProgramSceneChanged", "Break");
    event(&mut socket, "SceneRemoved", "Break");
    expect_scene_request(&mut socket);
    {
        let mut state = link.state.lock().unwrap();
        assert!(state.take_target(&doc()).is_none());
        assert!(!state.view.mappings.contains_key("Break"));
    }
    reply(&mut socket, "Intro");
    wait_for(|| link.state.lock().unwrap().view.scenes.contains_key("Break"));
    let mut state = link.state.lock().unwrap();
    state.program_changed("Break");
    assert!(state.take_target(&doc()).is_none());
    assert!(state.view.mappings.contains_key("Game"));
}

#[test]
fn deleted_targets_cannot_be_reused_after_an_offline_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profiles.obs.json");
    let data = json!({"ports":{
        "4455":{"Main":{"id-1":{"Scene":"blue"}}},
        "4456":{"Work":{"id-2":{"Playlist":"Main"},"id-3":{"Scene":"kept"}}}
    }});
    std::fs::write(&path, serde_json::to_vec(&data).unwrap()).unwrap();
    let mut edited = doc();
    let scene = edited.scenes.remove("blue").unwrap();
    edited.scenes.insert("kept".into(), scene);
    edited.playlists.remove("Main");
    assert!(Automation::default().prune(&edited, Some(path.clone())));
    let mut first = with_links(&path, 4455);
    discover(&mut first, "Main", "Game", "id-1");
    assert!(first.view.mappings.is_empty());
    let mut second = with_links(&path, 4456);
    discover(&mut second, "Work", "Break", "id-2");
    assert!(second.view.mappings.is_empty());
    discover(&mut second, "Work", "Intro screen", "id-3");
    assert_eq!(
        second.view.mappings["Intro screen"],
        Target::Scene("kept".into())
    );
}

#[test]
fn authenticated_program_changes_only_trigger_armed_mappings_once() {
    let doc = doc();
    let (listener, link) = connect();
    let mut socket = online(&listener, &link, "Intro");
    map(&link);
    let state = || link.state.lock().unwrap();
    event(&mut socket, "CurrentProgramSceneChanged", "Game");
    wait_for(|| state().view.program == "Game");
    assert_eq!(state().take_target(&doc), None);
    state().view.follow = true;
    event(&mut socket, "CurrentPreviewSceneChanged", "Break");
    event(&mut socket, "CurrentProgramSceneChanged", "Game");
    event(&mut socket, "SceneListChanged", "");
    expect_scene_request(&mut socket);
    assert_eq!(state().view.program, "Game");
    assert_eq!(state().take_target(&doc), None);
    event(&mut socket, "CurrentProgramSceneChanged", "Break");
    reply(&mut socket, "Game");
    scene_list(&mut socket, "Break");
    assert_eq!(
        state().take_target(&doc),
        Some(Target::Playlist("Main".into()))
    );
    for (scene, target) in [
        ("Game", Target::Scene("blue".into())),
        ("Break", Target::Playlist("Main".into())),
    ] {
        event(&mut socket, "CurrentProgramSceneChanged", scene);
        wait_for(|| state().view.program == scene);
        assert_eq!(state().take_target(&doc), Some(target));
        assert_eq!(state().take_target(&doc), None);
    }
    event(&mut socket, "CurrentSceneCollectionChanging", "");
    event(&mut socket, "CurrentSceneCollectionChanged", "");
    scene_list(&mut socket, "Intro");
    wait_for(|| state().view.program == "Intro");
    assert!(state().view.mappings.is_empty());
    assert!(!state().view.follow);
}

#[test]
fn reconnect_uses_a_fresh_snapshot_without_replaying_a_lost_event() {
    let (listener, link) = connect();
    let mut socket = online(&listener, &link, "Intro");
    map(&link);
    link.state.lock().unwrap().view.follow = true;
    event(&mut socket, "CurrentProgramSceneChanged", "Game");
    wait_for(|| link.state.lock().unwrap().pending.is_some());
    drop(socket);
    wait_for(|| link.state.lock().unwrap().view.phase == Phase::Retry);
    let mut socket = online(&listener, &link, "Break");
    assert!(
        !link
            .state
            .lock()
            .unwrap()
            .view
            .mappings
            .contains_key("Break")
    );
    event(&mut socket, "CurrentProgramSceneChanged", "Game");
    wait_for(|| link.state.lock().unwrap().pending.is_some());
    assert_eq!(
        link.state.lock().unwrap().take_target(&doc()),
        Some(Target::Scene("blue".into()))
    );
    drop(link);
    assert!(socket.read().is_err());
}

#[test]
fn reconnect_disarms_when_a_different_collection_or_scene_reuses_the_same_names() {
    for (collection, game_id) in [
        ("Other collection", "game-1"),
        ("Main collection", "game-2"),
    ] {
        let (listener, link) = connect();
        let socket = online(&listener, &link, "Intro");
        map(&link);
        let state = || link.state.lock().unwrap();
        state().view.follow = true;
        drop(socket);
        wait_for(|| state().view.phase == Phase::Retry);
        let mut socket = authenticate(&listener);
        write(&mut socket, json!({"op":2,"d":{"negotiatedRpcVersion":1}}));
        expect_scene_request_in(&mut socket, collection);
        event(&mut socket, "CurrentProgramSceneChanged", "Game");
        reply_with_id(&mut socket, "Intro", game_id);
        expect_scene_request_in(&mut socket, collection);
        reply_with_id(&mut socket, "Intro", game_id);
        wait_for(|| state().view.phase == Phase::Connected);
        assert_eq!(state().view.collection, collection);
        assert!(!state().view.follow);
        assert!(state().view.mappings.is_empty());
        event(&mut socket, "CurrentProgramSceneChanged", "Game");
        wait_for(|| state().view.program == "Game");
        assert!(state().take_target(&doc()).is_none());
    }
}

#[test]
fn no_credentials_go_to_an_unauthenticated_server_and_rejections_are_terminal() {
    for rejected in [false, true] {
        let (listener, link) = connect_with_password(true);
        let mut socket = if rejected {
            let mut socket = authenticate(&listener);
            socket
                .close(Some(CloseFrame {
                    code: 4009.into(),
                    reason: "secret".into(),
                }))
                .unwrap();
            socket
        } else {
            let mut socket = tungstenite::accept(accept(&listener)).unwrap();
            write(&mut socket, json!({"op":0,"d":{"rpcVersion":1}}));
            socket
        };
        wait_for(|| link.state.lock().unwrap().view.phase == Phase::Failed("obs-auth-error"));
        assert!(link.state.lock().unwrap().save.is_none());
        let mut automation = Automation {
            link: Some(link),
            ..Default::default()
        };
        assert!(automation.take_target(&doc()).is_none());
        assert_eq!(automation.failure, Some("obs-auth-error"));
        assert!(!automation.active());
        assert!(socket.read().is_err());
    }
}

#[test]
fn remembering_requires_opt_in_and_verified_scene_discovery_and_is_only_requested_once() {
    for remember in [true, false] {
        let (listener, link) = connect_with_password(remember);
        let state = || link.state.lock().unwrap();
        let mut socket = authenticate(&listener);
        assert!(state().authenticated_password().is_none());
        write(&mut socket, json!({"op":2,"d":{"negotiatedRpcVersion":1}}));
        expect_scene_request(&mut socket);
        assert!(state().authenticated_password().is_none());
        reply(&mut socket, "Intro");
        wait_for(|| state().view.phase == Phase::Connected);
        let password = state().authenticated_password().map(|(_, p)| p);
        assert_eq!(
            password.as_ref().map(|p| p.as_str()),
            remember.then_some("maïs")
        );
        assert!(state().authenticated_password().is_none());
    }
}

#[test]
fn repeated_scene_ids_reject_the_snapshot_before_saving_or_arming() {
    let (listener, link) = connect_with_password(true);
    let mut socket = authenticate(&listener);
    write(&mut socket, json!({"op":2,"d":{"negotiatedRpcVersion":1}}));
    expect_scene_request(&mut socket);
    write(
        &mut socket,
        json!({"op":7,"d":{
            "requestType":"GetSceneList","requestId":"scenes",
            "requestStatus":{"result":true,"code":100},
            "responseData":{"currentProgramSceneName":"Game","scenes":[
                {"sceneName":"Break","sceneUuid":"same"}, {"sceneName":"Game","sceneUuid":"same"}
            ]}
        }}),
    );
    wait_for(|| link.state.lock().unwrap().view.phase == Phase::Failed("obs-protocol-error"));
    let mut state = link.state.lock().unwrap();
    assert!(state.save.is_none());
    assert!(state.take_target(&doc()).is_none());
}

#[test]
fn disconnect_interrupts_a_stalled_handshake() {
    let (listener, link) = connect();
    let _socket = accept(&listener);
    wait_for(|| link.state.lock().unwrap().socket.is_some());
    let start = Instant::now();
    drop(link);
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn superseded_stale_or_deleted_targets_never_start_playback() {
    let mut doc = doc();
    let mut state = State::default();
    state.discover(
        "Main collection".into(),
        SceneList::from([("Game".into(), None), ("Intro".into(), None)]),
        "Intro".into(),
    );
    state.view.follow = true;
    state
        .view
        .mappings
        .insert("Game".into(), Target::Scene("blue".into()));
    state.program_changed("Game");
    state.program_changed("Intro");
    assert_eq!(state.take_target(&doc), None);
    state.program_changed("Game");
    state.pending.as_mut().unwrap().0 -= Duration::from_secs(3);
    assert_eq!(state.take_target(&doc), None);
    state.program_changed("Intro");
    state.program_changed("Game");
    doc.scenes.clear();
    assert_eq!(state.take_target(&doc), None);
    assert!(state.view.mappings.is_empty());
}

fn discover(state: &mut State, collection: &str, name: &str, uuid: &str) {
    state.discover(
        collection.into(),
        SceneList::from([("Intro".into(), None), (name.into(), Some(uuid.into()))]),
        "Intro".into(),
    );
}

fn with_links(path: &std::path::Path, port: u16) -> State {
    State {
        links: links::Links::load(Some(path.to_owned()), port),
        ..Default::default()
    }
}

#[test]
fn stored_links_are_scoped_by_profile_port_collection_and_id_and_restore_disarmed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("0.obs.json");
    let mut initial = with_links(&path, 4455);
    let target = Target::Scene("blue".to_owned());
    discover(&mut initial, "Main", "Game", "id-1");
    initial.view.mappings.insert("Game".into(), target.clone());
    initial.view.follow = true;
    assert!(initial.links.change(&initial.view, "Game").unwrap().save());
    assert!(initial.links.change(&initial.view, "Intro").is_none());
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap(),
        json!({"ports":{"4455":{"Main":{"id-1":{"Scene":"blue"}}}}})
    );
    for (profile, port, collection, id) in [
        ("1.obs.json", 4455, "Main", "id-1"),
        ("0.obs.json", 4456, "Main", "id-1"),
        ("0.obs.json", 4455, "Other", "id-1"),
        ("0.obs.json", 4455, "Main", "id-2"),
    ] {
        let mut state = with_links(&dir.path().join(profile), port);
        discover(&mut state, collection, "Game", id);
        assert!(state.view.mappings.is_empty());
    }
    let mut state = with_links(&path, 4455);
    discover(&mut state, "Main", "Renamed", "id-1");
    assert_eq!(state.view.mappings["Renamed"], target);
    assert!(!state.view.follow);
    state.program_changed("Renamed");
    assert!(state.take_target(&doc()).is_none());
    state.view.follow = true;
    assert!(state.take_target(&doc()).is_none());
    state.program_changed("Intro");
    state.program_changed("Renamed");
    assert_eq!(state.take_target(&doc()), Some(target));
    discover(&mut state, "Main", "Renamed again", "id-1");
    assert!(!state.view.follow);
    state.view.mappings.clear();
    assert!(
        state
            .links
            .change(&state.view, "Renamed again")
            .unwrap()
            .save()
    );
    let mut state = with_links(&path, 4455);
    discover(&mut state, "Main", "Game", "id-1");
    assert!(state.view.mappings.is_empty());
}

#[test]
fn bad_local_links_are_never_overwritten_and_missing_or_empty_targets_cannot_fire() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("0.obs.json");
    for data in [
        b"invalid".to_vec(),
        vec![b' '; 1024 * 1024 + 1],
        br#"{"ports":{"4455":{"Main":{"":{"Scene":"blue"}}}}}"#.to_vec(),
    ] {
        std::fs::write(&path, &data).unwrap();
        let mut state = with_links(&path, 4455);
        assert!(state.links.failed);
        discover(&mut state, "Main", "Game", "id-1");
        assert!(state.links.change(&state.view, "Game").is_none());
        assert_eq!(std::fs::read(&path).unwrap(), data);
    }
    for target in [
        Target::Scene("removed".into()),
        Target::Playlist("Main".into()),
    ] {
        let data = json!({"ports":{"4455":{"Main":{"id-1":target}}}});
        std::fs::write(&path, serde_json::to_vec(&data).unwrap()).unwrap();
        let mut state = with_links(&path, 4455);
        discover(&mut state, "Main", "Game", "id-1");
        state.view.follow = true;
        state.program_changed("Game");
        assert!(state.take_target(&Project::default()).is_none());
        assert!(state.view.mappings.is_empty());
    }
}
