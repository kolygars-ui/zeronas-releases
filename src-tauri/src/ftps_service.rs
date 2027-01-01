use crate::config::{CertificateInfo, FtpsConfig};
use crate::error::{AppError, AppResult};
use crate::tunnel::{connect_tcp, DialerRef};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, UNIX_EPOCH};
use suppaftp::list::{File as FtpListFile, ListParser};
use suppaftp::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use suppaftp::rustls::crypto::{
    verify_tls12_signature, verify_tls13_signature, CryptoProvider,
};
use suppaftp::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use suppaftp::rustls::client::Resumption;
use suppaftp::rustls::{
    ClientConfig, DigitallySignedStruct, Error as TlsError, SignatureScheme,
};
use suppaftp::tokio::{AsyncRustlsConnector, AsyncRustlsFtpStream};
use suppaftp::types::FileType;
use suppaftp::{FtpError, Mode, Status};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};

const MAX_IDLE_SESSIONS: usize = 4;
const MAX_SESSIONS: usize = 4;
const SESSION_IDLE_PING_AFTER: Duration = Duration::from_secs(5);
const UPLOAD_CHUNK: usize = 256 * 1024;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_share: bool,
    pub size: u64,
    pub modified: i64,
    pub extension: String,
}

#[derive(Clone, Debug)]
pub struct RemoteStat {
    pub size: u64,
    pub modified: i64,
}

#[derive(Clone, Copy, Debug)]
struct Negotiated {
    explicit: bool,
    port: u16,
}

struct Cached {
    key: String,
    client: FtpClient,
}

pub struct FtpsService {
    cached: Mutex<Option<Cached>>,
    stable: AtomicBool,
    trusted: RwLock<Vec<CertificateInfo>>,
}

impl FtpsService {
    pub fn new() -> Self {
        Self {
            cached: Mutex::new(None),
            stable: AtomicBool::new(true),
            trusted: RwLock::new(Vec::new()),
        }
    }

    pub fn set_stable(&self, stable: bool) {
        self.stable.store(stable, Ordering::Relaxed);
    }

    pub fn set_trusted_certificates(&self, certificates: Vec<CertificateInfo>) {
        if let Ok(mut guard) = self.trusted.write() {
            *guard = certificates;
        }
    }

    fn is_trusted(&self, info: &CertificateInfo) -> bool {
        self.trusted
            .read()
            .map(|items| {
                items
                    .iter()
                    .any(|item| item.matches(&info.host, &info.fingerprint))
            })
            .unwrap_or(false)
    }

    pub async fn reset(&self) {
        let cached = self.cached.lock().await.take();
        if let Some(cached) = cached {
            cached.client.close_all().await;
        }
    }

    pub async fn connect(&self, cfg: &FtpsConfig, password: &str) -> AppResult<FtpClient> {
        cfg.validate()?;
        let host = cfg.normalized_host();
        if host.is_empty() {
            return Err(AppError::msg("Укажите адрес NAS (host/IP)"));
        }
        if cfg.port == 0 {
            return Err(AppError::msg("Некорректный порт FTPS"));
        }
        let key = format!(
            "{}|{}|{}|{}|{}|{}",
            host,
            cfg.port,
            cfg.normalized_tls_mode(),
            cfg.auth_user(),
            password,
            cfg.dialer.route_key()
        );
        let mut guard = self.cached.lock().await;
        if let Some(cached) = guard.as_ref() {
            if cached.key == key {
                return Ok(cached.client.clone());
            }
        }
        let negotiated = self.negotiate(cfg, &host).await?;
        let client = FtpClient::new(
            cfg,
            &host,
            "",
            password,
            negotiated.endpoint,
            &negotiated.certificate.fingerprint,
        )?;
        let mut session = client.checkout().await?;
        let root_list = list_entries(&mut session.stream, "/", session.supports_mlsd).await;
        if let Err(error) = root_list {
            return Err(AppError::msg(format!(
                "FTPS: корневая папка сервера недоступна: {error}"
            )));
        }
        client.release(session).await;
        let client = client;
        *guard = Some(Cached {
            key,
            client: client.clone(),
        });
        Ok(client)
    }

    pub async fn test_connection(&self, cfg: &FtpsConfig, password: &str) -> AppResult<()> {
        tokio::time::timeout(
            Duration::from_secs(35),
            self.test_connection_inner(cfg, password),
        )
        .await
        .map_err(|_| {
            AppError::msg("FTPS: проверка соединения заняла больше 35 секунд. Проверьте адрес и порт.")
        })?
    }

    async fn test_connection_inner(&self, cfg: &FtpsConfig, password: &str) -> AppResult<()> {
        cfg.validate()?;
        let host = cfg.normalized_host();
        if host.is_empty() {
            return Err(AppError::msg("Укажите адрес NAS (host/IP)"));
        }
        let negotiated = self.negotiate(cfg, &host).await?;
        let client = FtpClient::new(
            cfg,
            &host,
            "",
            password,
            negotiated.endpoint,
            &negotiated.certificate.fingerprint,
        )?;
        let mut session = client.checkout().await?;
        if let Err(error) = list_entries(&mut session.stream, "/", session.supports_mlsd).await {
            return Err(AppError::msg(format!(
                "FTPS: корневая папка сервера недоступна: {error}"
            )));
        }
        let _ = tokio::time::timeout(Duration::from_secs(1), session.stream.quit()).await;
        Ok(())
    }

    pub async fn list_shares(&self, cfg: &FtpsConfig, password: &str) -> AppResult<Vec<FileEntry>> {
        cfg.validate()?;
        let host = cfg.normalized_host();
        if host.is_empty() {
            return Err(AppError::msg("Укажите адрес NAS (host/IP)"));
        }
        let negotiated = self.negotiate(cfg, &host).await?;
        let client = FtpClient::new(
            cfg,
            &host,
            "",
            password,
            negotiated.endpoint,
            &negotiated.certificate.fingerprint,
        )?;
        let mut entries = client.list_dir_abs("/").await?;
        entries.retain(|entry| entry.is_dir);
        for entry in &mut entries {
            entry.is_share = true;
            entry.path = entry.name.clone();
        }
        entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(entries)
    }

    async fn negotiate(&self, cfg: &FtpsConfig, host: &str) -> AppResult<NegotiatedCertificate> {
        let mode = cfg.normalized_tls_mode();
        let port = cfg.port;
        let implicit_port = if port == 21 { 990 } else { port };
        let candidates: Vec<Negotiated> = match mode {
            "explicit" => vec![Negotiated {
                explicit: true,
                port,
            }],
            "implicit" => vec![Negotiated {
                explicit: false,
                port,
            }],
            _ => {
                let explicit = Negotiated {
                    explicit: true,
                    port,
                };
                let implicit = Negotiated {
                    explicit: false,
                    port: implicit_port,
                };
                if port == 990 {
                    // Port 990 is the registered implicit FTPS port.
                    vec![implicit, explicit]
                } else {
                    vec![explicit, implicit]
                }
            }
        };
        let mut errors = Vec::new();
        for candidate in candidates {
            match probe_certificate(cfg, host, candidate).await {
                Ok(info) => {
                    if self.is_trusted(&info)
                        || probe_system_trusted(cfg, host, candidate).await
                    {
                        return Ok(NegotiatedCertificate {
                            endpoint: candidate,
                            certificate: info,
                        });
                    }
                    return Err(AppError::certificate(info));
                }
                Err(error) => errors.push(format!(
                    "{} {}:{port}: {error}",
                    if candidate.explicit {
                        "Explicit"
                    } else {
                        "Implicit"
                    },
                    host,
                    port = candidate.port
                )),
            }
        }
        Err(AppError::msg(format!(
            "Не удалось установить защищённое FTPS-соединение с {host}. Проверьте адрес, порт, режим TLS и доступность NAS. {}",
            errors.join("; ")
        )))
    }

    pub async fn list_dir(
        &self,
        client: &FtpClient,
        base: &str,
        relative: &str,
    ) -> AppResult<Vec<FileEntry>> {
        let rel = join_rel(base, relative);
        let abs = abs_from_share(client, &rel);
        let mut entries = client.list_dir_abs(&abs).await?;
        for entry in &mut entries {
            entry.path = join_rel(&rel, &entry.name);
        }
        Ok(entries)
    }

    pub async fn list_tree(
        &self,
        client: &FtpClient,
        base: &str,
        relative: &str,
    ) -> AppResult<HashMap<String, RemoteStat>> {
        let mut out = HashMap::new();
        let mut queue = VecDeque::new();
        let root = join_rel(base, relative);
        queue.push_back(root.clone());
        while let Some(dir) = queue.pop_front() {
            let entries = match self.list_dir(client, "", &dir).await {
                Ok(entries) => entries,
                Err(error) => {
                    if out.is_empty() && dir == root {
                        return Err(error);
                    }
                    continue;
                }
            };
            for entry in entries {
                if entry.is_dir {
                    queue.push_back(entry.path);
                } else {
                    out.insert(
                        entry.path,
                        RemoteStat {
                            size: entry.size,
                            modified: entry.modified,
                        },
                    );
                }
            }
        }
        Ok(out)
    }

    pub async fn read_range(
        &self,
        client: &FtpClient,
        base: &str,
        relative: &str,
        offset: u64,
        length: usize,
    ) -> AppResult<Vec<u8>> {
        let rel = join_rel(base, relative);
        let abs = abs_from_share(client, &rel);
        client.read_range_abs(&abs, offset, length).await
    }

    pub async fn file_len(
        &self,
        client: &FtpClient,
        base: &str,
        relative: &str,
    ) -> AppResult<u64> {
        let rel = join_rel(base, relative);
        let abs = abs_from_share(client, &rel);
        client.file_len_abs(&abs).await
    }

    pub async fn upload_file(
        &self,
        client: &FtpClient,
        remote_path: &str,
        local_path: &Path,
    ) -> AppResult<u64> {
        self.upload_file_with_time(client, remote_path, local_path, None)
            .await
    }

    pub async fn upload_file_with_progress(
        &self,
        client: &FtpClient,
        remote_path: &str,
        local_path: &Path,
        progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> AppResult<u64> {
        self.upload_file_with_time_progress(client, remote_path, local_path, None, progress)
            .await
    }

    pub async fn upload_file_with_time(
        &self,
        client: &FtpClient,
        remote_path: &str,
        local_path: &Path,
        modified: Option<i64>,
    ) -> AppResult<u64> {
        self.upload_file_with_time_progress(client, remote_path, local_path, modified, &|_, _| {})
            .await
    }

    async fn upload_file_with_time_progress(
        &self,
        client: &FtpClient,
        remote_path: &str,
        local_path: &Path,
        modified: Option<i64>,
        progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> AppResult<u64> {
        let abs = abs_from_share(client, &normalize_rel(remote_path));
        client
            .upload_abs(&abs, local_path, modified, progress)
            .await
    }

    pub async fn create_dir_path(&self, client: &FtpClient, path: &str) -> AppResult<()> {
        let normalized = normalize_rel(path);
        if normalized.is_empty() {
            return Err(AppError::msg("Пустое имя папки"));
        }
        let abs = abs_from_share(client, &normalized);
        client.create_dir_abs(&abs).await
    }

    pub async fn delete_path(&self, client: &FtpClient, path: &str) -> AppResult<()> {
        let abs = abs_from_share(client, &normalize_rel(path));
        client.delete_path_abs(&abs).await
    }

    pub async fn delete_tree(&self, client: &FtpClient, path: &str) -> AppResult<()> {
        let path = normalize_rel(path);
        if path.is_empty() {
            return Err(AppError::msg("Нельзя удалить корневую папку"));
        }
        let root_abs = abs_from_share(client, &path);
        if !client.is_dir_abs(&root_abs).await {
            return client.delete_path_abs(&root_abs).await;
        }
        let mut queue = VecDeque::from([path.clone()]);
        let mut folders = Vec::new();
        let mut files = Vec::new();
        let mut root_is_dir = false;
        while let Some(dir) = queue.pop_front() {
            match self.list_dir(client, "", &dir).await {
                Ok(entries) => {
                    if dir == path {
                        root_is_dir = true;
                    }
                    for entry in entries {
                        if entry.is_dir {
                            folders.push(entry.path.clone());
                            queue.push_back(entry.path);
                        } else {
                            files.push(entry.path);
                        }
                    }
                }
                Err(error) => {
                    if dir == path && !root_is_dir {
                        return client.delete_path_abs(&abs_from_share(client, &path)).await;
                    }
                    return Err(error);
                }
            }
        }
        for file in files {
            client
                .delete_path_abs(&abs_from_share(client, &file))
                .await?;
        }
        for folder in folders.into_iter().rev() {
            client
                .delete_path_abs(&abs_from_share(client, &folder))
                .await?;
        }
        client
            .delete_path_abs(&abs_from_share(client, &path))
            .await
    }

    pub async fn download_file(
        &self,
        client: &FtpClient,
        remote_path: &str,
        local_path: &Path,
    ) -> AppResult<u64> {
        self.download_file_with_progress(client, remote_path, local_path, &|_, _| {})
            .await
    }

    pub async fn download_file_with_progress(
        &self,
        client: &FtpClient,
        remote_path: &str,
        local_path: &Path,
        progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> AppResult<u64> {
        let abs = abs_from_share(client, &normalize_rel(remote_path));
        client.download_abs(&abs, local_path, progress).await
    }
}

fn abs_from_share(client: &FtpClient, relative: &str) -> String {
    join_abs(&client.inner.share_root, relative)
}

#[derive(Clone, Debug)]
struct NegotiatedCertificate {
    endpoint: Negotiated,
    certificate: CertificateInfo,
}

#[derive(Clone)]
pub struct FtpClient {
    inner: Arc<FtpClientInner>,
}

struct FtpClientInner {
    host: String,
    tls_domain: String,
    auth_user: String,
    password: String,
    share_root: String,
    negotiated: Negotiated,
    fingerprint: String,
    dialer: DialerRef,
    pool: Mutex<Vec<FtpSession>>,
    semaphore: Arc<Semaphore>,
}

struct FtpSession {
    stream: AsyncRustlsFtpStream,
    supports_mlsd: bool,
    last_used: Instant,
    _permit: OwnedSemaphorePermit,
}

impl FtpClient {
    fn new(
        cfg: &FtpsConfig,
        host: &str,
        share_root: &str,
        password: &str,
        negotiated: Negotiated,
        fingerprint: &str,
    ) -> AppResult<Self> {
        Ok(Self {
            inner: Arc::new(FtpClientInner {
                host: host.to_string(),
                tls_domain: tls_domain_for(host),
                auth_user: cfg.auth_user(),
                password: password.to_string(),
                share_root: normalize_rel(share_root),
                negotiated,
                fingerprint: fingerprint.to_ascii_lowercase(),
                dialer: cfg.dialer.clone(),
                pool: Mutex::new(Vec::new()),
                semaphore: Arc::new(Semaphore::new(MAX_SESSIONS)),
            }),
        })
    }

    async fn checkout(&self) -> AppResult<FtpSession> {
        loop {
            let candidate = self.inner.pool.lock().await.pop();
            if let Some(mut session) = candidate {
                if session.last_used.elapsed() < SESSION_IDLE_PING_AFTER {
                    return Ok(session);
                }
                let alive = tokio::time::timeout(Duration::from_secs(3), session.stream.noop())
                    .await
                    .map(|result| result.is_ok())
                    .unwrap_or(false);
                if alive {
                    return Ok(session);
                }
                continue;
            }
            let permit = self
                .inner
                .semaphore
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| AppError::msg("FTPS: пул соединений закрыт"))?;
            return Self::open_session(self.inner.clone(), permit).await;
        }
    }

    async fn release(&self, mut session: FtpSession) {
        session.last_used = Instant::now();
        let mut pool = self.inner.pool.lock().await;
        if pool.len() < MAX_IDLE_SESSIONS {
            pool.push(session);
        }
    }

    pub async fn close_all(&self) {
        let sessions: Vec<FtpSession> = {
            let mut pool = self.inner.pool.lock().await;
            pool.drain(..).collect()
        };
        for mut session in sessions {
            let _ = tokio::time::timeout(Duration::from_millis(300), session.stream.quit()).await;
        }
    }

    async fn open_session(
        inner: Arc<FtpClientInner>,
        permit: OwnedSemaphorePermit,
    ) -> AppResult<FtpSession> {
        let tcp = connect_tcp(&inner.dialer, &inner.host, inner.negotiated.port)
            .await
            .map_err(|error| AppError::msg(format!("FTPS: подключение не удалось: {error}")))?;
        let provider = crypto_provider();
        let verifier = Arc::new(PinnedCertVerifier {
            fingerprint: inner.fingerprint.clone(),
            provider: provider.clone(),
        });
        let config = tls_client_config(provider, verifier)?;
        let connector = AsyncRustlsConnector::from(
            suppaftp::tokio_rustls::TlsConnector::from(Arc::new(config)),
        );
        let mut stream = if inner.negotiated.explicit {
            let plain = AsyncRustlsFtpStream::connect_with_stream(tcp)
                .await
                .map_err(|error| {
                    AppError::msg(format!("FTPS: сервер не ответил на подключение: {error}"))
                })?;
            plain
                .into_secure(connector, &inner.tls_domain)
                .await
                .map_err(|error| {
                    AppError::msg(format!("FTPS: не удалось включить TLS (AUTH TLS): {error}"))
                })?
        } else {
            AsyncRustlsFtpStream::connect_secure_implicit_with_stream(
                tcp,
                connector,
                &inner.tls_domain,
            )
            .await
            .map_err(|error| {
                AppError::msg(format!("FTPS: не удалось установить implicit TLS: {error}"))
            })?
        };
        stream
            .login(inner.auth_user.clone(), inner.password.clone())
            .await
            .map_err(|error| {
                AppError::msg(format!(
                    "FTPS: не удалось войти как «{}»: {error}",
                    inner.auth_user
                ))
            })?;
        stream
            .transfer_type(FileType::Binary)
            .await
            .map_err(|error| AppError::msg(format!("FTPS: не удалось включить бинарный режим: {error}")))?;
        let _ = stream
            .custom_command("OPTS UTF8 ON", &[Status::CommandOk])
            .await;
        let supports_mlsd = stream
            .feat()
            .await
            .map(|features| features.contains_key("MLST"))
            .unwrap_or(false);
        stream.set_passive_nat_workaround(true);
        stream.set_mode(Mode::Passive);
        let dialer = inner.dialer.clone();
        let host = inner.host.clone();
        let stream = stream.passive_stream_builder(move |address: SocketAddr| {
            let dialer = dialer.clone();
            let host = host.clone();
            let (sender, receiver) = tokio::sync::oneshot::channel::<
                AppResult<TcpStream>,
            >();
            tokio::spawn(async move {
                let result = connect_tcp(&dialer, &host, address.port()).await;
                if let Err(error) = &result {
                    log::debug!("FTPS: соединение данных {host}:{}: {error}", address.port());
                }
                let _ = sender.send(result);
            });
            Box::pin(async move {
                let result = receiver.await.map_err(|_| {
                    FtpError::ConnectionError(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        "канал подключения данных закрыт",
                    ))
                })?;
                result.map_err(|error| {
                    FtpError::ConnectionError(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        error.to_string(),
                    ))
                })
            })
        });
        Ok(FtpSession {
            stream,
            supports_mlsd,
            last_used: Instant::now(),
            _permit: permit,
        })
    }

    async fn list_dir_abs(&self, abs: &str) -> AppResult<Vec<FileEntry>> {
        let mut session = self.checkout().await?;
        let result = list_entries(&mut session.stream, abs, session.supports_mlsd).await;
        if let Ok(mut entries) = result {
            entries.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            self.release(session).await;
            Ok(entries)
        } else {
            Err(result.unwrap_err())
        }
    }

    async fn file_len_abs(&self, abs: &str) -> AppResult<u64> {
        let mut session = self.checkout().await?;
        let result = size_abs(&mut session.stream, abs).await;
        if result.is_ok() {
            self.release(session).await;
        }
        result
    }

    async fn read_range_abs(&self, abs: &str, offset: u64, length: usize) -> AppResult<Vec<u8>> {
        if length == 0 {
            return Ok(Vec::new());
        }
        let mut session = self.checkout().await?;
        let mut healthy = true;
        let result: AppResult<Vec<u8>> = async {
            let total = size_abs(&mut session.stream, abs).await?;
            if offset >= total {
                return Ok(Vec::new());
            }
            let wanted = (length as u64).min(total - offset) as usize;
            if wanted == 0 {
                return Ok(Vec::new());
            }
            let partial = offset + (wanted as u64) < total;
            let mut skip = 0usize;
            if offset > 0 {
                session
                    .stream
                    .resume_transfer(offset as usize)
                    .await
                    .map_err(|error| {
                        AppError::msg(format!("FTPS: чтение {abs}: {error}"))
                    })?;
            }
            let mut transfer = match session.stream.retr_as_stream(abs).await {
                Ok(transfer) => transfer,
                Err(error) if offset > 0 => {
                    log::debug!("FTPS: REST не поддержан для {abs} ({error}), читаю с начала");
                    session.stream.resume_transfer(0).await.map_err(|error| {
                        AppError::msg(format!("FTPS: чтение {abs}: {error}"))
                    })?;
                    skip = offset as usize;
                    session
                        .stream
                        .retr_as_stream(abs)
                        .await
                        .map_err(|error| {
                            AppError::msg(format!("FTPS: чтение {abs}: {error}"))
                        })?
                }
                Err(error) => {
                    return Err(AppError::msg(format!("FTPS: чтение {abs}: {error}")));
                }
            };
            let mut buffer = vec![0u8; 128 * 1024];
            while skip > 0 {
                let take = skip.min(buffer.len());
                let read = transfer.read(&mut buffer[..take]).await.map_err(|error| {
                    AppError::msg(format!("FTPS: чтение {abs}: {error}"))
                })?;
                if read == 0 {
                    break;
                }
                skip -= read;
            }
            let mut data = Vec::with_capacity(wanted);
            while data.len() < wanted {
                let take = (wanted - data.len()).min(buffer.len());
                let read = transfer.read(&mut buffer[..take]).await.map_err(|error| {
                    AppError::msg(format!("FTPS: чтение {abs}: {error}"))
                })?;
                if read == 0 {
                    break;
                }
                data.extend_from_slice(&buffer[..read]);
            }
            if data.len() == wanted && !partial {
                transfer.finish().await.map_err(|error| {
                    AppError::msg(format!("FTPS: чтение {abs}: {error}"))
                })?;
            } else {
                if let Err(error) = session.stream.abort(transfer).await {
                    // Some servers answer ABOR after a partial range with a
                    // different error code or reset the data socket. The bytes
                    // already read are valid, but the control channel may be
                    // out of sync, so this session is discarded.
                    log::warn!("FTPS: ABOR после частичного чтения {abs}: {error}");
                    healthy = false;
                }
            }
            Ok(data)
        }
        .await;
        if result.is_ok() && healthy {
            self.release(session).await;
        }
        result
    }

    async fn upload_abs(
        &self,
        abs: &str,
        local_path: &Path,
        modified: Option<i64>,
        progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> AppResult<u64> {
        let total = tokio::fs::metadata(local_path).await?.len();
        let mut session = self.checkout().await?;
        let result: AppResult<u64> = async {
            ensure_parent_dirs(&mut session.stream, abs).await?;
            progress(0, total);
            let mut transfer = session
                .stream
                .put_with_stream(abs)
                .await
                .map_err(|error| AppError::msg(format!("FTPS: загрузка {abs}: {error}")))?;
            let mut local = tokio::fs::File::open(local_path).await?;
            let mut buffer = vec![0u8; UPLOAD_CHUNK];
            let mut offset = 0u64;
            loop {
                let read = local.read(&mut buffer).await?;
                if read == 0 {
                    break;
                }
                transfer
                    .write_all(&buffer[..read])
                    .await
                    .map_err(|error| AppError::msg(format!("FTPS: загрузка {abs}: {error}")))?;
                offset += read as u64;
                progress(offset, total);
            }
            transfer
                .finish()
                .await
                .map_err(|error| AppError::msg(format!("FTPS: загрузка {abs}: {error}")))?;
            if let Some(seconds) = modified.filter(|value| *value > 0) {
                if let Err(error) = set_mtime(&mut session.stream, abs, seconds).await {
                    log::debug!("FTPS: MFMT не поддержан для {abs}: {error}");
                }
            }
            Ok(offset)
        }
        .await;
        if result.is_ok() {
            self.release(session).await;
        }
        result
    }

    async fn download_abs(
        &self,
        abs: &str,
        local_path: &Path,
        progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> AppResult<u64> {
        let mut session = self.checkout().await?;
        let result: AppResult<u64> = async {
            let len = size_abs(&mut session.stream, abs).await.unwrap_or(0);
            progress(0, len);
            let mut transfer = session
                .stream
                .retr_as_stream(abs)
                .await
                .map_err(|error| AppError::msg(format!("FTPS: скачивание {abs}: {error}")))?;
            if let Some(parent) = local_path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            let mut local = tokio::fs::File::create(local_path).await?;
            let mut buffer = vec![0u8; UPLOAD_CHUNK];
            let mut offset = 0u64;
            loop {
                let read = transfer.read(&mut buffer).await.map_err(|error| {
                    AppError::msg(format!("FTPS: скачивание {abs}: {error}"))
                })?;
                if read == 0 {
                    break;
                }
                local.write_all(&buffer[..read]).await?;
                offset += read as u64;
                progress(offset, len);
            }
            local.flush().await?;
            transfer
                .finish()
                .await
                .map_err(|error| AppError::msg(format!("FTPS: скачивание {abs}: {error}")))?;
            Ok(offset)
        }
        .await;
        if result.is_ok() {
            self.release(session).await;
        }
        result
    }

    async fn is_dir_abs(&self, abs: &str) -> bool {
        let Ok(mut session) = self.checkout().await else {
            return false;
        };
        let is_dir = session.stream.cwd(abs).await.is_ok();
        self.release(session).await;
        is_dir
    }

    async fn create_dir_abs(&self, abs: &str) -> AppResult<()> {
        let normalized = normalize_rel(abs);
        if normalized.is_empty() {
            return Err(AppError::msg("Пустое имя папки"));
        }
        let mut session = self.checkout().await?;
        let result = ensure_dir_path(&mut session.stream, &normalized).await;
        if result.is_ok() {
            self.release(session).await;
        }
        result
    }

    async fn delete_path_abs(&self, abs: &str) -> AppResult<()> {
        let mut session = self.checkout().await?;
        let result: AppResult<()> = async {
            let rm_error = match session.stream.rm(abs).await {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            match session.stream.rmdir(abs).await {
                Ok(()) => Ok(()),
                Err(rmdir_error) => Err(AppError::msg(format!(
                    "FTPS: не удалось удалить {abs}: {rm_error}; {rmdir_error}"
                ))),
            }
        }
        .await;
        if result.is_ok() {
            self.release(session).await;
        }
        result
    }
}

async fn list_entries(
    stream: &mut AsyncRustlsFtpStream,
    abs: &str,
    supports_mlsd: bool,
) -> AppResult<Vec<FileEntry>> {
    let mut entries = Vec::new();
    let mut mlsd_had_lines = false;
    if supports_mlsd {
        match stream.mlsd(Some(abs)).await {
            Ok(lines) => {
                mlsd_had_lines = !lines.is_empty();
                for line in lines {
                    if let Some(entry) = parse_mlsd_entry(&line) {
                        entries.push(entry);
                    }
                }
            }
            Err(error) => {
                log::debug!("FTPS: MLSD {abs} не сработал ({error}), пробую LIST");
            }
        }
    }
    if entries.is_empty() {
        match stream.list(Some(abs)).await {
            Ok(lines) => {
                for line in lines {
                    if let Some(entry) = parse_list_entry(&line) {
                        entries.push(entry);
                    }
                }
            }
            Err(error) => {
                if mlsd_had_lines {
                    // MLSD already returned a valid (possibly empty) listing.
                    log::debug!("FTPS: LIST {abs} не сработал после MLSD: {error}");
                } else {
                    return Err(AppError::msg(format!("FTPS: список {abs}: {error}")));
                }
            }
        }
    }
    Ok(entries)
}

/// Lenient MLSD parser. The `suppaftp` parser rejects an entry completely when
/// `UNIX.mode` has five digits (setgid/sticky bits, e.g. `02775`), which hides
/// all folders on servers using such modes. We only need type, size and modify.
fn parse_mlsd_entry(line: &str) -> Option<FileEntry> {
    let (facts, raw_name) = if let Some(name) = line.strip_prefix(' ') {
        ("", name)
    } else if let Some(index) = line.find("; ") {
        (&line[..=index], &line[index + 2..])
    } else {
        return None;
    };
    let raw = raw_name.trim_end_matches('/');
    let name = raw.rsplit('/').next().unwrap_or(raw).to_string();
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    let mut kind = "";
    let mut size = 0u64;
    let mut modified = 0i64;
    for token in facts.split(';') {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "type" => kind = value.trim(),
            "size" => size = value.trim().parse().unwrap_or(0),
            "modify" => modified = parse_mlsd_timestamp(value.trim()).unwrap_or(0),
            _ => {}
        }
    }
    let is_dir = matches!(kind.to_ascii_lowercase().as_str(), "dir" | "cdir" | "pdir");
    if kind.is_empty() {
        return None;
    }
    Some(FileEntry {
        extension: if is_dir {
            String::new()
        } else {
            name.rsplit_once('.')
                .map(|(_, ext)| ext.to_ascii_lowercase())
                .unwrap_or_default()
        },
        path: name.clone(),
        name,
        is_dir,
        is_share: false,
        size: if is_dir { 0 } else { size },
        modified,
    })
}

fn parse_mlsd_timestamp(value: &str) -> Option<i64> {
    let base = value.split('.').next().unwrap_or(value);
    if base.len() < 14 || !base.as_bytes()[..14].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let number = |range: std::ops::Range<usize>| base[range].parse::<u32>().ok();
    let year = number(0..4)? as i32;
    let month = time::Month::try_from(number(4..6)? as u8).ok()?;
    let day = number(6..8)? as u8;
    let hour = number(8..10)? as u8;
    let minute = number(10..12)? as u8;
    let second = number(12..14)? as u8;
    let date = time::Date::from_calendar_date(year, month, day).ok()?;
    let time = time::Time::from_hms(hour, minute, second).ok()?;
    Some(time::PrimitiveDateTime::new(date, time).assume_utc().unix_timestamp())
}

fn parse_list_entry(line: &str) -> Option<FileEntry> {
    if let Ok(file) = ListParser::parse_posix(line) {
        return file_entry_from_ftp(&file);
    }
    if let Ok(file) = ListParser::parse_dos(line) {
        return file_entry_from_ftp(&file);
    }
    None
}

fn file_entry_from_ftp(file: &FtpListFile) -> Option<FileEntry> {
    let raw = file.name().trim_end_matches('/');
    let name = raw.rsplit('/').next().unwrap_or(raw).to_string();
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    let is_dir = file.is_directory();
    let modified = file
        .modified()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let extension = if is_dir {
        String::new()
    } else {
        name.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default()
    };
    Some(FileEntry {
        path: name.clone(),
        name,
        is_dir,
        is_share: false,
        size: if is_dir { 0 } else { file.size() as u64 },
        modified,
        extension,
    })
}

async fn size_abs(stream: &mut AsyncRustlsFtpStream, abs: &str) -> AppResult<u64> {
    if let Ok(size) = stream.size(abs).await {
        return Ok(size as u64);
    }
    if let Ok(line) = stream.mlst(Some(abs)).await {
        if let Ok(file) = ListParser::parse_mlst(&line) {
            return Ok(file.size() as u64);
        }
    }
    let (parent, name) = parent_abs(abs);
    let entries = list_entries(stream, &parent, false).await?;
    entries
        .into_iter()
        .find(|entry| entry.name == name)
        .map(|entry| entry.size)
        .ok_or_else(|| AppError::msg(format!("FTPS: не удалось определить размер {abs}")))
}

fn parent_abs(abs: &str) -> (String, String) {
    let trimmed = abs.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", name)) => ("/".to_string(), name.to_string()),
        Some((parent, name)) => (format!("/{}", parent.trim_matches('/')), name.to_string()),
        None => ("/".to_string(), trimmed.to_string()),
    }
}

async fn ensure_parent_dirs(stream: &mut AsyncRustlsFtpStream, abs: &str) -> AppResult<()> {
    let normalized = normalize_rel(abs);
    let parts: Vec<&str> = normalized.split('/').filter(|part| !part.is_empty()).collect();
    if parts.len() <= 1 {
        return Ok(());
    }
    let mut prefix = String::new();
    for part in &parts[..parts.len() - 1] {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(part);
        ensure_dir(stream, &prefix).await?;
    }
    Ok(())
}

async fn ensure_dir_path(stream: &mut AsyncRustlsFtpStream, normalized: &str) -> AppResult<()> {
    let mut prefix = String::new();
    for part in normalized.split('/').filter(|part| !part.is_empty()) {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(part);
        ensure_dir(stream, &prefix).await?;
    }
    Ok(())
}

async fn ensure_dir(stream: &mut AsyncRustlsFtpStream, relative: &str) -> AppResult<()> {
    let path = format!("/{}", relative.trim_matches('/'));
    if stream.mkdir(&path).await.is_ok() {
        return Ok(());
    }
    if stream.cwd(&path).await.is_ok() {
        return Ok(());
    }
    Err(AppError::msg(format!(
        "FTPS: не удалось создать папку {path} (нет прав или путь занят файлом)"
    )))
}

async fn set_mtime(
    stream: &mut AsyncRustlsFtpStream,
    abs: &str,
    seconds: i64,
) -> Result<(), FtpError> {
    let stamp = format_ftp_timestamp(seconds);
    stream
        .custom_command(format!("MFMT {stamp} {abs}"), &[Status::File])
        .await
        .map(|_| ())
}

fn format_ftp_timestamp(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let daytime = seconds.rem_euclid(86_400);
    let hour = daytime / 3600;
    let minute = (daytime % 3600) / 60;
    let second = daytime % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}")
}

async fn read_ftp_line(stream: &mut TcpStream) -> Result<String, String> {
    let mut line = Vec::new();
    loop {
        let mut byte = [0u8; 1];
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut byte))
            .await
            .map_err(|_| "таймаут ответа FTP".to_string())?
            .map_err(|error| error.to_string())?;
        if read == 0 {
            return Err("соединение закрыто сервером".to_string());
        }
        if byte[0] == b'\n' {
            break;
        }
        if byte[0] != b'\r' {
            line.push(byte[0]);
        }
        if line.len() > 8192 {
            return Err("слишком длинный ответ FTP".to_string());
        }
    }
    Ok(String::from_utf8_lossy(&line).to_string())
}

async fn read_ftp_reply(stream: &mut TcpStream) -> Result<(u16, String), String> {
    let first = read_ftp_line(stream).await?;
    if first.len() < 3 {
        return Err(format!("некорректный ответ FTP: {first}"));
    }
    let code: u16 = first[..3]
        .parse()
        .map_err(|_| format!("некорректный код FTP: {first}"))?;
    let mut text = first.clone();
    if first.as_bytes().get(3) == Some(&b'-') {
        let terminator = format!("{code:03} ");
        loop {
            let line = read_ftp_line(stream).await?;
            text.push('\n');
            text.push_str(&line);
            if line.starts_with(&terminator) {
                break;
            }
        }
    }
    Ok((code, text))
}

async fn probe_certificate(
    cfg: &FtpsConfig,
    host: &str,
    candidate: Negotiated,
) -> Result<CertificateInfo, String> {
    let mut tcp = connect_tcp(&cfg.dialer, host, candidate.port)
        .await
        .map_err(|error| format!("{error}"))?;
    if candidate.explicit {
        let (code, greeting) = read_ftp_reply(&mut tcp).await?;
        if code != 220 {
            return Err(format!("неожиданное приветствие FTP ({code}): {greeting}"));
        }
        tcp.write_all(b"AUTH TLS\r\n")
            .await
            .map_err(|error| error.to_string())?;
        tcp.flush().await.map_err(|error| error.to_string())?;
        let (code, text) = read_ftp_reply(&mut tcp).await?;
        if code != 234 {
            return Err(format!("AUTH TLS отклонён ({code}): {text}"));
        }
    }
    let provider = crypto_provider();
    let captured: Arc<std::sync::Mutex<Option<Vec<u8>>>> = Arc::new(std::sync::Mutex::new(None));
    let verifier = Arc::new(CaptureCertVerifier {
        captured: captured.clone(),
        provider: provider.clone(),
    });
    let config = tls_client_config(provider, verifier).map_err(|error| error.to_string())?;
    let connector = suppaftp::tokio_rustls::TlsConnector::from(Arc::new(config));
    let domain = tls_domain_for(host);
    let server_name = ServerName::try_from(domain).map_err(|error| error.to_string())?;
    let tls = tokio::time::timeout(
        Duration::from_secs(12),
        connector.connect(server_name, tcp),
    )
    .await
    .map_err(|_| "таймаут TLS-рукопожатия".to_string())?
    .map_err(|error| format!("TLS: {error}"))?;
    let _ = tls.get_ref().1.protocol_version();
    let der = captured
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "сервер не предъявил сертификат".to_string())?;
    Ok(certificate_info(host, &der))
}

/// Checks a certificate against Mozilla's root store with normal hostname
/// verification. Publicly trusted certificates connect without a prompt;
/// self-signed NAS certificates still require an explicit trust decision.
async fn probe_system_trusted(
    cfg: &FtpsConfig,
    host: &str,
    candidate: Negotiated,
) -> bool {
    let Ok(mut tcp) = connect_tcp(&cfg.dialer, host, candidate.port).await else {
        return false;
    };
    if candidate.explicit {
        let Ok((code, _)) = read_ftp_reply(&mut tcp).await else {
            return false;
        };
        if code != 220 {
            return false;
        }
        if tcp.write_all(b"AUTH TLS\r\n").await.is_err() || tcp.flush().await.is_err() {
            return false;
        }
        let Ok((code, _)) = read_ftp_reply(&mut tcp).await else {
            return false;
        };
        if code != 234 {
            return false;
        }
    }
    let provider = crypto_provider();
    let roots = suppaftp::rustls::RootCertStore::from_iter(
        webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
    );
    let Ok(config) = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map(|builder| builder.with_root_certificates(roots).with_no_client_auth())
    else {
        return false;
    };
    let connector = suppaftp::tokio_rustls::TlsConnector::from(Arc::new(config));
    let domain = tls_domain_for(host);
    let Ok(server_name) = ServerName::try_from(domain) else {
        return false;
    };
    matches!(
        tokio::time::timeout(
            Duration::from_secs(12),
            connector.connect(server_name, tcp),
        )
        .await,
        Ok(Ok(_))
    )
}

fn certificate_info(host: &str, der: &[u8]) -> CertificateInfo {
    let fingerprint = hex::encode(Sha256::digest(der));
    let (subject, issuer, not_before, not_after) =
        match x509_parser::parse_x509_certificate(der) {
            Ok((_, certificate)) => (
                certificate.subject().to_string(),
                certificate.issuer().to_string(),
                certificate.validity().not_before.timestamp(),
                certificate.validity().not_after.timestamp(),
            ),
            Err(_) => (
                "Не удалось разобрать сертификат".to_string(),
                String::new(),
                0,
                0,
            ),
        };
    CertificateInfo {
        host: host.to_ascii_lowercase(),
        fingerprint,
        subject,
        issuer,
        not_before,
        not_after,
    }
}

fn crypto_provider() -> Arc<CryptoProvider> {
    Arc::new(suppaftp::rustls::crypto::ring::default_provider())
}

fn tls_client_config(
    provider: Arc<CryptoProvider>,
    verifier: Arc<dyn ServerCertVerifier>,
) -> AppResult<ClientConfig> {
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| AppError::msg(format!("TLS: {error}")))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    // Shared in-memory tickets let passive data connections resume the TLS
    // session when a server requires TLS session reuse (for example vsftpd
    // with require_ssl_reuse=YES).
    config.resumption = Resumption::in_memory_sessions(256);
    Ok(config)
}

fn tls_domain_for(host: &str) -> String {
    let host = host.trim();
    if ServerName::try_from(host.to_string()).is_ok() {
        host.to_string()
    } else {
        "localhost".to_string()
    }
}

struct PinnedCertVerifier {
    fingerprint: String,
    provider: Arc<CryptoProvider>,
}

impl fmt::Debug for PinnedCertVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinnedCertVerifier")
            .field("fingerprint", &self.fingerprint)
            .finish()
    }
}

impl ServerCertVerifier for PinnedCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let fingerprint = hex::encode(Sha256::digest(end_entity.as_ref()));
        if fingerprint == self.fingerprint {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(TlsError::General(
                "fingerprint сертификата FTPS изменился".to_string(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

struct CaptureCertVerifier {
    captured: Arc<std::sync::Mutex<Option<Vec<u8>>>>,
    provider: Arc<CryptoProvider>,
}

impl fmt::Debug for CaptureCertVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CaptureCertVerifier").finish()
    }
}

impl ServerCertVerifier for CaptureCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        if let Ok(mut guard) = self.captured.lock() {
            *guard = Some(end_entity.as_ref().to_vec());
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub fn join_abs(root: &str, relative: &str) -> String {
    let joined = normalize_rel(&format!("{}/{}", root, relative));
    if joined.is_empty() {
        "/".to_string()
    } else {
        format!("/{joined}")
    }
}

pub fn join_rel(base: &str, relative: &str) -> String {
    let base = base.replace('\\', "/");
    let relative = relative.replace('\\', "/");
    let joined = format!(
        "{}/{}",
        base.trim_matches('/'),
        relative.trim_matches('/')
    );
    normalize_rel(&joined)
}

pub fn normalize_rel(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in normalized.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

pub fn file_kind(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "webp" | "bmp" | "avif" | "heic" | "heif" | "svg" => "image",
        "gif" => "gif",
        "mp4" | "m4v" | "webm" | "mkv" | "mov" | "avi" | "3gp" | "ogv" => "video",
        _ => "file",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_ftp_timestamps() {
        assert_eq!(format_ftp_timestamp(0), "19700101000000");
        assert_eq!(format_ftp_timestamp(1_700_000_000), "20231114221320");
    }

    #[test]
    fn joins_and_normalizes_remote_paths() {
        assert_eq!(join_abs("Save", "Docs/a.txt"), "/Save/Docs/a.txt");
        assert_eq!(join_abs("/", ""), "/");
        assert_eq!(normalize_rel("a/../b/./c"), "b/c");
    }

    #[test]
    fn parses_mlsd_entries_with_setgid_modes() {
        let save = parse_mlsd_entry(
            "modify=20261216142115;perm=;type=dir;unique=851U22C0001;UNIX.group=100;UNIX.groupname=users;UNIX.mode=02770;UNIX.owner=0;UNIX.ownername=Arseniy; Save",
        )
        .expect("directory must parse");
        assert_eq!(save.name, "Save");
        assert!(save.is_dir);
        assert!(save.modified > 0);
        let nas = parse_mlsd_entry(
            "modify=20261211082223;perm=;type=dir;unique=31U23CF648B6F9DF178;UNIX.group=100;UNIX.groupname=users;UNIX.mode=02775;UNIX.owner=0;UNIX.ownername=Arseniy; NAS",
        )
        .expect("directory with sticky bit must parse");
        assert_eq!(nas.name, "NAS");
        assert!(nas.is_dir);
        assert!(parse_mlsd_entry("type=cdir;modify=20261231172339; .").is_none());
        let file = parse_mlsd_entry("type=file;size=123;modify=20261216142115; report.txt")
            .expect("file must parse");
        assert_eq!(file.name, "report.txt");
        assert!(!file.is_dir);
        assert_eq!(file.size, 123);
        assert_eq!(file.extension, "txt");
    }

    fn live_config(port: u16, mode: &str) -> FtpsConfig {
        FtpsConfig {
            host: "127.0.0.1".to_string(),
            share: String::new(),
            port,
            tls_mode: mode.to_string(),
            domain: String::new(),
            username: "nasuser".to_string(),
            base_path: String::new(),
            dialer: DialerRef::direct(),
        }
    }

    #[tokio::test]
    #[ignore = "requires local FTPS test servers on 127.0.0.1:2121 (explicit) and :2990 (implicit)"]
    async fn live_explicit_and_implicit_ftps_roundtrip() {
        let service = FtpsService::new();
        let cfg = live_config(2121, "auto");

        let cert = match service.test_connection(&cfg, "naspass").await {
            Err(AppError::Certificate(info)) => *info,
            other => panic!("expected certificate challenge, got {other:?}"),
        };
        assert_eq!(cert.host, "127.0.0.1");
        assert_eq!(cert.fingerprint.len(), 64);
        assert!(!cert.subject.is_empty());

        service.set_trusted_certificates(vec![cert]);
        service
            .test_connection(&cfg, "naspass")
            .await
            .expect("trusted explicit ftps connects");
        assert!(service.test_connection(&cfg, "wrong").await.is_err());

        let client = service.connect(&cfg, "naspass").await.unwrap();
        let root_entries = service.list_dir(&client, "", "").await.unwrap();
        let root_names: Vec<&str> = root_entries.iter().map(|entry| entry.name.as_str()).collect();
        assert!(root_names.contains(&"Save"));
        assert!(root_names.contains(&"Photos"));
        assert!(root_entries[0].is_dir);

        let entries = service.list_dir(&client, "", "Save").await.unwrap();
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert!(names.contains(&"hello.txt"));
        assert!(names.contains(&"big.bin"));
        assert!(names.contains(&"Docs"));
        assert!(entries[0].is_dir);

        let len = service.file_len(&client, "", "Save/big.bin").await.unwrap();
        assert_eq!(len, 3 * 1024 * 1024);
        let partial = service
            .read_range(&client, "", "Save/big.bin", 1000, 500)
            .await
            .unwrap();
        assert_eq!(partial.len(), 500);
        assert!(partial.iter().enumerate().all(|(i, b)| *b == ((1000 + i) % 251) as u8));
        let small = service
            .read_range(&client, "", "Save/hello.txt", 0, 1024)
            .await
            .unwrap();
        assert_eq!(small, b"hello from ftps\n");

        let local = std::env::temp_dir().join(format!("zeronas-upload-{}.bin", uuid::Uuid::new_v4()));
        let payload: Vec<u8> = (0..600_000).map(|i| (i % 239) as u8).collect();
        tokio::fs::write(&local, &payload).await.unwrap();
        let uploaded = service
            .upload_file_with_time(&client, "Save/Docs/upload.bin", &local, Some(1_700_000_000))
            .await
            .unwrap();
        assert_eq!(uploaded, payload.len() as u64);
        let read_back = service
            .read_range(&client, "", "Save/Docs/upload.bin", 0, payload.len())
            .await
            .unwrap();
        assert_eq!(read_back, payload);
        let upload_len = service
            .file_len(&client, "", "Save/Docs/upload.bin")
            .await
            .unwrap();
        assert_eq!(upload_len, payload.len() as u64);

        let downloaded = std::env::temp_dir().join(format!("zeronas-download-{}.bin", uuid::Uuid::new_v4()));
        let downloaded_bytes = service
            .download_file(&client, "Save/Docs/upload.bin", &downloaded)
            .await
            .unwrap();
        assert_eq!(downloaded_bytes, payload.len() as u64);
        assert_eq!(tokio::fs::read(&downloaded).await.unwrap(), payload);

        service.create_dir_path(&client, "NewFolder/Sub").await.unwrap();
        let folder = service.list_dir(&client, "", "NewFolder").await.unwrap();
        assert_eq!(folder.len(), 1);
        assert_eq!(folder[0].name, "Sub");

        let tree = service.list_tree(&client, "", "Save/Docs").await.unwrap();
        assert!(tree.contains_key("Save/Docs/upload.bin"));

        service.delete_path(&client, "NewFolder/Sub").await.unwrap();
        service.delete_path(&client, "NewFolder").await.unwrap();
        service.delete_tree(&client, "Save/Docs/upload.bin").await.unwrap();
        assert!(service.file_len(&client, "", "Save/Docs/upload.bin").await.is_err());

        let shares = service.list_shares(&cfg, "naspass").await.unwrap();
        let share_names: Vec<&str> = shares.iter().map(|entry| entry.name.as_str()).collect();
        assert!(share_names.contains(&"Save"));
        assert!(share_names.contains(&"Photos"));

        let implicit = live_config(2990, "implicit");
        service
            .test_connection(&implicit, "naspass")
            .await
            .expect("trusted implicit ftps connects");
        let auto_fallback = live_config(2990, "auto");
        service
            .test_connection(&auto_fallback, "naspass")
            .await
            .expect("auto mode falls back to implicit on custom port");

        let _ = tokio::fs::remove_file(local).await;
        let _ = tokio::fs::remove_file(downloaded).await;
        service.reset().await;
    }
}
