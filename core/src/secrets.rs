use crate::error::{CoreError, Result};

const SERVICE_NAME: &str = "hu.atiratolo.desktop";
const GEMINI_API_KEY_USER: &str = "gemini_api_key";
const VERTEX_TOKEN_USER: &str = "vertex_access_token";
const NOTION_TOKEN_USER: &str = "notion_api_token";

#[derive(Debug, Clone, Default)]
pub struct SecretStore;

impl SecretStore {
    pub fn new() -> Self {
        Self
    }

    pub fn set_gemini_api_key(&self, key: &str) -> Result<()> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "Az API-kulcs nem lehet üres.".into(),
            ));
        }
        let entry = keyring::Entry::new(SERVICE_NAME, GEMINI_API_KEY_USER)
            .map_err(|e| CoreError::Keyring(e.to_string()))?;
        entry
            .set_password(trimmed)
            .map_err(|e| CoreError::Keyring(e.to_string()))
    }

    pub fn get_gemini_api_key(&self) -> Result<Option<String>> {
        if let Ok(env_key) = std::env::var("GEMINI_API_KEY") {
            if !env_key.trim().is_empty() {
                return Ok(Some(env_key.trim().to_string()));
            }
        }
        let entry = keyring::Entry::new(SERVICE_NAME, GEMINI_API_KEY_USER)
            .map_err(|e| CoreError::Keyring(e.to_string()))?;
        match entry.get_password() {
            Ok(val) if !val.trim().is_empty() => Ok(Some(val)),
            Ok(_) => Ok(None),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(CoreError::Keyring(e.to_string())),
        }
    }

    pub fn has_gemini_api_key(&self) -> bool {
        self.get_gemini_api_key().ok().flatten().is_some()
    }

    pub fn delete_gemini_api_key(&self) -> Result<()> {
        let entry = keyring::Entry::new(SERVICE_NAME, GEMINI_API_KEY_USER)
            .map_err(|e| CoreError::Keyring(e.to_string()))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(CoreError::Keyring(e.to_string())),
        }
    }

    pub fn set_vertex_token(&self, token: &str) -> Result<()> {
        let entry = keyring::Entry::new(SERVICE_NAME, VERTEX_TOKEN_USER)
            .map_err(|e| CoreError::Keyring(e.to_string()))?;
        entry
            .set_password(token.trim())
            .map_err(|e| CoreError::Keyring(e.to_string()))
    }

    pub fn get_vertex_token(&self) -> Result<Option<String>> {
        if let Ok(tok) = std::env::var("VERTEX_ACCESS_TOKEN") {
            if !tok.trim().is_empty() {
                return Ok(Some(tok.trim().to_string()));
            }
        }
        let entry = keyring::Entry::new(SERVICE_NAME, VERTEX_TOKEN_USER)
            .map_err(|e| CoreError::Keyring(e.to_string()))?;
        match entry.get_password() {
            Ok(val) if !val.trim().is_empty() => Ok(Some(val)),
            Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(CoreError::Keyring(e.to_string())),
        }
    }

    pub fn set_notion_token(&self, token: &str) -> Result<()> {
        let entry = keyring::Entry::new(SERVICE_NAME, NOTION_TOKEN_USER)
            .map_err(|e| CoreError::Keyring(e.to_string()))?;
        entry
            .set_password(token.trim())
            .map_err(|e| CoreError::Keyring(e.to_string()))
    }

    pub fn get_notion_token(&self) -> Result<Option<String>> {
        let entry = keyring::Entry::new(SERVICE_NAME, NOTION_TOKEN_USER)
            .map_err(|e| CoreError::Keyring(e.to_string()))?;
        match entry.get_password() {
            Ok(val) if !val.trim().is_empty() => Ok(Some(val)),
            Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(CoreError::Keyring(e.to_string())),
        }
    }
}
