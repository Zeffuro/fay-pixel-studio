use super::{Phase, SceneList, State};
use base64::{Engine, engine::general_purpose::STANDARD};
use eframe::egui;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};
use tungstenite::{
    HandshakeError, Message, WebSocket, client::client_with_config, protocol::WebSocketConfig,
};
use zeroize::Zeroizing;

const TIMEOUT: Duration = Duration::from_secs(8);
const IDLE: Duration = Duration::from_secs(20);
const SCENES: u32 = 1 << 2;
const CONFIG: u32 = 1 << 1;

#[derive(Debug)]
pub(super) enum Failure {
    Transport,
    Authentication,
    Protocol,
}

impl From<io::Error> for Failure {
    fn from(_: io::Error) -> Self {
        Self::Transport
    }
}

type Result<T> = std::result::Result<T, Failure>;
type Socket = WebSocket<TcpStream>;

fn send(socket: &mut Socket, packet: Value) -> Result<()> {
    socket
        .send(Message::Text(packet.to_string().into()))
        .map_err(|_| Failure::Transport)
}

fn receive(socket: &mut Socket, timeout: Duration) -> Result<Value> {
    let mut deadline = Instant::now() + timeout;
    let mut can_ping = timeout == IDLE;
    loop {
        if Instant::now() >= deadline {
            if !can_ping {
                return Err(Failure::Transport);
            }
            socket
                .send(Message::Ping(Default::default()))
                .map_err(|_| Failure::Transport)?;
            deadline = Instant::now() + TIMEOUT;
            can_ping = false;
        }
        match socket.read() {
            Ok(Message::Text(data)) => {
                return serde_json::from_str(&data).map_err(|_| Failure::Protocol);
            }
            Ok(Message::Ping(_)) => socket.flush().map_err(|_| Failure::Transport)?,
            Ok(Message::Pong(_)) if timeout == IDLE => {
                deadline = Instant::now() + IDLE;
                can_ping = true;
            }
            Ok(Message::Pong(_)) => {}
            Ok(Message::Close(frame)) => {
                return Err(match frame.map(|f| u16::from(f.code)) {
                    Some(4009) => Failure::Authentication,
                    Some(4000..=4011) => Failure::Protocol,
                    _ => Failure::Transport,
                });
            }
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return Err(Failure::Transport),
            _ => return Err(Failure::Protocol),
        }
    }
}

fn name(field: &Value) -> Result<&str> {
    field
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 1024)
        .ok_or(Failure::Protocol)
}

fn identify(hello: &Value, password: &str) -> Result<Value> {
    if hello["op"] != 0 || hello["d"]["rpcVersion"].as_u64().unwrap_or_default() < 1 {
        return Err(Failure::Protocol);
    }
    let auth = &hello["d"]["authentication"];
    if auth.is_null() || password.is_empty() {
        return Err(Failure::Authentication);
    }
    let salt = name(&auth["salt"])?;
    let challenge = name(&auth["challenge"])?;
    let secret = Zeroizing::new(
        STANDARD.encode(
            Sha256::new()
                .chain_update(password)
                .chain_update(salt)
                .finalize(),
        ),
    );
    let response = STANDARD.encode(
        Sha256::new()
            .chain_update(secret.as_bytes())
            .chain_update(challenge)
            .finalize(),
    );
    Ok(json!({"op": 1, "d": {
        "rpcVersion": 1,
        "authentication": response,
        "eventSubscriptions": CONFIG | SCENES,
    }}))
}

fn request_collection(socket: &mut Socket) -> Result<()> {
    send(
        socket,
        json!({"op": 6, "d": {"requestType":"GetSceneCollectionList","requestId":"collection"}}),
    )
}

fn scene_id(scene: &Value) -> Result<Option<&str>> {
    scene.get("sceneUuid").map(name).transpose()
}

fn scenes(data: &Value) -> Result<(SceneList, String)> {
    if data["requestType"] != "GetSceneList"
        || data["requestId"] != "scenes"
        || data["requestStatus"]["result"] != true
    {
        return Err(Failure::Protocol);
    }
    let body = &data["responseData"];
    let program = name(&body["currentProgramSceneName"])?;
    let list = body["scenes"]
        .as_array()
        .filter(|list| list.len() <= 1024)
        .ok_or(Failure::Protocol)?;
    let mut names = SceneList::new();
    let mut ids = BTreeSet::new();
    for scene in list {
        let uuid = scene_id(scene)?;
        if uuid.is_some_and(|id| !ids.insert(id)) {
            return Err(Failure::Protocol);
        }
        names.insert(
            name(&scene["sceneName"])?.to_owned(),
            uuid.map(str::to_owned),
        );
    }
    if names.len() != list.len() || !names.contains_key(program) {
        return Err(Failure::Protocol);
    }
    Ok((names, program.to_owned()))
}

pub(super) fn listen(
    shared: &Mutex<State>,
    ctx: &egui::Context,
    port: u16,
    password: &str,
    stop: &mpsc::Receiver<()>,
) -> Result<()> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let tcp = TcpStream::connect_timeout(&address, Duration::from_millis(300))?;
    tcp.set_nonblocking(true)?;
    {
        let mut state = shared.lock().unwrap();
        if stop.try_recv().is_ok() {
            return Ok(());
        }
        state.socket = Some(tcp.try_clone()?);
    }
    let config = WebSocketConfig::default()
        .max_message_size(Some(512 * 1024))
        .max_frame_size(Some(512 * 1024));
    let deadline = Instant::now() + TIMEOUT;
    let mut handshake = client_with_config(format!("ws://{address}/"), tcp, Some(config));
    let mut socket = loop {
        match handshake {
            Ok((socket, _)) => break socket,
            Err(HandshakeError::Interrupted(partial)) if Instant::now() < deadline => {
                if stop.recv_timeout(Duration::from_millis(10)).is_ok() {
                    return Ok(());
                }
                handshake = partial.handshake();
            }
            Err(_) => return Err(Failure::Transport),
        }
    };
    socket.get_ref().set_nonblocking(false)?;
    socket
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(200)))?;
    socket
        .get_ref()
        .set_write_timeout(Some(Duration::from_millis(500)))?;
    let hello = receive(&mut socket, TIMEOUT)?;
    send(&mut socket, identify(&hello, password)?)?;
    let reply = receive(&mut socket, TIMEOUT)?;
    if reply["op"] != 2 || reply["d"]["negotiatedRpcVersion"] != 1 {
        return Err(Failure::Protocol);
    }
    request_collection(&mut socket)?;
    let mut collection = None;
    let mut waiting = Some(Instant::now());
    let mut refresh = false;
    while stop.try_recv().is_err() {
        let timeout = match waiting {
            Some(start) => TIMEOUT
                .checked_sub(start.elapsed())
                .ok_or(Failure::Transport)?,
            None => IDLE,
        };
        let packet = receive(&mut socket, timeout)?;
        let data = &packet["d"];
        match packet["op"].as_u64() {
            Some(7) if waiting.is_some() => {
                let Some(current) = collection.take() else {
                    if data["requestType"] != "GetSceneCollectionList"
                        || data["requestId"] != "collection"
                        || data["requestStatus"]["result"] != true
                    {
                        return Err(Failure::Protocol);
                    }
                    collection =
                        Some(name(&data["responseData"]["currentSceneCollectionName"])?.to_owned());
                    send(
                        &mut socket,
                        json!({"op":6,"d":{"requestType":"GetSceneList","requestId":"scenes"}}),
                    )?;
                    continue;
                };
                let (names, program) = scenes(data)?;
                if refresh {
                    refresh = false;
                    request_collection(&mut socket)?;
                    waiting = Some(Instant::now());
                    continue;
                }
                shared.lock().unwrap().discover(current, names, program);
                waiting = None;
            }
            Some(5) => match name(&data["eventType"])? {
                "CurrentProgramSceneChanged" => {
                    let current = name(&data["eventData"]["sceneName"])?;
                    let uuid = scene_id(&data["eventData"])?;
                    let mut state = shared.lock().unwrap();
                    if state.view.phase == Phase::Connected {
                        if let Some(uuid) = uuid
                            && let Some(expected) = state.view.scenes.get(current)
                            && expected.as_deref() != Some(uuid)
                        {
                            state.disarm();
                        }
                        state.program_changed(current);
                    }
                    if waiting.is_some() {
                        refresh = true;
                    }
                }
                "CurrentSceneCollectionChanging" => {
                    let mut state = shared.lock().unwrap();
                    state.disarm();
                    state.reset(Phase::Connecting);
                }
                event @ ("SceneListChanged"
                | "SceneNameChanged"
                | "SceneCreated"
                | "SceneRemoved"
                | "CurrentSceneCollectionChanged") => {
                    if matches!(event, "SceneRemoved" | "SceneNameChanged") {
                        let key = if event == "SceneRemoved" {
                            "sceneName"
                        } else {
                            "oldSceneName"
                        };
                        let old = name(&data["eventData"][key])?;
                        let mut state = shared.lock().unwrap();
                        state.view.generation += 1;
                        state.view.scenes.remove(old);
                        state.view.mappings.remove(old);
                        if state.view.program == old {
                            state.pending = None;
                        }
                    }
                    if event == "CurrentSceneCollectionChanged" {
                        let mut state = shared.lock().unwrap();
                        state.disarm();
                        state.reset(Phase::Connecting);
                    }
                    if waiting.is_some() {
                        refresh = true;
                    } else {
                        request_collection(&mut socket)?;
                        waiting = Some(Instant::now());
                    }
                }
                _ => continue,
            },
            _ => return Err(Failure::Protocol),
        }
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
    Ok(())
}
