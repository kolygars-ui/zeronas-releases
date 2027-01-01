use crate::config::CertificateInfo;
use serde::Serialize;

pub const CERTIFICATE_ERROR_PREFIX: &str = "ZERONAS_CERT_UNTRUSTED:";

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("FTPS: {0}")]
    Ftp(String),
    #[error(
        "FTPS: сертификат сервера не доверен. Подтвердите доверие к сертификату в окне проверки подключения."
    )]
    Certificate(Box<CertificateInfo>),
    #[error("IO: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("HTTP: {0}")]
    Http(#[from] http::Error),
    #[error("{0}")]
    Msg(String),
}

impl AppError {
    pub fn msg(message: impl Into<String>) -> Self {
        Self::Msg(message.into())
    }

    pub fn certificate(info: CertificateInfo) -> Self {
        Self::Certificate(Box::new(info))
    }
}

impl From<suppaftp::FtpError> for AppError {
    fn from(error: suppaftp::FtpError) -> Self {
        Self::Ftp(error.to_string())
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::Certificate(info) => {
                let payload = serde_json::to_string(info.as_ref()).unwrap_or_default();
                serializer.serialize_str(&format!("{CERTIFICATE_ERROR_PREFIX}{payload}"))
            }
            _ => serializer.serialize_str(&self.to_string()),
        }
    }
}

impl From<String> for AppError {
    fn from(value: String) -> Self {
        Self::Msg(value)
    }
}

impl From<&str> for AppError {
    fn from(value: &str) -> Self {
        Self::Msg(value.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;
