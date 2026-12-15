//! LAN multiplayer: UDP world discovery plus a small TCP session protocol.
//!
//! A world with `WorldSettings::multiplayer` opens a TCP listener and answers discovery
//! queries on [`DISCOVERY_PORT`]. Clients connect over TCP and exchange newline-delimited
//! JSON messages. The host is authoritative for block edits and relays player, edit and chat
//! updates between everyone.

use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    appearance::Appearance,
    inventory::Stack,
    item::Item,
    scene::{GameMode, Terrain, WORLD_SIZE, WorldSettings},
    voxel::Block,
};

pub const DISCOVERY_PORT: u16 = 47811;
pub const PROTOCOL_VERSION: u32 = 2;
pub const MAX_PLAYERS: usize = 16;

const STATE_INTERVAL: Duration = Duration::from_millis(40);
const CLIENT_TIMEOUT: Duration = Duration::from_secs(8);
const QUERY_INTERVAL: Duration = Duration::from_millis(600);
const ENTRY_TTL: Duration = Duration::from_millis(2400);
const MAX_BUFFER: usize = 1 << 20;
const MAX_LINE: usize = 16 << 10;
const NAME_LIMIT: usize = 24;
const CHAT_LIMIT: usize = 240;
const MAX_DROPS: usize = 512;
const DISCOVERY_QUERY: &[u8] = b"RUSTORIUM_QUERY_V1";
const DISCOVERY_REPLY: &[u8] = b"RUSTORIUM_WORLD_V1 ";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announcement {
    pub version: u32,
    pub name: String,
    pub terrain: Terrain,
    pub mode: GameMode,
    pub players: u32,
    pub max_players: u32,
    pub port: u16,
}

/// A live multiplayer world found on the local network.
#[derive(Clone, PartialEq, Eq)]
pub struct DiscoveredWorld {
    pub addr: SocketAddr,
    pub settings: WorldSettings,
    pub players: u32,
    pub max_players: u32,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PlayerInfo {
    pub id: u32,
    pub name: String,
    pub appearance: Appearance,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PlayerState {
    pub id: u32,
    pub feet: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub velocity_y: f32,
    pub grounded: bool,
    pub held: Option<Item>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            id: 0,
            feet: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            velocity_y: 0.0,
            grounded: true,
            held: None,
        }
    }
}

/// A dropped item replicated between players.
#[derive(Clone, Serialize, Deserialize)]
pub struct DropState {
    pub id: u64,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub stack: Stack,
    pub age: f32,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct RemoteSnapshot {
    pub info: PlayerInfo,
    pub state: Option<PlayerState>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum ClientMessage {
    Hello {
        version: u32,
        name: String,
        appearance: Appearance,
    },
    State(PlayerState),
    Edit {
        cell: [i32; 3],
        block: Block,
    },
    Chat {
        text: String,
    },
    Drop(DropState),
    Take {
        id: u64,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum ServerMessage {
    Welcome {
        you: u32,
        settings: WorldSettings,
        players: Vec<RemoteSnapshot>,
        edits: Vec<([i32; 3], Block)>,
        #[serde(default)]
        drops: Vec<DropState>,
    },
    Joined(PlayerInfo),
    Left {
        id: u32,
    },
    State(PlayerState),
    Edit {
        cell: [i32; 3],
        block: Block,
    },
    Chat {
        from: String,
        text: String,
    },
    Drop(DropState),
    Take {
        id: u64,
    },
    Reject {
        reason: String,
    },
}

#[derive(Clone)]
pub enum NetEvent {
    Welcome {
        you: u32,
        settings: WorldSettings,
        players: Vec<RemoteSnapshot>,
        edits: Vec<([i32; 3], Block)>,
        drops: Vec<DropState>,
    },
    PlayerJoined(PlayerInfo),
    PlayerLeft(u32),
    PlayerState(PlayerState),
    BlockEdit {
        cell: [i32; 3],
        block: Block,
    },
    Chat {
        from: String,
        text: String,
    },
    DropSpawned(DropState),
    DropTaken(u64),
    Disconnected(String),
    Rejected(String),
}

enum Role {
    Host(Host),
    Client(Client),
}

/// One multiplayer connection: either the authoritative host or a joined client.
pub struct Session {
    role: Role,
    settings: WorldSettings,
}

trait MessageBuffer {
    fn write_buffer(&mut self) -> &mut Vec<u8>;
    fn closed(&self) -> bool;
}

fn queue_message<M: Serialize>(target: &mut impl MessageBuffer, message: &M) {
    if target.closed() {
        return;
    }
    let Ok(mut json) = serde_json::to_vec(message) else {
        return;
    };
    json.push(b'\n');
    let buffer = target.write_buffer();
    if buffer.len() + json.len() <= MAX_BUFFER {
        buffer.extend_from_slice(&json);
    }
}

impl Session {
    /// Opens a world for LAN play. The listener gets an ephemeral TCP port; discovery uses
    /// [`DISCOVERY_PORT`] when it is free.
    pub fn host(
        settings: WorldSettings,
        host: PlayerInfo,
        edits: Vec<([i32; 3], Block)>,
    ) -> io::Result<Self> {
        Self::host_on(settings, host, edits, Some(DISCOVERY_PORT))
    }

    fn host_on(
        settings: WorldSettings,
        host: PlayerInfo,
        edits: Vec<([i32; 3], Block)>,
        discovery_port: Option<u16>,
    ) -> io::Result<Self> {
        let host = Host::new(settings.clone(), host, edits, discovery_port)?;
        Ok(Self {
            role: Role::Host(host),
            settings,
        })
    }

    /// Connects to a hosted world. The returned session starts in the handshake phase; the
    /// poll loop yields [`NetEvent::Welcome`] once the host has sent the world snapshot.
    pub fn join(
        addr: SocketAddr,
        name: &str,
        appearance: Appearance,
        initial: &PlayerState,
    ) -> io::Result<Self> {
        let stream = TcpStream::connect_timeout(&addr, Duration::from_millis(1500))?;
        stream.set_nodelay(true)?;
        stream.set_nonblocking(true)?;
        let mut client = Client::new(stream, Instant::now());
        client.send(&ClientMessage::Hello {
            version: PROTOCOL_VERSION,
            name: clean_name(name).unwrap_or_else(|| "Игрок".into()),
            appearance,
        });
        let mut state = initial.clone();
        state.id = 0;
        if let Some(valid) = sanitize_state(state) {
            client.send(&ClientMessage::State(valid));
        }
        Ok(Self {
            role: Role::Client(client),
            settings: WorldSettings {
                name: String::new(),
                terrain: Terrain::default(),
                mode: GameMode::default(),
                multiplayer: true,
            },
        })
    }

    pub fn is_host(&self) -> bool {
        matches!(self.role, Role::Host(_))
    }

    pub fn settings(&self) -> &WorldSettings {
        &self.settings
    }

    /// Opens TCP listener address and whether LAN discovery is available (host only).
    pub fn host_status(&self) -> Option<(SocketAddr, bool)> {
        match &self.role {
            Role::Host(host) => Some((host.listener.local_addr().ok()?, host.udp.is_some())),
            Role::Client(_) => None,
        }
    }

    pub fn poll(&mut self, now: Instant, local_state: Option<&PlayerState>) -> Vec<NetEvent> {
        match &mut self.role {
            Role::Host(host) => host.poll(now, local_state),
            Role::Client(client) => {
                let events = client.poll(now);
                for event in &events {
                    if let NetEvent::Welcome { settings, .. } = event {
                        self.settings = settings.clone();
                    }
                }
                events
            }
        }
    }

    /// Host: records the edit in the snapshot and relays it. Client: queues it for the host.
    pub fn send_block_edit(&mut self, cell: [i32; 3], block: Block) {
        if !valid_cell(cell) {
            return;
        }
        match &mut self.role {
            Role::Host(host) => {
                host.edits.insert(cell, block);
                host.broadcast(&ServerMessage::Edit { cell, block }, None);
            }
            Role::Client(client) => client.send(&ClientMessage::Edit { cell, block }),
        }
    }

    pub fn send_chat(&mut self, text: &str) {
        let Some(text) = clean_chat(text) else {
            return;
        };
        match &mut self.role {
            Role::Host(host) => {
                let message = ServerMessage::Chat {
                    from: host.host.name.clone(),
                    text,
                };
                host.broadcast(&message, None);
            }
            Role::Client(client) => client.send(&ClientMessage::Chat { text }),
        }
    }

    /// Spawns a dropped item for everyone. The caller keeps its own local copy.
    pub fn send_drop(&mut self, drop: DropState) {
        let Some(drop) = sanitize_drop(drop) else {
            return;
        };
        match &mut self.role {
            Role::Host(host) => {
                host.add_drop(drop, None);
            }
            Role::Client(client) => client.send(&ClientMessage::Drop(drop)),
        }
    }

    /// Removes a dropped item for everyone after the local player picked it up.
    pub fn send_take(&mut self, id: u64) {
        match &mut self.role {
            Role::Host(host) => host.take_drop(id, None),
            Role::Client(client) => client.send(&ClientMessage::Take { id }),
        }
    }

    /// Sends the local player snapshot to the host (clients only; throttled).
    pub fn send_state(&mut self, state: &PlayerState, now: Instant) {
        if let Role::Client(client) = &mut self.role {
            client.send_state(state, now);
        }
    }
}

struct HostClient {
    stream: TcpStream,
    read_buf: Vec<u8>,
    write_buf: Vec<u8>,
    info: Option<PlayerInfo>,
    state: Option<PlayerState>,
    last_seen: Instant,
}

impl MessageBuffer for HostClient {
    fn write_buffer(&mut self) -> &mut Vec<u8> {
        &mut self.write_buf
    }

    fn closed(&self) -> bool {
        false
    }
}

struct Host {
    listener: TcpListener,
    udp: Option<UdpSocket>,
    port: u16,
    settings: WorldSettings,
    host: PlayerInfo,
    host_state: Option<PlayerState>,
    edits: BTreeMap<[i32; 3], Block>,
    drops: BTreeMap<u64, DropState>,
    clients: Vec<HostClient>,
    next_id: u32,
    next_state: Instant,
}

impl Host {
    fn new(
        settings: WorldSettings,
        host: PlayerInfo,
        edits: Vec<([i32; 3], Block)>,
        discovery_port: Option<u16>,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let udp = discovery_port.and_then(|port| {
            let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).ok()?;
            socket.set_nonblocking(true).ok()?;
            Some(socket)
        });
        let now = Instant::now();
        Ok(Self {
            listener,
            udp,
            port,
            settings,
            host: PlayerInfo { id: 0, ..host },
            host_state: None,
            edits: edits
                .into_iter()
                .filter(|(cell, _)| valid_cell(*cell))
                .collect(),
            drops: BTreeMap::new(),
            clients: Vec::new(),
            next_id: 1,
            next_state: now,
        })
    }

    fn poll(&mut self, now: Instant, local_state: Option<&PlayerState>) -> Vec<NetEvent> {
        let mut events = Vec::new();
        if let Some(state) = local_state {
            let mut state = state.clone();
            state.id = 0;
            if let Some(state) = sanitize_state(state) {
                self.host_state = Some(state);
            }
        }
        self.answer_discovery();
        self.accept_clients(now);

        let mut index = 0;
        while index < self.clients.len() {
            let mut drop_reason = None;
            let mut lines = Vec::new();
            {
                let client = &mut self.clients[index];
                match read_client_messages(client, now) {
                    Ok(read) => lines = read,
                    Err(reason) => drop_reason = Some(reason),
                }
            }
            for line in lines {
                match self.handle_client_message(index, &line, now) {
                    Ok(Some(event)) => events.push(event),
                    Ok(None) => {}
                    Err(reason) => {
                        if let Some(client) = self.clients.get_mut(index) {
                            queue_message(
                                client,
                                &ServerMessage::Reject {
                                    reason: reason.clone(),
                                },
                            );
                            let _ = flush_host_client(client);
                        }
                        drop_reason = Some(reason);
                        break;
                    }
                }
            }
            if drop_reason.is_none()
                && now.saturating_duration_since(self.clients[index].last_seen) > CLIENT_TIMEOUT
            {
                drop_reason = Some(String::new());
            }
            if drop_reason.is_none() && flush_host_client(&mut self.clients[index]).is_err() {
                drop_reason = Some(String::new());
            }
            if let Some(reason) = drop_reason {
                if let Some(event) = self.remove_client(index, reason) {
                    events.push(event);
                }
            } else {
                index += 1;
            }
        }

        if now >= self.next_state {
            self.next_state = now + STATE_INTERVAL;
            if let Some(state) = &self.host_state {
                self.broadcast(&ServerMessage::State(state.clone()), None);
            }
        }
        events
    }

    fn answer_discovery(&mut self) {
        let Some(socket) = &self.udp else {
            return;
        };
        let mut buffer = [0; 256];
        loop {
            let Ok((length, peer)) = socket.recv_from(&mut buffer) else {
                break;
            };
            if &buffer[..length] != DISCOVERY_QUERY {
                continue;
            }
            let announcement = Announcement {
                version: PROTOCOL_VERSION,
                name: self.settings.name.clone(),
                terrain: self.settings.terrain,
                mode: self.settings.mode,
                players: 1 + self.clients.iter().filter(|c| c.info.is_some()).count() as u32,
                max_players: MAX_PLAYERS as u32,
                port: self.port,
            };
            let Ok(json) = serde_json::to_vec(&announcement) else {
                continue;
            };
            let mut reply = Vec::with_capacity(DISCOVERY_REPLY.len() + json.len());
            reply.extend_from_slice(DISCOVERY_REPLY);
            reply.extend_from_slice(&json);
            let _ = socket.send_to(&reply, peer);
        }
    }

    fn accept_clients(&mut self, now: Instant) {
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(true);
                    let _ = stream.set_nodelay(true);
                    self.clients.push(HostClient {
                        stream,
                        read_buf: Vec::new(),
                        write_buf: Vec::new(),
                        info: None,
                        state: None,
                        last_seen: now,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    fn handle_client_message(
        &mut self,
        index: usize,
        line: &[u8],
        now: Instant,
    ) -> Result<Option<NetEvent>, String> {
        let message: ClientMessage =
            serde_json::from_slice(line).map_err(|_| "Некорректное сообщение.".to_owned())?;
        let joined = self.clients[index].info.is_some();
        if !joined {
            let ClientMessage::Hello {
                version,
                name,
                appearance,
            } = message
            else {
                return Err("Сначала нужно поздороваться.".into());
            };
            if version != PROTOCOL_VERSION {
                return Err("Несовместимая версия игры.".into());
            }
            let name = clean_name(&name).ok_or_else(|| "Некорректное имя игрока.".to_owned())?;
            if !appearance.is_valid() {
                return Err("Некорректная внешность игрока.".into());
            }
            if self.clients.iter().filter(|c| c.info.is_some()).count() >= MAX_PLAYERS - 1 {
                return Err("Сервер заполнен.".into());
            }
            let info = PlayerInfo {
                id: self.next_id,
                name,
                appearance,
            };
            self.next_id += 1;

            let mut players = Vec::new();
            players.push(RemoteSnapshot {
                info: self.host.clone(),
                state: self.host_state.clone(),
            });
            for client in &self.clients {
                if let Some(info) = &client.info {
                    players.push(RemoteSnapshot {
                        info: info.clone(),
                        state: client.state.clone(),
                    });
                }
            }
            let edits = self
                .edits
                .iter()
                .map(|(&cell, &block)| (cell, block))
                .collect();
            let drops = self.drops.values().cloned().collect();
            let welcome = ServerMessage::Welcome {
                you: info.id,
                settings: self.settings.clone(),
                players,
                edits,
                drops,
            };
            self.clients[index].info = Some(info.clone());
            self.clients[index].last_seen = now;
            queue_message(&mut self.clients[index], &welcome);
            self.broadcast(&ServerMessage::Joined(info.clone()), Some(index));
            return Ok(Some(NetEvent::PlayerJoined(info)));
        }

        let id = self.clients[index].info.as_ref().expect("joined").id;
        match message {
            ClientMessage::Hello { .. } => Ok(None),
            ClientMessage::State(mut state) => {
                state.id = id;
                let Some(state) = sanitize_state(state) else {
                    return Ok(None);
                };
                self.clients[index].state = Some(state.clone());
                self.broadcast(&ServerMessage::State(state.clone()), Some(index));
                Ok(Some(NetEvent::PlayerState(state)))
            }
            ClientMessage::Edit { cell, block } => {
                if !valid_cell(cell) {
                    return Ok(None);
                }
                self.edits.insert(cell, block);
                self.broadcast(&ServerMessage::Edit { cell, block }, Some(index));
                Ok(Some(NetEvent::BlockEdit { cell, block }))
            }
            ClientMessage::Chat { text } => {
                let Some(text) = clean_chat(&text) else {
                    return Ok(None);
                };
                let from = self.clients[index]
                    .info
                    .as_ref()
                    .expect("joined")
                    .name
                    .clone();
                self.broadcast(
                    &ServerMessage::Chat {
                        from: from.clone(),
                        text: text.clone(),
                    },
                    Some(index),
                );
                Ok(Some(NetEvent::Chat { from, text }))
            }
            ClientMessage::Drop(drop) => {
                let Some(drop) = sanitize_drop(drop) else {
                    return Ok(None);
                };
                let owner = self.clients[index].info.as_ref().map(|info| info.id);
                if owner != Some((drop.id >> 32) as u32) {
                    return Ok(None);
                }
                if !self.add_drop(drop.clone(), Some(index)) {
                    return Ok(None);
                }
                Ok(Some(NetEvent::DropSpawned(drop)))
            }
            ClientMessage::Take { id } => {
                self.take_drop(id, Some(index));
                Ok(Some(NetEvent::DropTaken(id)))
            }
        }
    }

    fn remove_client(&mut self, index: usize, _reason: String) -> Option<NetEvent> {
        let removed = self.clients.remove(index);
        let info = removed.info?;
        self.broadcast(&ServerMessage::Left { id: info.id }, None);
        Some(NetEvent::PlayerLeft(info.id))
    }

    fn add_drop(&mut self, drop: DropState, skip: Option<usize>) -> bool {
        if self.drops.len() >= MAX_DROPS || self.drops.contains_key(&drop.id) {
            return false;
        }
        self.drops.insert(drop.id, drop.clone());
        self.broadcast(&ServerMessage::Drop(drop), skip);
        true
    }

    fn take_drop(&mut self, id: u64, skip: Option<usize>) {
        self.drops.remove(&id);
        self.broadcast(&ServerMessage::Take { id }, skip);
    }

    fn broadcast(&mut self, message: &ServerMessage, skip: Option<usize>) {
        for (index, client) in self.clients.iter_mut().enumerate() {
            if Some(index) == skip || client.info.is_none() {
                continue;
            }
            queue_message(client, message);
        }
    }
}

struct Client {
    stream: TcpStream,
    read_buf: Vec<u8>,
    write_buf: Vec<u8>,
    id: Option<u32>,
    next_state: Instant,
    last_received: Instant,
    closed: Option<String>,
}

impl MessageBuffer for Client {
    fn write_buffer(&mut self) -> &mut Vec<u8> {
        &mut self.write_buf
    }

    fn closed(&self) -> bool {
        self.closed.is_some()
    }
}

impl Client {
    fn new(stream: TcpStream, now: Instant) -> Self {
        Self {
            stream,
            read_buf: Vec::new(),
            write_buf: Vec::new(),
            id: None,
            next_state: now,
            last_received: now,
            closed: None,
        }
    }

    fn queue(&mut self, message: &ClientMessage) {
        queue_message(self, message);
    }

    fn send(&mut self, message: &ClientMessage) {
        self.queue(message);
        if self.closed.is_none() && flush_client_stream(self).is_err() {
            self.closed = Some("Соединение потеряно.".into());
        }
    }

    fn send_state(&mut self, state: &PlayerState, now: Instant) {
        if self.closed.is_some() || now < self.next_state {
            return;
        }
        self.next_state = now + STATE_INTERVAL;
        let mut state = state.clone();
        state.id = self.id.unwrap_or(0);
        if let Some(state) = sanitize_state(state) {
            self.send(&ClientMessage::State(state));
        }
    }

    fn poll(&mut self, now: Instant) -> Vec<NetEvent> {
        if let Some(reason) = &self.closed {
            return vec![NetEvent::Disconnected(reason.clone())];
        }
        let mut events = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            match self.stream.read(&mut buffer) {
                Ok(0) => {
                    self.closed = Some("Соединение закрыто.".into());
                    break;
                }
                Ok(length) => {
                    self.last_received = now;
                    if self.read_buf.len() + length > MAX_BUFFER {
                        self.closed = Some("Слишком много данных.".into());
                        break;
                    }
                    self.read_buf.extend_from_slice(&buffer[..length]);
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => {
                    self.closed = Some(format!("Ошибка сети: {error}"));
                    break;
                }
            }
        }
        for line in take_lines(&mut self.read_buf) {
            let Ok(message) = serde_json::from_slice::<ServerMessage>(&line) else {
                continue;
            };
            match message {
                ServerMessage::Welcome {
                    you,
                    settings,
                    players,
                    edits,
                    drops,
                } => {
                    self.id = Some(you);
                    events.push(NetEvent::Welcome {
                        you,
                        settings,
                        players,
                        edits: edits
                            .into_iter()
                            .filter(|(cell, _)| valid_cell(*cell))
                            .collect(),
                        drops: drops.into_iter().filter_map(sanitize_drop).collect(),
                    });
                }
                ServerMessage::Joined(info) => {
                    if self.id != Some(info.id) {
                        events.push(NetEvent::PlayerJoined(info));
                    }
                }
                ServerMessage::Left { id } => events.push(NetEvent::PlayerLeft(id)),
                ServerMessage::State(state) => {
                    if let Some(state) = sanitize_state(state) {
                        events.push(NetEvent::PlayerState(state));
                    }
                }
                ServerMessage::Edit { cell, block } => {
                    if valid_cell(cell) {
                        events.push(NetEvent::BlockEdit { cell, block });
                    }
                }
                ServerMessage::Chat { from, text } => {
                    if let Some(text) = clean_chat(&text) {
                        let from = clean_name(&from).unwrap_or_else(|| "Игрок".into());
                        events.push(NetEvent::Chat { from, text });
                    }
                }
                ServerMessage::Drop(drop) => {
                    if let Some(drop) = sanitize_drop(drop) {
                        events.push(NetEvent::DropSpawned(drop));
                    }
                }
                ServerMessage::Take { id } => events.push(NetEvent::DropTaken(id)),
                ServerMessage::Reject { reason } => {
                    self.closed = Some("Сервер отклонил подключение.".into());
                    events.push(NetEvent::Rejected(reason));
                }
            }
        }
        if self.closed.is_none() && flush_client_stream(self).is_err() {
            self.closed = Some("Соединение потеряно.".into());
        }
        if self.closed.is_none() && now.duration_since(self.last_received) > CLIENT_TIMEOUT {
            self.closed = Some("Сервер не отвечает.".into());
        }
        if let Some(reason) = &self.closed
            && !matches!(events.last(), Some(NetEvent::Rejected(_)))
        {
            events.push(NetEvent::Disconnected(reason.clone()));
        }
        events
    }
}

fn read_client_messages(target: &mut HostClient, now: Instant) -> Result<Vec<Vec<u8>>, String> {
    let mut buffer = [0; 4096];
    loop {
        match target.stream.read(&mut buffer) {
            Ok(0) => return Err("Соединение закрыто.".into()),
            Ok(length) => {
                if target.read_buf.len() + length > MAX_BUFFER {
                    return Err("Слишком много данных.".into());
                }
                target.read_buf.extend_from_slice(&buffer[..length]);
                target.last_seen = now;
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => return Err(format!("Ошибка сети: {error}")),
        }
    }
    Ok(take_lines(&mut target.read_buf))
}

fn flush_host_client(target: &mut HostClient) -> io::Result<()> {
    while !target.write_buf.is_empty() {
        match target.stream.write(&target.write_buf) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => target.write_buf.drain(..written),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => return Err(error),
        };
    }
    Ok(())
}

fn flush_client_stream(target: &mut Client) -> io::Result<()> {
    while !target.write_buf.is_empty() {
        match target.stream.write(&target.write_buf) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => target.write_buf.drain(..written),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => return Err(error),
        };
    }
    Ok(())
}

fn take_lines(buffer: &mut Vec<u8>) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    let mut start = 0;
    while let Some(offset) = buffer[start..].iter().position(|&byte| byte == b'\n') {
        let end = start + offset;
        if end > start && end - start <= MAX_LINE {
            lines.push(buffer[start..end].to_vec());
        }
        start = end + 1;
    }
    if start > 0 {
        buffer.drain(..start);
    }
    lines
}

fn clean_name(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_LIMIT || name.chars().any(char::is_control) {
        return None;
    }
    Some(name.to_owned())
}

fn clean_chat(text: &str) -> Option<String> {
    let text: String = text
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(CHAT_LIMIT)
        .collect();
    (!text.is_empty()).then_some(text)
}

fn valid_cell(cell: [i32; 3]) -> bool {
    (0..WORLD_SIZE.x).contains(&cell[0])
        && (0..WORLD_SIZE.y).contains(&cell[1])
        && (0..WORLD_SIZE.z).contains(&cell[2])
}

fn sanitize_state(mut state: PlayerState) -> Option<PlayerState> {
    if !state.feet.iter().all(|value| value.is_finite())
        || !state.yaw.is_finite()
        || !state.pitch.is_finite()
        || !state.velocity_y.is_finite()
    {
        return None;
    }
    if state.feet[0].abs() > 512.0 || state.feet[2].abs() > 512.0 || state.feet[1].abs() > 512.0 {
        return None;
    }
    state.yaw = state.yaw.rem_euclid(std::f32::consts::TAU);
    state.pitch = state.pitch.clamp(-1.56, 1.56);
    state.velocity_y = state.velocity_y.clamp(-64.0, 64.0);
    if state.held.is_some_and(|item| !item.is_valid()) {
        state.held = None;
    }
    Some(state)
}

fn sanitize_drop(mut drop: DropState) -> Option<DropState> {
    if !drop.position.iter().all(|value| value.is_finite())
        || !drop.velocity.iter().all(|value| value.is_finite())
        || !drop.age.is_finite()
    {
        return None;
    }
    let size = WORLD_SIZE.as_vec3();
    if drop.position[0] < -32.0
        || drop.position[2] < -32.0
        || drop.position[1] < -64.0
        || drop.position[0] > size.x + 32.0
        || drop.position[2] > size.z + 32.0
        || drop.position[1] > size.y + 64.0
    {
        return None;
    }
    if !drop.stack.item.is_valid() || drop.stack.count == 0 {
        return None;
    }
    drop.stack.count = drop.stack.count.min(drop.stack.item.stack_limit());
    drop.velocity = drop.velocity.map(|value| value.clamp(-64.0, 64.0));
    drop.age = drop.age.clamp(0.0, 3600.0);
    Some(drop)
}

/// LAN discovery browser used by the "Сетевая игра" screen.
pub struct Discovery {
    socket: Option<UdpSocket>,
    port: u16,
    next_query: Instant,
    worlds: Vec<DiscoveredWorld>,
    seen: BTreeMap<SocketAddr, Instant>,
}

impl Discovery {
    pub fn new() -> Self {
        Self::on_port(DISCOVERY_PORT)
    }

    fn on_port(port: u16) -> Self {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            .ok()
            .and_then(|socket| {
                socket.set_nonblocking(true).ok()?;
                let _ = socket.set_broadcast(true);
                Some(socket)
            });
        Self {
            socket,
            port,
            next_query: Instant::now(),
            worlds: Vec::new(),
            seen: BTreeMap::new(),
        }
    }

    /// Polls the socket, sends a discovery query when due and returns whether the list changed.
    pub fn poll(&mut self, now: Instant) -> bool {
        let mut changed = false;
        let before = self.worlds.len();
        self.worlds.retain(|world| {
            self.seen
                .get(&world.addr)
                .is_some_and(|seen| now.saturating_duration_since(*seen) < ENTRY_TTL)
        });
        if self.worlds.len() != before {
            changed = true;
        }
        if now >= self.next_query {
            self.next_query = now + QUERY_INTERVAL;
            if let Some(socket) = &self.socket {
                let broadcast = SocketAddr::from(([255, 255, 255, 255], self.port));
                let loopback = SocketAddr::from(([127, 0, 0, 1], self.port));
                let _ = socket.send_to(DISCOVERY_QUERY, broadcast);
                let _ = socket.send_to(DISCOVERY_QUERY, loopback);
            }
        }
        if let Some(socket) = &self.socket {
            let mut buffer = [0; 2048];
            while let Ok((length, source)) = socket.recv_from(&mut buffer) {
                let Some(announcement) = parse_announcement(&buffer[..length]) else {
                    continue;
                };
                let addr = SocketAddr::new(source.ip(), announcement.port);
                let max_players = announcement.max_players.clamp(2, MAX_PLAYERS as u32);
                let players = announcement.players.clamp(1, max_players);
                let world = DiscoveredWorld {
                    addr,
                    settings: WorldSettings {
                        name: announcement.name,
                        terrain: announcement.terrain,
                        mode: announcement.mode,
                        multiplayer: true,
                    },
                    players,
                    max_players,
                };
                self.seen.insert(addr, now);
                if let Some(existing) = self.worlds.iter_mut().find(|entry| entry.addr == addr) {
                    if *existing != world {
                        *existing = world;
                        changed = true;
                    }
                } else {
                    self.worlds.push(world);
                    changed = true;
                }
            }
        }
        if changed {
            self.worlds.sort_by(|a, b| {
                a.settings
                    .name
                    .cmp(&b.settings.name)
                    .then(a.addr.cmp(&b.addr))
            });
        }
        changed
    }

    pub fn worlds(&self) -> Vec<DiscoveredWorld> {
        self.worlds.clone()
    }
}

fn parse_announcement(data: &[u8]) -> Option<Announcement> {
    let json = data.strip_prefix(DISCOVERY_REPLY)?;
    let announcement: Announcement = serde_json::from_slice(json).ok()?;
    if announcement.version != PROTOCOL_VERSION
        || announcement.port == 0
        || clean_name(&announcement.name).is_none()
    {
        return None;
    }
    Some(announcement)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{thread, time::Duration};

    fn settings(name: &str) -> WorldSettings {
        WorldSettings {
            name: name.into(),
            terrain: Terrain::Flat,
            mode: GameMode::Survival,
            multiplayer: true,
        }
    }

    fn host_info(name: &str) -> PlayerInfo {
        PlayerInfo {
            id: 0,
            name: name.into(),
            appearance: Appearance::default(),
        }
    }

    fn localhost(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    fn pump<T: FnMut() -> bool>(mut ready: T) {
        for _ in 0..400 {
            if ready() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("network condition did not happen in time");
    }

    #[test]
    fn host_and_client_exchange_welcome_players_edits_and_chat() {
        let mut host = Session::host_on(
            settings("Сетевой мир"),
            host_info("Хозяин"),
            vec![([2, 3, 4], Block::Stone)],
            None,
        )
        .unwrap();
        let port = host.host_status().unwrap().0.port();
        let initial = PlayerState {
            feet: [10.0, 13.0, 20.0],
            yaw: 0.5,
            pitch: -0.1,
            held: Some(Item::Rifle),
            ..PlayerState::default()
        };
        let mut client =
            Session::join(localhost(port), "Гость", Appearance::default(), &initial).unwrap();

        let mut now = Instant::now();
        let mut host_events = Vec::new();
        let mut client_events = Vec::new();
        pump(|| {
            now = Instant::now();
            host_events.extend(host.poll(now, Some(&initial)));
            client_events.extend(client.poll(now, None));
            client_events
                .iter()
                .any(|e| matches!(e, NetEvent::Welcome { .. }))
                && host_events
                    .iter()
                    .any(|e| matches!(e, NetEvent::PlayerJoined(_)))
        });
        let welcome = client_events
            .iter()
            .find_map(|e| match e {
                NetEvent::Welcome {
                    you,
                    settings,
                    players,
                    edits,
                    drops,
                } => Some((
                    *you,
                    settings.clone(),
                    players.clone(),
                    edits.clone(),
                    drops.clone(),
                )),
                _ => None,
            })
            .unwrap();
        assert_eq!(welcome.0, 1);
        assert_eq!(welcome.1.name, "Сетевой мир");
        assert_eq!(welcome.3, vec![([2, 3, 4], Block::Stone)]);
        assert!(welcome.4.is_empty());
        assert_eq!(welcome.2.len(), 1);
        assert_eq!(welcome.2[0].info.name, "Хозяин");

        // The host relays a client edit to the host UI and stores it for late joiners.
        client.send_block_edit([5, 6, 7], Block::Wood);
        let mut host_edit = None;
        pump(|| {
            now = Instant::now();
            for event in host.poll(now, Some(&initial)) {
                if let NetEvent::BlockEdit { cell, block } = event {
                    host_edit = Some((cell, block));
                }
            }
            host_edit.is_some()
        });
        assert_eq!(host_edit, Some(([5, 6, 7], Block::Wood)));

        // A host edit and chat reach the client, and client chat reaches the host.
        host.send_block_edit([8, 2, 9], Block::Air);
        host.send_chat("Привет из хоста");
        client.send_chat("Привет от клиента");
        let mut client_edit = None;
        let mut client_chat = None;
        let mut host_chat = None;
        pump(|| {
            now = Instant::now();
            for event in host.poll(now, Some(&initial)) {
                if let NetEvent::Chat { from, text } = event {
                    host_chat = Some((from, text));
                }
            }
            for event in client.poll(now, None) {
                match event {
                    NetEvent::BlockEdit { cell, block } => client_edit = Some((cell, block)),
                    NetEvent::Chat { from, text } => client_chat = Some((from, text)),
                    _ => {}
                }
            }
            client_edit.is_some() && client_chat.is_some() && host_chat.is_some()
        });
        assert_eq!(client_edit, Some(([8, 2, 9], Block::Air)));
        assert_eq!(
            client_chat,
            Some(("Хозяин".into(), "Привет из хоста".into()))
        );
        assert_eq!(
            host_chat,
            Some(("Гость".into(), "Привет от клиента".into()))
        );

        // Dropped items spawn and disappear for the other side.
        let client_drop = DropState {
            id: (1 << 32) | 7,
            position: [32.5, 13.0, 40.5],
            velocity: [0.0, 1.0, 0.0],
            stack: crate::inventory::Stack {
                item: Item::Rifle,
                count: 1,
            },
            age: 0.0,
        };
        client.send_drop(client_drop.clone());
        let mut host_drop = None;
        pump(|| {
            now = Instant::now();
            for event in host.poll(now, Some(&initial)) {
                if let NetEvent::DropSpawned(drop) = event {
                    host_drop = Some(drop);
                }
            }
            host_drop.is_some()
        });
        assert_eq!(host_drop.unwrap().id, client_drop.id);

        let host_drop = DropState {
            id: 3,
            position: [30.5, 13.0, 38.5],
            velocity: [0.0, 0.0, 0.0],
            stack: crate::inventory::Stack {
                item: Item::Block(Block::Stone),
                count: 2,
            },
            age: 0.5,
        };
        host.send_drop(host_drop.clone());
        let mut remote_drop = None;
        pump(|| {
            now = Instant::now();
            host.poll(now, Some(&initial));
            for event in client.poll(now, None) {
                if let NetEvent::DropSpawned(drop) = event {
                    remote_drop = Some(drop);
                }
            }
            remote_drop.is_some()
        });
        assert_eq!(remote_drop.unwrap().id, host_drop.id);

        client.send_take(client_drop.id);
        let mut taken = None;
        pump(|| {
            now = Instant::now();
            for event in host.poll(now, Some(&initial)) {
                if let NetEvent::DropTaken(id) = event {
                    taken = Some(id);
                }
            }
            taken.is_some()
        });
        assert_eq!(taken, Some(client_drop.id));

        // A late joiner receives the remaining drops in its world snapshot.
        let mut late =
            Session::join(localhost(port), "Поздний", Appearance::default(), &initial).unwrap();
        let mut late_drops = None;
        pump(|| {
            now = Instant::now();
            host.poll(now, Some(&initial));
            for event in late.poll(now, None) {
                if let NetEvent::Welcome { drops, .. } = event {
                    late_drops = Some(drops);
                }
            }
            late_drops.is_some()
        });
        let late_drops = late_drops.unwrap();
        assert_eq!(late_drops.len(), 1);
        assert_eq!(late_drops[0].id, host_drop.id);

        // Player states flow in both directions.
        let moved = PlayerState {
            feet: [11.5, 13.0, 21.0],
            ..initial.clone()
        };
        client.send_state(&moved, now + STATE_INTERVAL * 2);
        let mut host_state = None;
        pump(|| {
            now = Instant::now();
            host_events.extend(host.poll(now, Some(&initial)));
            if let Some(state) = host_events.iter().rev().find_map(|event| match event {
                NetEvent::PlayerState(state) if state.id == 1 => Some(state.clone()),
                _ => None,
            }) {
                host_state = Some(state);
            }
            host_state.is_some()
        });
        assert_eq!(host_state.unwrap().feet, [11.5, 13.0, 21.0]);

        let mut remote_state = None;
        pump(|| {
            now = Instant::now();
            host_events.extend(host.poll(now, Some(&initial)));
            for event in client.poll(now, None) {
                if let NetEvent::PlayerState(state) = event
                    && state.id == 0
                {
                    remote_state = Some(state);
                }
            }
            remote_state.is_some()
        });
        assert_eq!(remote_state.unwrap().feet, [10.0, 13.0, 20.0]);

        // Disconnecting removes the player on the host.
        drop(client);
        let mut left = None;
        pump(|| {
            now = Instant::now();
            for event in host.poll(now, Some(&initial)) {
                if let NetEvent::PlayerLeft(id) = event {
                    left = Some(id);
                }
            }
            left.is_some()
        });
        assert_eq!(left, Some(1));
    }

    #[test]
    fn discovery_lists_a_running_multiplayer_world() {
        let probe = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let mut host = Session::host_on(
            settings("Видимый мир"),
            host_info("Хозяин"),
            Vec::new(),
            Some(port),
        )
        .unwrap();
        assert!(host.host_status().unwrap().1);
        let mut discovery = Discovery::on_port(port);
        let mut found = None;
        for _ in 0..400 {
            host.poll(Instant::now(), Some(&PlayerState::default()));
            discovery.poll(Instant::now());
            found = discovery
                .worlds()
                .into_iter()
                .find(|world| world.settings.name == "Видимый мир");
            if found.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let found = found.expect("world was not discovered");
        assert_eq!(found.settings.terrain, Terrain::Flat);
        assert!(found.settings.multiplayer);
        assert_eq!(found.players, 1);
        assert_ne!(found.addr.port(), 0);
    }

    #[test]
    fn invalid_cells_and_names_are_rejected() {
        assert!(!valid_cell([-1, 0, 0]));
        assert!(!valid_cell([WORLD_SIZE.x, 0, 0]));
        assert!(valid_cell([0, 0, 0]));
        assert!(clean_name("  ").is_none());
        assert!(clean_name(&"я".repeat(NAME_LIMIT + 1)).is_none());
        assert_eq!(clean_chat("  привет\u{0007}  ").as_deref(), Some("привет"));
        let mut state = PlayerState {
            feet: [f32::NAN, 0.0, 0.0],
            ..PlayerState::default()
        };
        assert!(sanitize_state(state.clone()).is_none());
        state.feet = [1.0, 2.0, 3.0];
        state.pitch = 9.0;
        assert_eq!(sanitize_state(state).unwrap().pitch, 1.56);

        let mut drop = DropState {
            id: 1,
            position: [1.0, 2.0, 3.0],
            velocity: [0.0, 0.0, 0.0],
            stack: Stack {
                item: Item::Block(Block::Dirt),
                count: 3,
            },
            age: 0.0,
        };
        assert!(sanitize_drop(drop.clone()).is_some());
        drop.position[0] = f32::NAN;
        assert!(sanitize_drop(drop.clone()).is_none());
        drop.position[0] = 1.0;
        drop.stack.count = 0;
        assert!(sanitize_drop(drop.clone()).is_none());
        drop.stack.count = 1;
        drop.stack.item = Item::Block(Block::Air);
        assert!(sanitize_drop(drop.clone()).is_none());
        drop.stack.item = Item::Block(Block::Dirt);
        drop.position[0] = WORLD_SIZE.x as f32 + 64.0;
        assert!(sanitize_drop(drop).is_none());
    }
}
