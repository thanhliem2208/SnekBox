use thiserror::Error;

#[derive(Debug, Error)]
pub enum SnekBoxError {
    #[error("{0}")]
    Validation(String),
    #[error("Lỗi truy xuất tệp: {0}")]
    Io(#[from] std::io::Error),
    #[error("Lỗi dữ liệu JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Không tìm thấy: {0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Service(String),
    #[error("{0}")]
    Process(String),
    #[error("{0}")]
    Security(String),
    #[error("{0}")]
    Storage(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, SnekBoxError>;
