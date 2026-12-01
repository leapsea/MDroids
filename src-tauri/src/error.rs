//! 统一错误类型：所有 command 返回 `AppResult<T>`，序列化为字符串交给前端展示。

use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("ADB: {0}")]
    Adb(String),
    #[error("IO: {0}")]
    Io(#[from] std::io::Error),
    #[error("数据库: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("网络: {0}")]
    Http(#[from] reqwest::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Tauri: {0}")]
    Tauri(#[from] tauri::Error),
    #[error("解压: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("图像: {0}")]
    Image(#[from] image::ImageError),
    #[error("超时: {0}")]
    Timeout(String),
    #[error("{0}")]
    Msg(String),
}

impl AppError {
    pub fn msg(s: impl Into<String>) -> Self {
        Self::Msg(s.into())
    }
}

impl From<tokio::task::JoinError> for AppError {
    fn from(e: tokio::task::JoinError) -> Self {
        Self::Msg(format!("后台任务失败: {e}"))
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;

/// 给 future 套超时，并转成统一错误。
pub async fn with_timeout<T>(
    secs: u64,
    what: &str,
    fut: impl std::future::Future<Output = AppResult<T>>,
) -> AppResult<T> {
    match tokio::time::timeout(std::time::Duration::from_secs(secs), fut).await {
        Ok(r) => r,
        Err(_) => Err(AppError::Timeout(what.to_string())),
    }
}
