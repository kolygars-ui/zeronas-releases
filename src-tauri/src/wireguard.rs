use crate::error::{AppError, AppResult};
use crate::state::AppState;
use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::{Bytes, BytesMut};
use onetun::config::{
    Config, PortForwardConfig, PortProtocol, PublicKey, StaticSecret,
};
use onetun::events::{Bus, Event};
use onetun::tunnel::tcp::TcpPortPool;
use onetun::virtual_device::VirtualIpDevice;
use onetun::virtual_iface::{VirtualInterfacePoll, VirtualPort};
use onetun::wg::WireGuardTunnel;
use serde::Serialize;
use smoltcp::iface::{Config as IfaceConfig, Interface, PollResult, SocketHandle, SocketSet};
use smoltcp::socket::tcp;
use smoltcp::time::Instant as SmolInstant;
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, IpVersion};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, State};
use tokio::io::AsyncWriteExt;
use tokio::task::JoinHandle;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WireGuardStatus {
    pub configured: bool,
    pub connected: bool,
    pub config_path: String,
    pub message: String,
}

struct Running {
    key: String,
    handles: Vec<JoinHandle<()>>,
    bus: Bus,
    tcp_pool: TcpPortPool,
    forwards: HashMap<(String, u16), u16>,
}

#[derive(Clone)]
pub struct WireGuardNode {
    running: Arc<tokio::sync::Mutex<Option<Running>>>,
}

impl WireGuardNode {
    pub fn new() -> Self {
        Self {
            running: Arc::new(tokio::sync::Mutex::new(None)),
        }
    }

    pub async fn status(&self, state: &AppState) -> WireGuardStatus {
        let cfg = state.config();
        let configured = !cfg.wireguard_config_path.trim().is_empty()
            && Path::new(cfg.wireguard_config_path.trim()).is_file();
        let running = self.running.lock().await.is_some();
        WireGuardStatus {
            configured,
            connected: running,
            config_path: cfg.wireguard_config_path,
            message: if !configured {
                "Выберите конфигурацию WireGuard (.conf)".to_string()
            } else if running {
                "Встроенный WireGuard-туннель активен".to_string()
            } else {
                "WireGuard-туннель отключён".to_string()
            },
        }
    }

    /// Starts the userspace tunnel if needed and returns a local loopback port
    /// forwarded to `host:port` through it. Additional FTPS data ports reuse the
    /// same tunnel and receive their own loopback forward.
    pub async fn ensure(&self, state: &AppState, host: &str, port: u16) -> AppResult<u16> {
        let cfg = state.config();
        if !cfg.wireguard_enabled {
            return Err(AppError::msg("WireGuard отключён"));
        }
        let config_path = cfg.wireguard_config_path.trim().to_string();
        if config_path.is_empty() {
            return Err(AppError::msg("WireGuard-конфигурация не выбрана"));
        }
        let key = config_path.clone();
        let mut guard = self.running.lock().await;
        let needs_start = guard
            .as_ref()
            .map(|running| running.key != key)
            .unwrap_or(true);
        if needs_start {
            if let Some(running) = guard.take() {
                stop_running(&running);
            }
            let path = PathBuf::from(&config_path);
            let config = tokio::task::spawn_blocking(move || parse_config(&path))
                .await
                .map_err(|error| AppError::msg(error.to_string()))??;
            let running = start_running(key, config).await?;
            *guard = Some(running);
        }
        let running = guard
            .as_mut()
            .ok_or_else(|| AppError::msg("WireGuard-туннель не запущен"))?;
        add_forward(running, host, port).await
    }

    /// Creates (or reuses) a forward inside an already running tunnel.
    pub async fn forward(&self, host: &str, port: u16) -> AppResult<u16> {
        let mut guard = self.running.lock().await;
        let running = guard
            .as_mut()
            .ok_or_else(|| AppError::msg("WireGuard-туннель не запущен"))?;
        add_forward(running, host, port).await
    }

    pub async fn stop(&self) {
        let mut running = self.running.lock().await;
        if let Some(current) = running.as_ref() {
            stop_running(current);
        }
        *running = None;
    }
}

fn stop_running(running: &Running) {
    for handle in &running.handles {
        handle.abort();
    }
}

async fn add_forward(running: &mut Running, host: &str, port: u16) -> AppResult<u16> {
    let host = host.trim().to_string();
    let key = (host.to_ascii_lowercase(), port);
    if let Some(local_port) = running.forwards.get(&key) {
        return Ok(*local_port);
    }
    let destination = resolve_ipv4(&host, port).await?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let local_addr = listener.local_addr()?;
    let local_port = local_addr.port();
    let port_forward = PortForwardConfig {
        source: local_addr,
        destination,
        protocol: PortProtocol::Tcp,
        remote: false,
    };
    let tcp_pool = running.tcp_pool.clone();
    let bus = running.bus.clone();
    let handle = tokio::spawn(async move {
        run_local_listener(listener, port_forward, tcp_pool, bus).await;
    });
    running.handles.push(handle);
    running.forwards.insert(key, local_port);
    log::info!("WireGuard forward 127.0.0.1:{local_port} -> {destination}");
    Ok(local_port)
}

async fn resolve_ipv4(host: &str, port: u16) -> AppResult<SocketAddr> {
    let host_name = host.to_string();
    let lookup_host = host_name.clone();
    let lookup = tokio::task::spawn_blocking(move || {
        (lookup_host.as_str(), port)
            .to_socket_addrs()
            .map(|addresses| addresses.collect::<Vec<_>>())
    })
    .await
    .map_err(|error| AppError::msg(format!("WireGuard: {error}")))?
    .map_err(|error| AppError::msg(format!("WireGuard host {host_name}:{port}: {error}")))?;
    lookup
        .into_iter()
        .find(|address| address.is_ipv4())
        .ok_or_else(|| {
            AppError::msg(format!("WireGuard host {host_name}:{port}: нет IPv4-адреса"))
        })
}

async fn start_running(key: String, config: Config) -> AppResult<Running> {
    let bus = Bus::default();
    let wg = Arc::new(
        WireGuardTunnel::new(&config, bus.clone())
            .await
            .map_err(|error| AppError::msg(format!("WireGuard: {error}")))?,
    );
    let mut handles = Vec::new();
    {
        let wg = wg.clone();
        handles.push(tokio::spawn(async move { wg.routine_task().await }));
    }
    {
        let wg = wg.clone();
        handles.push(tokio::spawn(async move { wg.consume_task().await }));
    }
    {
        let wg = wg.clone();
        handles.push(tokio::spawn(async move { wg.produce_task().await }));
    }
    let source_peer_ip = config.source_peer_ip;
    let device =
        VirtualIpDevice::new(PortProtocol::Tcp, bus.clone(), config.max_transmission_unit);
    let iface = DynamicTcpVirtualInterface::new(bus.clone(), source_peer_ip);
    handles.push(tokio::spawn(async move {
        if let Err(error) = iface.poll_loop(device).await {
            log::warn!("WireGuard virtual interface stopped: {error}");
        }
    }));
    Ok(Running {
        key,
        handles,
        bus,
        tcp_pool: TcpPortPool::new(),
        forwards: HashMap::new(),
    })
}

async fn run_local_listener(
    listener: tokio::net::TcpListener,
    port_forward: PortForwardConfig,
    tcp_pool: TcpPortPool,
    bus: Bus,
) {
    loop {
        let (socket, peer_addr) = match listener.accept().await {
            Ok(value) => value,
            Err(error) => {
                log::warn!("WireGuard forward accept failed: {error}");
                break;
            }
        };
        let tcp_pool = tcp_pool.clone();
        let bus = bus.clone();
        let port_forward = port_forward.clone();
        tokio::spawn(async move {
            let virtual_port = match tcp_pool.next().await {
                Ok(port) => port,
                Err(error) => {
                    log::warn!("WireGuard virtual port pool exhausted: {error}");
                    return;
                }
            };
            if let Err(error) =
                handle_local_connection(socket, virtual_port, port_forward, bus).await
            {
                log::debug!("WireGuard local connection {peer_addr} ended: {error:?}");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            tcp_pool.release(virtual_port).await;
        });
    }
}

async fn handle_local_connection(
    mut socket: tokio::net::TcpStream,
    virtual_port: VirtualPort,
    port_forward: PortForwardConfig,
    bus: Bus,
) -> anyhow::Result<()> {
    let mut endpoint = bus.new_endpoint();
    endpoint.send(Event::ClientConnectionInitiated(
        port_forward.clone(),
        virtual_port,
    ));
    let mut buffer = BytesMut::with_capacity(65_536);
    loop {
        tokio::select! {
            readable = socket.readable() => {
                if readable.is_err() {
                    break;
                }
                match socket.try_read_buf(&mut buffer) {
                    Ok(size) if size > 0 => {
                        let data = Vec::from(&buffer[..size]);
                        endpoint.send(Event::LocalData(port_forward.clone(), virtual_port, data.into()));
                        buffer.clear();
                    }
                    Ok(_) => break,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => continue,
                    Err(_) => break,
                }
            }
            event = endpoint.recv() => {
                match event {
                    Event::ClientConnectionDropped(port) if port == virtual_port => break,
                    Event::RemoteData(port, data) if port == virtual_port => {
                        if socket.writable().await.is_err() {
                            break;
                        }
                        if socket.write_all(&data).await.is_err() {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    endpoint.send(Event::ClientConnectionDropped(virtual_port));
    Ok(())
}

fn parse_config(path: &Path) -> AppResult<Config> {
    let text = std::fs::read_to_string(path)?;
    let mut private_key = None;
    let mut address = None;
    let mut peer_public_key = None;
    let mut preshared_key = None;
    let mut endpoint = None;
    let mut keepalive = None;
    let mut mtu = 1420usize;
    let mut section = "";
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        match (section, name.as_str()) {
            ("[Interface]", "privatekey") => private_key = Some(decode_key(value)?),
            ("[Interface]", "address") => {
                address = value
                    .split(',')
                    .next()
                    .and_then(|value| value.split('/').next())
                    .and_then(|value| value.parse::<IpAddr>().ok());
            }
            ("[Interface]", "mtu") => {
                if let Ok(value) = value.parse::<usize>() {
                    mtu = value.clamp(576, 9216);
                }
            }
            ("[Peer]", "publickey") => peer_public_key = Some(decode_key(value)?),
            ("[Peer]", "presharedkey") => preshared_key = Some(decode_key(value)?),
            ("[Peer]", "endpoint") => endpoint = Some(value.to_string()),
            ("[Peer]", "persistentkeepalive") => {
                keepalive = value.parse::<u16>().ok().filter(|value| *value > 0)
            }
            _ => {}
        }
    }
    let private_key = private_key.ok_or_else(|| AppError::msg("WireGuard: нет PrivateKey"))?;
    let peer_public_key =
        peer_public_key.ok_or_else(|| AppError::msg("WireGuard: нет PublicKey"))?;
    let source_ip = address.ok_or_else(|| AppError::msg("WireGuard: нет Address"))?;
    let endpoint_addr = endpoint
        .ok_or_else(|| AppError::msg("WireGuard: нет Endpoint"))?
        .to_socket_addrs()
        .map_err(|error| AppError::msg(format!("WireGuard Endpoint: {error}")))?
        .next()
        .ok_or_else(|| AppError::msg("WireGuard: Endpoint не разрешён"))?;
    let bind = if endpoint_addr.is_ipv4() {
        SocketAddr::from(([0, 0, 0, 0], 0))
    } else {
        SocketAddr::from(([0u16; 8], 0))
    };
    Ok(Config {
        port_forwards: Vec::new(),
        remote_port_forwards: Vec::new(),
        private_key: Arc::new(StaticSecret::from(private_key)),
        endpoint_public_key: Arc::new(PublicKey::from(peer_public_key)),
        preshared_key,
        endpoint_addr,
        endpoint_bind_addr: bind,
        source_peer_ip: source_ip,
        keepalive_seconds: keepalive,
        max_transmission_unit: mtu,
        log: "warn".to_string(),
        warnings: Vec::new(),
        pcap_file: None,
    })
}

fn decode_key(value: &str) -> AppResult<[u8; 32]> {
    let bytes = STANDARD
        .decode(value.trim())
        .map_err(|error| AppError::msg(format!("WireGuard key: {error}")))?;
    bytes
        .try_into()
        .map_err(|_| AppError::msg("WireGuard: ключ должен быть 32 байта"))
}

/// Dynamic variant of onetun's TCP virtual interface. Port forwards are added
/// when the first loopback connection to a destination is opened, which is
/// required for FTP passive data ports that are only known after PASV/EPSV.
struct DynamicTcpVirtualInterface {
    source_peer_ip: IpAddr,
    bus: Bus,
    sockets: SocketSet<'static>,
}

impl DynamicTcpVirtualInterface {
    fn new(bus: Bus, source_peer_ip: IpAddr) -> Self {
        Self {
            source_peer_ip,
            bus,
            sockets: SocketSet::new([]),
        }
    }

    fn new_server_socket(port_forward: &PortForwardConfig) -> anyhow::Result<tcp::Socket<'static>> {
        static mut TCP_SERVER_RX_DATA: [u8; 0] = [];
        static mut TCP_SERVER_TX_DATA: [u8; 0] = [];
        let tcp_rx_buffer = tcp::SocketBuffer::new(unsafe { &mut TCP_SERVER_RX_DATA[..] });
        let tcp_tx_buffer = tcp::SocketBuffer::new(unsafe { &mut TCP_SERVER_TX_DATA[..] });
        let mut socket = tcp::Socket::new(tcp_rx_buffer, tcp_tx_buffer);
        socket
            .listen((
                IpAddress::from(port_forward.destination.ip()),
                port_forward.destination.port(),
            ))
            .map_err(|error| anyhow::anyhow!("virtual server socket failed to listen: {error}"))?;
        Ok(socket)
    }

    fn new_client_socket() -> anyhow::Result<tcp::Socket<'static>> {
        let rx_data = vec![0u8; 65_536];
        let tx_data = vec![0u8; 65_536];
        let tcp_rx_buffer = tcp::SocketBuffer::new(rx_data);
        let tcp_tx_buffer = tcp::SocketBuffer::new(tx_data);
        Ok(tcp::Socket::new(tcp_rx_buffer, tcp_tx_buffer))
    }
}

#[async_trait::async_trait]
impl VirtualInterfacePoll for DynamicTcpVirtualInterface {
    async fn poll_loop(mut self, mut device: VirtualIpDevice) -> anyhow::Result<()> {
        let config = IfaceConfig::new(HardwareAddress::Ip);
        let mut iface = Interface::new(config, &mut device, SmolInstant::now());
        let source_addr = IpAddress::from(self.source_peer_ip);
        iface.update_ip_addrs(|ip_addrs| {
            let _ = ip_addrs.push(IpCidr::new(source_addr, addr_length(&source_addr)));
        });

        let mut known_destinations: HashSet<(IpAddress, u16)> = HashSet::new();
        let mut known_ips: HashSet<IpAddress> = HashSet::new();
        let mut next_poll: Option<tokio::time::Instant> = None;
        let mut endpoint = self.bus.new_endpoint();
        let mut port_client_handle_map: HashMap<VirtualPort, SocketHandle> = HashMap::new();
        let mut send_queue: HashMap<VirtualPort, VecDeque<Bytes>> = HashMap::new();

        loop {
            tokio::select! {
                _ = match (next_poll, port_client_handle_map.len()) {
                    (None, 0) => tokio::time::sleep(Duration::MAX),
                    (None, _) => tokio::time::sleep(Duration::ZERO),
                    (Some(until), _) => tokio::time::sleep_until(until),
                } => {
                    let loop_start = SmolInstant::now();
                    port_client_handle_map.retain(|virtual_port, client_handle| {
                        let client_socket = self.sockets.get_mut::<tcp::Socket>(*client_handle);
                        if client_socket.state() == tcp::State::Closed {
                            endpoint.send(Event::ClientConnectionDropped(*virtual_port));
                            send_queue.remove(virtual_port);
                            self.sockets.remove(*client_handle);
                            false
                        } else {
                            true
                        }
                    });

                    if iface.poll(loop_start, &mut device, &mut self.sockets) == PollResult::SocketStateChanged {
                        log::trace!("WireGuard TCP virtual interface processed packets");
                    }

                    for (virtual_port, client_handle) in port_client_handle_map.iter() {
                        let client_socket = self.sockets.get_mut::<tcp::Socket>(*client_handle);
                        if client_socket.can_send() {
                            if let Some(queue) = send_queue.get_mut(virtual_port) {
                                let to_transfer = queue.pop_front();
                                if let Some(data) = to_transfer.as_deref() {
                                    let total = data.len();
                                    match client_socket.send_slice(data) {
                                        Ok(sent) => {
                                            if sent < total {
                                                queue.push_front(Vec::from(&data[sent..total]).into());
                                            }
                                        }
                                        Err(error) => {
                                            log::debug!("WireGuard virtual socket send failed: {error:?}");
                                        }
                                    }
                                } else if client_socket.state() == tcp::State::CloseWait {
                                    client_socket.close();
                                }
                            }
                        }
                        if client_socket.can_recv() {
                            match client_socket.recv(|buffer| (buffer.len(), Bytes::from(buffer.to_vec()))) {
                                Ok(data) => {
                                    if !data.is_empty() {
                                        endpoint.send(Event::RemoteData(*virtual_port, data));
                                    }
                                }
                                Err(error) => {
                                    log::debug!("WireGuard virtual socket recv failed: {error:?}");
                                }
                            }
                        }
                    }

                    next_poll = match iface.poll_delay(loop_start, &self.sockets) {
                        Some(smoltcp::time::Duration::ZERO) => None,
                        Some(delay) => Some(tokio::time::Instant::now() + Duration::from_millis(delay.total_millis())),
                        None => None,
                    };
                }
                event = endpoint.recv() => {
                    match event {
                        Event::ClientConnectionInitiated(port_forward, virtual_port) => {
                            let destination = (
                                IpAddress::from(port_forward.destination.ip()),
                                port_forward.destination.port(),
                            );
                            if known_destinations.insert(destination) {
                                let server_socket = DynamicTcpVirtualInterface::new_server_socket(&port_forward)?;
                                self.sockets.add(server_socket);
                            }
                            if known_ips.insert(destination.0) {
                                iface.update_ip_addrs(|ip_addrs| {
                                    let _ = ip_addrs.push(IpCidr::new(
                                        destination.0,
                                        addr_length(&destination.0),
                                    ));
                                });
                            }
                            let client_socket = DynamicTcpVirtualInterface::new_client_socket()?;
                            let client_handle = self.sockets.add(client_socket);
                            port_client_handle_map.insert(virtual_port, client_handle);
                            send_queue.insert(virtual_port, VecDeque::new());
                            let client_socket = self.sockets.get_mut::<tcp::Socket>(client_handle);
                            let context = iface.context();
                            client_socket
                                .connect(
                                    context,
                                    destination,
                                    (source_addr, virtual_port.num()),
                                )
                                .map_err(|error| anyhow::anyhow!("virtual client socket connect failed: {error}"))?;
                            next_poll = None;
                        }
                        Event::ClientConnectionDropped(virtual_port) => {
                            if let Some(client_handle) = port_client_handle_map.get(&virtual_port) {
                                let client_socket = self.sockets.get_mut::<tcp::Socket>(*client_handle);
                                client_socket.close();
                                next_poll = None;
                            }
                        }
                        Event::LocalData(_, virtual_port, data) if send_queue.contains_key(&virtual_port) => {
                            if let Some(queue) = send_queue.get_mut(&virtual_port) {
                                queue.push_back(data);
                                next_poll = None;
                            }
                        }
                        Event::VirtualDeviceFed(PortProtocol::Tcp) => {
                            next_poll = None;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

const fn addr_length(addr: &IpAddress) -> u8 {
    match addr.version() {
        IpVersion::Ipv4 => 32,
        IpVersion::Ipv6 => 128,
    }
}

#[tauri::command]
pub async fn wireguard_status(
    _app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<WireGuardStatus> {
    Ok(state.inner.wireguard.status(&state).await)
}

#[derive(serde::Deserialize)]
struct PickedFile {
    path: String,
}

#[derive(serde::Deserialize)]
struct PickedFiles {
    #[serde(default)]
    files: Vec<PickedFile>,
}

#[tauri::command]
pub async fn wireguard_pick_config(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<Option<String>> {
    let source = if cfg!(target_os = "android") {
        let response: PickedFiles =
            crate::android_bridge::call(&app, "pickFiles", serde_json::json!({}))
                .await?;
        response.files.into_iter().next().map(|file| file.path)
    } else {
        use tauri_plugin_dialog::DialogExt;
        let app_for_dialog = app.clone();
        let picked = tokio::task::spawn_blocking(move || {
            app_for_dialog
                .dialog()
                .file()
                .add_filter("WireGuard", &["conf"])
                .blocking_pick_file()
        })
        .await
        .map_err(|error| AppError::msg(error.to_string()))?;
        picked
            .and_then(|file| file.into_path().ok())
            .map(|path| path.to_string_lossy().to_string())
    };
    let Some(source) = source else {
        return Ok(None);
    };
    let target = state.data_dir()?.join("wireguard").join("zeronas.conf");
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(source, &target)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600));
    }
    state.inner.wireguard.stop().await;
    let mut cfg = state.config();
    cfg.wireguard_config_path = target.to_string_lossy().to_string();
    cfg.wireguard_enabled = false;
    state.set_config(cfg)?;
    Ok(Some(target.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn wireguard_connect(
    _app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<String> {
    let mut cfg = state.config();
    if cfg.wireguard_config_path.trim().is_empty() {
        return Err(AppError::msg("Сначала выберите конфигурацию WireGuard (.conf)"));
    }
    cfg.wireguard_enabled = true;
    cfg.connection_mode = "wireguard".to_string();
    state.set_config(cfg.clone())?;
    let host = cfg.ftps.normalized_host();
    let port = if cfg.ftps.port == 0 { 21 } else { cfg.ftps.port };
    let port = state
        .inner
        .wireguard
        .ensure(&state, &host, port)
        .await?;
    Ok(format!("Встроенный WireGuard-туннель запущен (127.0.0.1:{port})"))
}

#[tauri::command]
pub async fn wireguard_disconnect(state: State<'_, AppState>) -> AppResult<String> {
    state.inner.wireguard.stop().await;
    let mut cfg = state.config();
    cfg.wireguard_enabled = false;
    state.set_config(cfg)?;
    Ok("WireGuard-туннель остановлен".to_string())
}

#[tauri::command]
pub fn wireguard_open_help() -> AppResult<()> {
    #[cfg(not(target_os = "android"))]
    {
        return open::that("https://www.wireguard.com/install/")
            .map_err(|error| AppError::msg(error.to_string()));
    }
    #[cfg(target_os = "android")]
    {
        Ok(())
    }
}
