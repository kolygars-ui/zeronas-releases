use crate::config::{self, AppConfig};
use crate::error::{AppError, AppResult};
use crate::ftps_service::FtpsService;
use crate::process_log::ProcessLogger;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use zeroize::Zeroize;

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncActive {
    pub job_id: String,
    pub label: String,
    pub phase: String,
    pub current: usize,
    pub total: usize,
    pub file: String,
    pub bytes: u64,
    pub skipped: usize,
    pub failed: usize,
    pub message: Option<String>,
    pub started_at: i64,
}

pub struct Inner {
    pub config: RwLock<AppConfig>,
    pub password: RwLock<Option<String>>,
    pub data_dir: RwLock<Option<PathBuf>>,
    pub ftps: FtpsService,
    pub media_ftps: FtpsService,
    pub media_lock: tokio::sync::Mutex<()>,
    pub ftps_lock: tokio::sync::Mutex<()>,
    pub sync_lock: tokio::sync::Mutex<()>,
    pub sync_active: Mutex<Option<SyncActive>>,
    pub logs: ProcessLogger,
    pub wireguard: crate::wireguard::WireGuardNode,
    pub ai: crate::ai_api::AiServer,
    pub transfers: crate::transfer::TransferManager,
    pub local_media: Mutex<HashMap<String, PathBuf>>,
    #[cfg(not(target_os = "android"))]
    pub zt: crate::zerotier_embedded::ZtNode,
}

#[derive(Clone)]
pub struct AppState {
    pub inner: Arc<Inner>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                config: RwLock::new(AppConfig::default()),
                password: RwLock::new(None),
                data_dir: RwLock::new(None),
                ftps: FtpsService::new(),
                media_ftps: FtpsService::new(),
                media_lock: tokio::sync::Mutex::new(()),
                ftps_lock: tokio::sync::Mutex::new(()),
                sync_lock: tokio::sync::Mutex::new(()),
                sync_active: Mutex::new(None),
                logs: ProcessLogger::new(),
                wireguard: crate::wireguard::WireGuardNode::new(),
                ai: crate::ai_api::AiServer::new(),
                transfers: crate::transfer::TransferManager::new(),
                local_media: Mutex::new(HashMap::new()),
                #[cfg(not(target_os = "android"))]
                zt: crate::zerotier_embedded::ZtNode::new(),
            }),
        }
    }

    pub fn init(&self, app: &tauri::AppHandle) -> AppResult<()> {
        let dir = config::config_dir(app)?;
        self.inner.logs.configure(&dir);
        let cfg = AppConfig::load(&dir);
        let password = config::load_password(&dir, &cfg.ftps);
        self.inner.ftps.set_stable(cfg.stable_mode);
        self.inner.media_ftps.set_stable(cfg.stable_mode);
        self.inner
            .ftps
            .set_trusted_certificates(cfg.trusted_certificates.clone());
        self.inner
            .media_ftps
            .set_trusted_certificates(cfg.trusted_certificates.clone());
        *self.inner.config.write().unwrap() = cfg;
        *self.inner.password.write().unwrap() = password;
        *self.inner.data_dir.write().unwrap() = Some(dir);
        Ok(())
    }

    pub fn config(&self) -> AppConfig {
        self.inner.config.read().unwrap().clone()
    }

    pub fn password(&self) -> AppResult<String> {
        self.inner
            .password
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| AppError::msg("Нет сохранённого пароля FTPS. Выполните вход в настройках."))
    }

    pub fn set_password(&self, password: Option<String>) {
        let mut guard = self.inner.password.write().unwrap();
        if let Some(mut old) = guard.take() {
            old.zeroize();
        }
        *guard = password;
    }

    pub fn data_dir(&self) -> AppResult<PathBuf> {
        self.inner
            .data_dir
            .read()
            .unwrap()
            .clone()
            .ok_or_else(|| AppError::msg("Приложение ещё не инициализировано"))
    }

    pub fn set_config(&self, cfg: AppConfig) -> AppResult<()> {
        cfg.save(&self.data_dir()?)?;
        self.inner.ftps.set_stable(cfg.stable_mode);
        self.inner.media_ftps.set_stable(cfg.stable_mode);
        self.inner
            .ftps
            .set_trusted_certificates(cfg.trusted_certificates.clone());
        self.inner
            .media_ftps
            .set_trusted_certificates(cfg.trusted_certificates.clone());
        *self.inner.config.write().unwrap() = cfg;
        Ok(())
    }

    pub fn update_config(&self, f: impl FnOnce(&mut AppConfig)) -> AppResult<AppConfig> {
        let mut cfg = self.config();
        f(&mut cfg);
        self.set_config(cfg.clone())?;
        Ok(cfg)
    }

    pub fn register_local_media(&self, path: PathBuf) -> String {
        let token = uuid::Uuid::new_v4().to_string();
        let mut guard = self.inner.local_media.lock().unwrap();
        if guard.len() > 512 {
            guard.clear();
        }
        guard.insert(token.clone(), path);
        token
    }

    pub fn local_media(&self, token: &str) -> Option<PathBuf> {
        self.inner.local_media.lock().unwrap().get(token).cloned()
    }

    pub fn planet_file(&self) -> AppResult<PathBuf> {
        Ok(self.data_dir()?.join("planet"))
    }

    pub fn planet_path(&self) -> AppResult<Option<PathBuf>> {
        if !self.config().custom_roots {
            return Ok(None);
        }
        let path = self.planet_file()?;
        if !path.is_file() {
            return Err(AppError::msg(
                "Файл planet не найден. Выберите его в настройках ZeroTier.",
            ));
        }
        Ok(Some(path))
    }

    pub fn planet_configured(&self) -> bool {
        self.planet_file().map(|path| path.is_file()).unwrap_or(false)
    }
}
