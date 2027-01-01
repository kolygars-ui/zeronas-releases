use crate::config::FtpsConfig;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::tunnel::{connect_loopback, BoxFuture, DialerRef, TunnelDialer};
#[cfg(target_os = "android")]
use serde::Deserialize;
use std::sync::Arc;
use tauri::{AppHandle, Manager};
use tokio::net::TcpStream;

#[cfg(target_os = "android")]
#[derive(Deserialize)]
struct ProxyResponse {
    port: u16,
}

/// Resolve the effective FTPS endpoint for the configured connection mode.
/// Direct modes keep the original host/port untouched. Embedded tunnels attach
/// a dialer so every FTP control and passive-data TCP stream goes through the
/// tunnel instead of the host operating system.
pub async fn effective_ftps_config(
    app: &AppHandle,
    cfg: &FtpsConfig,
    network_id: &str,
) -> AppResult<FtpsConfig> {
    let mode = app
        .state::<AppState>()
        .config()
        .resolved_connection_mode()
        .to_string();
    effective_ftps_config_for(app, cfg, &mode, network_id).await
}

pub async fn effective_ftps_config_for(
    app: &AppHandle,
    cfg: &FtpsConfig,
    mode: &str,
    network_id: &str,
) -> AppResult<FtpsConfig> {
    let zerotier_mode = app
        .state::<AppState>()
        .config()
        .resolved_zerotier_mode()
        .to_string();
    effective_ftps_config_with_provider(app, cfg, mode, network_id, &zerotier_mode).await
}

pub async fn effective_ftps_config_with_provider(
    app: &AppHandle,
    cfg: &FtpsConfig,
    mode: &str,
    network_id: &str,
    zerotier_mode: &str,
) -> AppResult<FtpsConfig> {
    let state = app.state::<AppState>();
    match mode {
        "wireguard" => {
            let full_config = state.config();
            if !full_config.wireguard_enabled {
                return Err(AppError::msg(
                    "WireGuard выбран, но туннель не подключён",
                ));
            }
            if full_config.wireguard_config_path.trim().is_empty() {
                return Err(AppError::msg("Выберите конфигурацию WireGuard (.conf)"));
            }
            let host = cfg.normalized_host();
            let port = if cfg.port == 0 { 21 } else { cfg.port };
            state
                .inner
                .wireguard
                .ensure(&state, &host, port)
                .await?;
            let mut local = cfg.clone();
            local.dialer = DialerRef::new(Arc::new(WireGuardDialer {
                node: state.inner.wireguard.clone(),
            }));
            return Ok(local);
        }
        "zerotier" => {
            if zerotier_mode == "system" {
                log::info!(
                    "FTPS route: system ZeroTier for {}:{}",
                    cfg.normalized_host(),
                    cfg.port
                );
                let mut local = cfg.clone();
                local.dialer = DialerRef::direct();
                return Ok(local);
            }
            if network_id.trim().is_empty() {
                return Err(AppError::msg("Укажите ZeroTier Network ID"));
            }
        }
        _ => {
            // Local network mode: use normal OS sockets and the configured host.
            #[cfg(target_os = "android")]
            {
                let _: serde_json::Value = crate::android_bridge::call(
                    app,
                    "ensureLocalNetworkPermission",
                    serde_json::json!({}),
                )
                .await?;
            }
            let mut local = cfg.clone();
            local.dialer = DialerRef::direct();
            return Ok(local);
        }
    }

    let mut local = cfg.clone();
    #[cfg(target_os = "android")]
    {
        let planet_path = state
            .planet_path()?
            .map(|path| path.to_string_lossy().to_string());
        local.dialer = DialerRef::new(Arc::new(AndroidZtDialer {
            app: app.clone(),
            network_id: network_id.trim().to_string(),
            planet_path,
        }));
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        let roots = state.planet_path()?;
        let storage = state.data_dir()?.join("zerotier");
        local.dialer = DialerRef::new(Arc::new(EmbeddedZtDialer {
            node: state.inner.zt.clone(),
            network_id: network_id.trim().to_string(),
            roots,
            storage,
        }));
    }
    Ok(local)
}

#[cfg(not(target_os = "android"))]
struct EmbeddedZtDialer {
    node: crate::zerotier_embedded::ZtNode,
    network_id: String,
    roots: Option<std::path::PathBuf>,
    storage: std::path::PathBuf,
}

#[cfg(not(target_os = "android"))]
impl TunnelDialer for EmbeddedZtDialer {
    fn dial<'a>(&'a self, host: &'a str, port: u16) -> BoxFuture<'a, AppResult<TcpStream>> {
        Box::pin(async move {
            let node = self.node.clone();
            let host = host.to_string();
            let network = self.network_id.clone();
            let roots = self.roots.clone();
            let storage = self.storage.clone();
            let local_port = tokio::task::spawn_blocking(move || {
                node.ensure(&network, roots.as_deref(), &storage, true)?;
                node.start_proxy(&host, port)
            })
            .await
            .map_err(|error| AppError::msg(format!("ZeroTier proxy: {error}")))??;
            connect_loopback(local_port).await
        })
    }

    fn route_key(&self) -> String {
        format!("zerotier-embedded:{}", self.network_id)
    }
}

#[cfg(target_os = "android")]
struct AndroidZtDialer {
    app: AppHandle,
    network_id: String,
    planet_path: Option<String>,
}

#[cfg(target_os = "android")]
impl TunnelDialer for AndroidZtDialer {
    fn dial<'a>(&'a self, host: &'a str, port: u16) -> BoxFuture<'a, AppResult<TcpStream>> {
        Box::pin(async move {
            let response: ProxyResponse = crate::android_bridge::call(
                &self.app,
                "startFtpsProxy",
                serde_json::json!({
                    "host": host,
                    "port": port,
                    "networkId": self.network_id,
                    "planetPath": self.planet_path,
                }),
            )
            .await?;
            connect_loopback(response.port).await
        })
    }

    fn route_key(&self) -> String {
        format!("zerotier-android:{}", self.network_id)
    }
}

struct WireGuardDialer {
    node: crate::wireguard::WireGuardNode,
}

impl TunnelDialer for WireGuardDialer {
    fn dial<'a>(&'a self, host: &'a str, port: u16) -> BoxFuture<'a, AppResult<TcpStream>> {
        Box::pin(async move {
            let local_port = self.node.forward(host, port).await?;
            connect_loopback(local_port).await
        })
    }

    fn route_key(&self) -> String {
        "wireguard".to_string()
    }
}
