use crate::error::{AppError, AppResult};
use crate::tunnel::DialerRef;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Certificate presented by an FTPS server. A certificate is trusted only when
/// the host and the SHA-256 fingerprint match a persisted user decision.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CertificateInfo {
    pub host: String,
    pub fingerprint: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub issuer: String,
    #[serde(default)]
    pub not_before: i64,
    #[serde(default)]
    pub not_after: i64,
}

impl CertificateInfo {
    pub fn normalized_host(&self) -> String {
        self.host.trim().to_ascii_lowercase()
    }

    pub fn normalized_fingerprint(&self) -> String {
        self.fingerprint
            .chars()
            .filter(|ch| ch.is_ascii_hexdigit())
            .flat_map(|ch| ch.to_lowercase())
            .collect()
    }

    pub fn is_valid(&self) -> bool {
        !self.normalized_host().is_empty() && self.normalized_fingerprint().len() == 64
    }

    pub fn matches(&self, host: &str, fingerprint: &str) -> bool {
        self.normalized_host() == host.trim().to_ascii_lowercase()
            && self.normalized_fingerprint() == fingerprint.to_ascii_lowercase()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FtpsConfig {
    pub host: String,
    #[serde(default)]
    pub share: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_tls_mode")]
    pub tls_mode: String,
    #[serde(default)]
    pub domain: String,
    pub username: String,
    #[serde(default)]
    pub base_path: String,
    /// Runtime-only route through an embedded tunnel. Never persisted.
    #[serde(skip)]
    pub dialer: DialerRef,
}

fn default_port() -> u16 {
    21
}

fn default_tls_mode() -> String {
    "auto".to_string()
}

impl Default for FtpsConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            share: String::new(),
            port: 21,
            tls_mode: default_tls_mode(),
            domain: String::new(),
            username: String::new(),
            base_path: String::new(),
            dialer: DialerRef::default(),
        }
    }
}

impl FtpsConfig {
    pub fn account(&self) -> String {
        format!("{}|{}@{}", self.domain, self.username, self.host)
    }

    pub fn auth_user(&self) -> String {
        if self.domain.trim().is_empty() {
            self.username.clone()
        } else {
            format!("{}\\{}", self.domain.trim(), self.username)
        }
    }

    pub fn normalized_host(&self) -> String {
        let mut host = self.host.trim().to_string();
        for prefix in [
            "ftps://",
            "ftpes://",
            "ftp://",
            "smb://",
            "cifs://",
            "\\\\",
        ] {
            if let Some(rest) = host.strip_prefix(prefix) {
                host = rest.to_string();
                break;
            }
        }
        host = host
            .trim_matches(|ch| ch == '/' || ch == '\\')
            .to_string();
        if let Some((head, _tail)) = host.split_once('/') {
            host = head.to_string();
        }
        host
    }

    pub fn normalized_tls_mode(&self) -> &'static str {
        match self.tls_mode.trim().to_ascii_lowercase().as_str() {
            "explicit" | "ftpes" => "explicit",
            "implicit" | "ftpis" => "implicit",
            _ => "auto",
        }
    }

    pub fn normalized_share(&self) -> String {
        crate::ftps_service::normalize_rel(&self.share)
    }

    pub fn normalized_base(&self) -> String {
        crate::ftps_service::normalize_rel(&self.base_path)
    }

    pub fn validate(&self) -> AppResult<()> {
        if self.host.trim().is_empty() {
            return Err(AppError::msg("Укажите адрес NAS (host/IP)"));
        }
        if self.username.trim().is_empty() {
            return Err(AppError::msg("Укажите имя пользователя FTPS"));
        }
        if self.port == 0 {
            return Err(AppError::msg("Некорректный порт FTPS"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum SyncSource {
    LocalPath(String),
    AndroidTree(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncJob {
    pub id: String,
    pub label: String,
    pub source: SyncSource,
    #[serde(default)]
    pub share: String,
    pub remote_path: String,
    #[serde(default = "default_sync_mode")]
    pub mode: String,
    #[serde(default = "default_sync_interval")]
    pub interval_minutes: u32,
    #[serde(default)]
    pub delete_enabled: bool,
    #[serde(default)]
    pub last_sync: i64,
    #[serde(default)]
    pub last_success: i64,
}

fn default_sync_mode() -> String {
    "upload_manual".to_string()
}

fn default_sync_interval() -> u32 {
    15
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default)]
    pub setup_complete: bool,
    #[serde(default)]
    pub zerotier_network_id: String,
    #[serde(default)]
    pub connection_mode: String,
    #[serde(default)]
    pub zerotier_mode: String,
    #[serde(default)]
    pub ftps: FtpsConfig,
    #[serde(default)]
    pub browse_share: String,
    #[serde(default = "default_true", alias = "smbStableMode")]
    pub stable_mode: bool,
    #[serde(default)]
    pub trusted_certificates: Vec<CertificateInfo>,
    #[serde(default)]
    pub sync_jobs: Vec<SyncJob>,
    #[serde(default)]
    pub gallery_share: String,
    #[serde(default = "default_gallery_path")]
    pub remote_gallery_path: String,
    #[serde(default = "default_true")]
    pub gallery_enabled: bool,
    #[serde(default = "default_gallery_columns")]
    pub gallery_columns: u8,
    #[serde(default = "default_file_name_scale")]
    pub file_name_scale: u8,
    #[serde(default = "default_path_font_scale")]
    pub path_font_scale: u16,
    #[serde(default)]
    pub path_font_scale_v2: bool,
    #[serde(default)]
    pub path_font_scale_v3: bool,
    #[serde(default)]
    pub path_font_scale_v4: bool,
    #[serde(default = "default_file_view_mode")]
    pub file_view_mode: String,
    #[serde(default = "default_true")]
    pub tree_show_files: bool,
    #[serde(default = "default_tree_font_scale")]
    pub tree_font_scale: u8,
    #[serde(default)]
    pub theme_color: String,
    #[serde(default = "default_true")]
    pub external_documents: bool,
    #[serde(default = "default_true")]
    pub external_save_enabled: bool,
    #[serde(default = "default_external_save_mode")]
    pub external_save_mode: String,
    #[serde(default)]
    pub download_dir: String,
    #[serde(default = "default_diagnostics_path")]
    pub diagnostics_path: String,
    #[serde(default = "default_true")]
    pub download_auto_save: bool,
    #[serde(default = "default_true")]
    pub download_keep_structure: bool,
    #[serde(default)]
    pub system_install_dir: String,
    #[serde(default)]
    pub system_autostart: bool,
    #[serde(default = "default_true")]
    pub system_start_menu: bool,
    #[serde(default)]
    pub system_desktop_shortcut: bool,
    #[serde(default = "default_true")]
    pub system_tray: bool,
    #[serde(default = "default_true")]
    pub system_notifications: bool,
    #[serde(default)]
    pub wireguard_config_path: String,
    #[serde(default)]
    pub wireguard_enabled: bool,
    #[serde(default)]
    pub ai_enabled: bool,
    #[serde(default)]
    pub ai_allow_download: bool,
    #[serde(default)]
    pub ai_allow_modify: bool,
    #[serde(default)]
    pub ai_allow_upload: bool,
    #[serde(default)]
    pub ai_allow_mkdir: bool,
    #[serde(default)]
    pub ai_allow_delete: bool,
    #[serde(default)]
    pub ai_deny_paths: Vec<String>,
    #[serde(default = "default_true")]
    pub notify_downloads: bool,
    #[serde(default = "default_true")]
    pub notify_uploads: bool,
    #[serde(default = "default_true")]
    pub notify_sync: bool,
    #[serde(default = "default_true")]
    pub notify_errors: bool,
    #[serde(default)]
    pub android_tree_uri: Option<String>,
    #[serde(default = "default_update_repo")]
    pub update_repo: String,
    #[serde(default)]
    pub custom_roots: bool,
}

fn default_gallery_path() -> String {
    "Галерея".to_string()
}

fn default_diagnostics_path() -> String {
    "Diagnostics".to_string()
}

fn default_true() -> bool {
    true
}

fn default_zerotier_mode() -> String {
    if cfg!(target_os = "android") {
        "embedded".to_string()
    } else {
        "system".to_string()
    }
}

fn default_gallery_columns() -> u8 {
    3
}

fn default_file_name_scale() -> u8 {
    100
}

fn default_path_font_scale() -> u16 {
    100
}

fn default_file_view_mode() -> String {
    "list".to_string()
}

fn default_tree_font_scale() -> u8 {
    100
}

fn default_external_save_mode() -> String {
    "button".to_string()
}

pub fn normalize_theme_color(value: &str) -> String {
    let value = value.trim();
    if value.len() == 7
        && value.starts_with('#')
        && value[1..].chars().all(|ch| ch.is_ascii_hexdigit())
    {
        value.to_ascii_lowercase()
    } else {
        String::new()
    }
}

pub fn normalize_connection_mode(mode: &str) -> Option<&'static str> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "local" => Some("local"),
        "zerotier" => Some("zerotier"),
        "wireguard" => Some("wireguard"),
        _ => None,
    }
}

pub fn normalize_zerotier_mode(mode: &str) -> Option<&'static str> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "embedded" => Some("embedded"),
        "system" => Some("system"),
        _ => None,
    }
}

pub fn suggested_gallery_path(_ftps: &FtpsConfig) -> String {
    "Галерея".to_string()
}

fn default_update_repo() -> String {
    "kolygars-ui/zeronas".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            setup_complete: false,
            zerotier_network_id: String::new(),
            connection_mode: String::new(),
            zerotier_mode: default_zerotier_mode(),
            ftps: FtpsConfig::default(),
            browse_share: String::new(),
            stable_mode: true,
            trusted_certificates: Vec::new(),
            sync_jobs: Vec::new(),
            gallery_share: String::new(),
            remote_gallery_path: default_gallery_path(),
            gallery_enabled: true,
            gallery_columns: default_gallery_columns(),
            file_name_scale: default_file_name_scale(),
            path_font_scale: default_path_font_scale(),
            path_font_scale_v2: true,
            path_font_scale_v3: true,
            path_font_scale_v4: true,
            file_view_mode: default_file_view_mode(),
            tree_show_files: true,
            tree_font_scale: default_tree_font_scale(),
            theme_color: String::new(),
            external_documents: true,
            external_save_enabled: true,
            external_save_mode: default_external_save_mode(),
            download_dir: String::new(),
            diagnostics_path: default_diagnostics_path(),
            download_auto_save: true,
            download_keep_structure: true,
            system_install_dir: String::new(),
            system_autostart: false,
            system_start_menu: true,
            system_desktop_shortcut: false,
            system_tray: true,
            system_notifications: true,
            wireguard_config_path: String::new(),
            wireguard_enabled: false,
            ai_enabled: false,
            ai_allow_download: false,
            ai_allow_modify: false,
            ai_allow_upload: false,
            ai_allow_mkdir: false,
            ai_allow_delete: false,
            ai_deny_paths: Vec::new(),
            notify_downloads: true,
            notify_uploads: true,
            notify_sync: true,
            notify_errors: true,
            android_tree_uri: None,
            update_repo: default_update_repo(),
            custom_roots: false,
        }
    }
}

impl AppConfig {
    pub fn resolved_connection_mode(&self) -> &'static str {
        if let Some(mode) = normalize_connection_mode(&self.connection_mode) {
            return mode;
        }
        if self.wireguard_enabled {
            "wireguard"
        } else if !self.zerotier_network_id.trim().is_empty() {
            "zerotier"
        } else {
            "local"
        }
    }

    pub fn resolved_zerotier_mode(&self) -> &'static str {
        normalize_zerotier_mode(&self.zerotier_mode).unwrap_or_else(|| {
            if cfg!(target_os = "android") {
                "embedded"
            } else {
                "system"
            }
        })
    }

    pub fn load(dir: &Path) -> Self {
        let path = dir.join("config.json");
        if let Some(mut cfg) = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<AppConfig>(&bytes).ok())
        {
            cfg.normalize_root_model();
            // The path font scale base changed between releases (19px ->
            // 57px -> 19px -> 13.3px). Reset values saved with an older base once.
            let mut migrated = false;
            if !cfg.path_font_scale_v2 || !cfg.path_font_scale_v3 || !cfg.path_font_scale_v4 {
                cfg.path_font_scale = default_path_font_scale();
                cfg.path_font_scale_v2 = true;
                cfg.path_font_scale_v3 = true;
                cfg.path_font_scale_v4 = true;
                migrated = true;
            }
            if migrated {
                let _ = cfg.save(dir);
            }
            return cfg;
        }
        // First launch of ZeroNAS: import an existing ZeroSMB configuration
        // without modifying it. SMB host/user credentials stay the same;
        // only the transport changes to FTPS with automatic TLS mode.
        #[cfg(not(target_os = "android"))]
        if let Some((mut cfg, password)) = migrate_legacy_config(dir) {
            cfg.normalize_root_model();
            cfg.path_font_scale = default_path_font_scale();
            cfg.path_font_scale_v2 = true;
            cfg.path_font_scale_v3 = true;
            cfg.path_font_scale_v4 = true;
            if cfg.save(dir).is_ok() {
                if let Some(password) = password {
                    let _ = save_password(dir, &cfg.ftps, &password);
                }
                log::info!("ZeroNAS: настройки ZeroSMB перенесены в новый профиль");
                return cfg;
            }
        }
        Self::default()
    }

    /// Converts settings from the old "share as root" model to the FTPS server
    /// root model. Paths in gallery and sync jobs become full paths from the
    /// server root; legacy share fields are cleared. Safe to call repeatedly.
    fn normalize_root_model(&mut self) {
        let browse = self.browse_share.trim().to_string();
        let gallery = self.gallery_share.trim().to_string();
        let prefix = if gallery.is_empty() { browse } else { gallery };
        let current_gallery = self.remote_gallery_path.trim().to_string();
        let base = if current_gallery.is_empty() {
            default_gallery_path()
        } else {
            current_gallery
        };
        self.remote_gallery_path = join_root_path(&prefix, &base);
        self.browse_share.clear();
        self.gallery_share.clear();
        self.ftps.share.clear();
        self.ftps.base_path.clear();
        for job in &mut self.sync_jobs {
            let share = job.share.trim().to_string();
            job.remote_path = join_root_path(&share, &job.remote_path);
            job.share.clear();
        }
    }

    pub fn save(&self, dir: &Path) -> AppResult<()> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("config.json");
        let tmp = dir.join("config.json.tmp");
        let bytes = serde_json::to_vec_pretty(self)?;
        std::fs::write(&tmp, &bytes)?;
        restrict_permissions(&tmp);
        std::fs::rename(&tmp, &path)?;
        restrict_permissions(&path);
        Ok(())
    }
}

fn join_root_path(prefix: &str, path: &str) -> String {
    let prefix = crate::ftps_service::normalize_rel(prefix);
    let path = crate::ftps_service::normalize_rel(path);
    if prefix.is_empty() {
        return path;
    }
    let prefix_lower = prefix.to_ascii_lowercase();
    let path_lower = path.to_ascii_lowercase();
    if path_lower == prefix_lower || path_lower.starts_with(&format!("{prefix_lower}/")) {
        return path;
    }
    crate::ftps_service::normalize_rel(&format!("{prefix}/{path}"))
}

#[cfg(not(target_os = "android"))]
fn migrate_legacy_config(dir: &Path) -> Option<(AppConfig, Option<String>)> {
    let legacy_dir = dir.parent()?.join("com.zerosmb.app");
    if legacy_dir == dir {
        return None;
    }
    let raw = std::fs::read(legacy_dir.join("config.json")).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    let cfg = migrate_legacy_value(value)?;
    let mut password = None;
    let account = format!("{}|{}@{}", cfg.ftps.domain, cfg.ftps.username, cfg.ftps.host);
    if let Ok(entry) = keyring::Entry::new("ZeroSMB", &account) {
        if let Ok(value) = entry.get_password() {
            if !value.is_empty() {
                password = Some(value);
            }
        }
    }
    if password.is_none() {
        if let Ok(bytes) = std::fs::read(legacy_dir.join("secrets.json")) {
            if let Ok(file) = serde_json::from_slice::<SecretsFile>(&bytes) {
                if !file.password.is_empty() {
                    password = Some(file.password);
                }
            }
        }
    }
    Some((cfg, password))
}

#[cfg(not(target_os = "android"))]
fn migrate_legacy_value(mut value: serde_json::Value) -> Option<AppConfig> {
    let object = value.as_object_mut()?;
    let smb = object.remove("smb")?.as_object()?.clone();
    let text = |key: &str| {
        smb.get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let ftps = serde_json::json!({
        "host": text("host"),
        "share": text("share"),
        "port": 21,
        "tlsMode": "auto",
        "domain": text("domain"),
        "username": text("username"),
        "basePath": text("basePath"),
    });
    object.insert("ftps".to_string(), ftps);
    if let Some(stable) = object.remove("smbStableMode") {
        object.insert("stableMode".to_string(), stable);
    }
    object.insert(
        "updateRepo".to_string(),
        serde_json::Value::String("kolygars-ui/zeronas".to_string()),
    );
    let mut cfg = serde_json::from_value::<AppConfig>(value).ok()?;
    cfg.normalize_root_model();
    Some(cfg)
}

fn restrict_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn secrets_path(dir: &Path) -> PathBuf {
    dir.join("secrets.json")
}

#[derive(Serialize, Deserialize)]
struct SecretsFile {
    password: String,
}

pub fn load_password(dir: &Path, ftps: &FtpsConfig) -> Option<String> {
    #[cfg(not(target_os = "android"))]
    {
        let current = ftps.account();
        if let Ok(entry) = keyring::Entry::new("ZeroNAS", &current) {
            if let Ok(password) = entry.get_password() {
                if !password.is_empty() {
                    return Some(password);
                }
            }
        }
    }

    let bytes = std::fs::read(secrets_path(dir)).ok()?;
    let file: SecretsFile = serde_json::from_slice(&bytes).ok()?;
    if file.password.is_empty() {
        None
    } else {
        Some(file.password)
    }
}

pub fn save_password(dir: &Path, ftps: &FtpsConfig, password: &str) -> AppResult<()> {
    #[cfg(not(target_os = "android"))]
    {
        if let Ok(entry) = keyring::Entry::new("ZeroNAS", &ftps.account()) {
            if entry.set_password(password).is_ok() {
                let _ = std::fs::remove_file(secrets_path(dir));
                return Ok(());
            }
        }
    }

    std::fs::create_dir_all(dir)?;
    let path = secrets_path(dir);
    let tmp = dir.join("secrets.json.tmp");
    let bytes = serde_json::to_vec(&SecretsFile {
        password: password.to_string(),
    })?;
    std::fs::write(&tmp, &bytes)?;
    restrict_permissions(&tmp);
    std::fs::rename(&tmp, &path)?;
    restrict_permissions(&path);
    Ok(())
}

pub fn clear_password(dir: &Path, ftps: &FtpsConfig) {
    #[cfg(not(target_os = "android"))]
    {
        if let Ok(entry) = keyring::Entry::new("ZeroNAS", &ftps.account()) {
            let _ = entry.delete_credential();
        }
    }
    let _ = std::fs::remove_file(secrets_path(dir));
}

pub fn config_dir(app: &tauri::AppHandle) -> AppResult<PathBuf> {
    use tauri::Manager;
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| AppError::msg(format!("Не удалось получить каталог настроек: {e}")))?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;

    #[test]
    fn migrates_legacy_smb_settings_to_ftps() {
        let legacy = serde_json::json!({
            "setupComplete": true,
            "zerotierNetworkId": "abcdef0123456789",
            "connectionMode": "zerotier",
            "smb": {
                "host": "nas.local",
                "share": "Save",
                "port": 445,
                "domain": "HOME",
                "username": "user",
                "basePath": "Files"
            },
            "smbStableMode": false,
            "browseShare": "Save",
            "galleryShare": "",
            "remoteGalleryPath": "Gallery",
            "syncJobs": [{
                "id": "job-1",
                "label": "Backup",
                "source": { "kind": "localPath", "value": "C:/Backup" },
                "share": "Save",
                "remotePath": "Backup",
                "mode": "upload_manual",
                "intervalMinutes": 15,
                "deleteEnabled": false,
                "lastSync": 0
            }],
            "updateRepo": "kolygars-ui/zerosmb-releases"
        });
        let cfg = migrate_legacy_value(legacy).expect("legacy config should migrate");
        assert!(cfg.setup_complete);
        assert_eq!(cfg.ftps.host, "nas.local");
        assert!(cfg.ftps.share.is_empty());
        assert!(cfg.ftps.base_path.is_empty());
        assert_eq!(cfg.ftps.username, "user");
        assert_eq!(cfg.ftps.domain, "HOME");
        assert_eq!(cfg.ftps.port, 21);
        assert_eq!(cfg.ftps.tls_mode, "auto");
        assert!(!cfg.stable_mode);
        assert_eq!(cfg.remote_gallery_path, "Save/Gallery");
        assert!(cfg.browse_share.is_empty());
        assert!(cfg.gallery_share.is_empty());
        assert_eq!(cfg.sync_jobs.len(), 1);
        assert_eq!(cfg.sync_jobs[0].remote_path, "Save/Backup");
        assert!(cfg.sync_jobs[0].share.is_empty());
        assert_eq!(cfg.update_repo, "kolygars-ui/zeronas");
    }

    #[test]
    fn root_model_path_folding_is_idempotent() {
        let mut cfg = AppConfig::default();
        cfg.browse_share = "Save".to_string();
        cfg.remote_gallery_path = "Photos/Галерея".to_string();
        cfg.normalize_root_model();
        assert_eq!(cfg.remote_gallery_path, "Save/Photos/Галерея");
        cfg.remote_gallery_path = "Save/Photos/Галерея".to_string();
        cfg.normalize_root_model();
        assert_eq!(cfg.remote_gallery_path, "Save/Photos/Галерея");
    }
}
