use crate::error::{AppError, AppResult};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Opens TCP byte streams to a NAS address. Direct connections leave the dialer
/// empty; embedded tunnels provide a dialer that forwards through their own stack.
pub trait TunnelDialer: Send + Sync {
    fn dial<'a>(&'a self, host: &'a str, port: u16) -> BoxFuture<'a, AppResult<TcpStream>>;
    fn route_key(&self) -> String;
}

#[derive(Clone, Default)]
pub struct DialerRef(pub Option<Arc<dyn TunnelDialer>>);

impl DialerRef {
    pub fn direct() -> Self {
        Self(None)
    }

    pub fn new(dialer: Arc<dyn TunnelDialer>) -> Self {
        Self(Some(dialer))
    }

    pub fn route_key(&self) -> String {
        self.0
            .as_ref()
            .map(|dialer| dialer.route_key())
            .unwrap_or_else(|| "direct".to_string())
    }
}

impl fmt::Debug for DialerRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("DialerRef").field(&self.route_key()).finish()
    }
}

pub async fn connect_tcp(dialer: &DialerRef, host: &str, port: u16) -> AppResult<TcpStream> {
    if let Some(dialer) = &dialer.0 {
        return dialer.dial(host, port).await;
    }
    let host = host.trim().to_string();
    let stream = tokio::time::timeout(
        Duration::from_secs(15),
        TcpStream::connect((host.as_str(), port)),
    )
    .await
    .map_err(|_| AppError::msg(format!("FTPS {host}:{port}: таймаут подключения 15 секунд")))?
    .map_err(|error| AppError::msg(format!("FTPS {host}:{port}: {error}")))?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

/// Connects to a loopback listener that a tunnel has just started. The listener
/// task may need a moment to bind, so refused connections are retried briefly.
pub async fn connect_loopback(port: u16) -> AppResult<TcpStream> {
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut last_error = None;
    loop {
        match TcpStream::connect(address).await {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(error) => last_error = Some(error),
        }
        if std::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Err(AppError::msg(format!(
        "Не удалось подключиться к локальному туннелю 127.0.0.1:{port}: {}",
        last_error
            .map(|error| error.to_string())
            .unwrap_or_else(|| "неизвестная ошибка".to_string())
    )))
}
