use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("Adatbázis hiba: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("I/O hiba: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON hiba: {0}")]
    Json(#[from] serde_json::Error),

    #[error("HTTP hiba: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Hangfeldolgozási hiba: {0}")]
    Audio(String),

    #[error("FFmpeg/FFprobe nem található vagy hibát adott: {0}")]
    Ffmpeg(String),

    #[error("API hitelesítési hiba: {0}")]
    Auth(String),

    #[error("Kvóta vagy rate limit hiba (újrapróbálás {retry_after_secs:?} mp múlva): {message}")]
    RateLimit {
        message: String,
        retry_after_secs: Option<u64>,
    },

    #[error("Költségplafon elérve: {0}")]
    CostCapExceeded(String),

    #[error("Biztonsági vagy tartalmi blokkolás ({reason}): {message}")]
    SafetyBlocked { reason: String, message: String },

    #[error("Csonka vagy érvénytelen modell-kimenet: {0}")]
    InvalidModelOutput(String),

    #[error("A művelet megszakítva")]
    Cancelled,

    #[error("A feladat szüneteltetve: {0}")]
    Paused(String),

    #[error("Nem található: {0}")]
    NotFound(String),

    #[error("Érvénytelen bemenet: {0}")]
    InvalidInput(String),

    #[error("Kulcstartó hiba: {0}")]
    Keyring(String),

    #[error("Külső eszköz hiba: {0}")]
    ExternalTool(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;
