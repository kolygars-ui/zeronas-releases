use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const LOG_FILE_NAME: &str = "zeronas-processes.log";
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub id: String,
    pub timestamp: i64,
    pub kind: String,
    pub status: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub destination: String,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub files: usize,
    #[serde(default)]
    pub error: String,
}

#[derive(Clone, Debug)]
pub struct LogEvent {
    pub kind: String,
    pub status: String,
    pub title: String,
    pub description: String,
    pub source: String,
    pub destination: String,
    pub bytes: u64,
    pub files: usize,
    pub error: String,
}

impl LogEvent {
    pub fn new(kind: &str, status: &str, title: impl Into<String>) -> Self {
        Self {
            kind: kind.to_string(),
            status: status.to_string(),
            title: title.into(),
            description: String::new(),
            source: String::new(),
            destination: String::new(),
            bytes: 0,
            files: 0,
            error: String::new(),
        }
    }

    pub fn description(mut self, value: impl Into<String>) -> Self {
        self.description = value.into();
        self
    }

    pub fn source(mut self, value: impl Into<String>) -> Self {
        self.source = value.into();
        self
    }

    pub fn destination(mut self, value: impl Into<String>) -> Self {
        self.destination = value.into();
        self
    }

    pub fn bytes(mut self, value: u64) -> Self {
        self.bytes = value;
        self
    }

    pub fn files(mut self, value: usize) -> Self {
        self.files = value;
        self
    }

    pub fn error(mut self, value: impl Into<String>) -> Self {
        self.error = value.into();
        self
    }
}

pub struct ProcessLogger {
    path: Mutex<Option<PathBuf>>,
    write_lock: Mutex<()>,
}

impl ProcessLogger {
    pub fn new() -> Self {
        Self {
            path: Mutex::new(None),
            write_lock: Mutex::new(()),
        }
    }

    /// Chooses the process log file. On desktop it is stored next to the
    /// executable as requested; if that location is not writable, it falls
    /// back to the application data directory.
    pub fn configure(&self, data_dir: &Path) -> PathBuf {
        let mut candidates = Vec::new();
        if !cfg!(target_os = "android") {
            if let Ok(exe) = std::env::current_exe() {
                if let Some(parent) = exe.parent() {
                    candidates.push(parent.join(LOG_FILE_NAME));
                }
            }
        }
        candidates.push(data_dir.join(LOG_FILE_NAME));
        candidates.push(std::env::temp_dir().join(LOG_FILE_NAME));
        for candidate in candidates {
            if can_open(&candidate) {
                if let Ok(mut guard) = self.path.lock() {
                    *guard = Some(candidate.clone());
                }
                return candidate;
            }
        }
        let fallback = data_dir.join(LOG_FILE_NAME);
        if let Ok(mut guard) = self.path.lock() {
            *guard = Some(fallback.clone());
        }
        fallback
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.path.lock().ok().and_then(|guard| guard.clone())
    }

    pub fn path_string(&self) -> String {
        self.path()
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    pub fn record(&self, event: LogEvent) {
        let Some(path) = self.path() else {
            return;
        };
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        let entry = LogEntry {
            id: uuid::Uuid::new_v4().to_string(),
            timestamp,
            kind: event.kind,
            status: event.status,
            title: event.title,
            description: event.description,
            source: event.source,
            destination: event.destination,
            bytes: event.bytes,
            files: event.files,
            error: event.error,
        };
        let _guard = self.write_lock.lock();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        rotate_if_needed(&path);
        let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
            log::warn!("Не удалось открыть файл логов процессов: {}", path.display());
            return;
        };
        match serde_json::to_string(&entry) {
            Ok(line) => {
                if writeln!(file, "{line}").is_err() {
                    log::warn!("Не удалось записать лог процесса в {}", path.display());
                }
            }
            Err(error) => log::warn!("Не удалось сериализовать запись лога: {error}"),
        }
    }

    pub fn list(&self, limit: usize) -> AppResult<Vec<LogEntry>> {
        let Some(path) = self.path() else {
            return Ok(Vec::new());
        };
        let Ok(file) = std::fs::File::open(&path) else {
            return Ok(Vec::new());
        };
        let mut entries = Vec::new();
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Ok(entry) = serde_json::from_str::<LogEntry>(line) {
                entries.push(entry);
            }
        }
        entries.reverse();
        entries.truncate(limit.max(1));
        Ok(entries)
    }

    pub fn clear(&self) -> AppResult<()> {
        let Some(path) = self.path() else {
            return Ok(());
        };
        let _guard = self.write_lock.lock();
        if path.exists() {
            std::fs::write(&path, b"").map_err(|error| {
                AppError::msg(format!("Не удалось очистить {}: {error}", path.display()))
            })?;
        }
        Ok(())
    }
}

fn can_open(path: &Path) -> bool {
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    OpenOptions::new().create(true).append(true).open(path).is_ok()
}

fn rotate_if_needed(path: &Path) {
    let too_big = std::fs::metadata(path)
        .map(|metadata| metadata.len() > MAX_LOG_BYTES)
        .unwrap_or(false);
    if !too_big {
        return;
    }
    let backup = path.with_extension("log.old");
    let _ = std::fs::remove_file(&backup);
    let _ = std::fs::rename(path, backup);
}
