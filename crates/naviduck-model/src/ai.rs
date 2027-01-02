//! Pure AI Assistant data models: assistant profiles, encrypted API key helpers,
//! chat threads, and custom AI actions (`110-ai-assistant.md`). Zero GPUI dependencies.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::crypto::{CryptoError, Key, Secret};
use crate::json_store::JsonStore;
use crate::migration::CURRENT_VERSION;
use crate::object::ObjectKind;
use crate::paths;
use crate::queries::encode_segment;

/// Wire protocol family used by an AI provider adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiWireProtocol {
    OpenAiCompatible,
    Anthropic,
    GoogleGemini,
}

/// Supported built-in AI provider presets plus generic OpenAI-compatible endpoints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiProviderKind {
    #[default]
    OpenAi,
    Gemini,
    DeepSeek,
    Ollama,
    Grok,
    Anthropic,
    Qwen,
    Doubao,
    Kimi,
    LmStudio,
    CustomOpenAi,
}

impl AiProviderKind {
    pub const ALL: &'static [Self] = &[
        Self::OpenAi,
        Self::Gemini,
        Self::DeepSeek,
        Self::Ollama,
        Self::Grok,
        Self::Anthropic,
        Self::Qwen,
        Self::Doubao,
        Self::Kimi,
        Self::LmStudio,
        Self::CustomOpenAi,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Gemini => "gemini",
            Self::DeepSeek => "deepseek",
            Self::Ollama => "ollama",
            Self::Grok => "grok",
            Self::Anthropic => "anthropic",
            Self::Qwen => "qwen",
            Self::Doubao => "doubao",
            Self::Kimi => "kimi",
            Self::LmStudio => "lm_studio",
            Self::CustomOpenAi => "custom_openai",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.id() == id)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI ChatGPT",
            Self::Gemini => "Google Gemini",
            Self::DeepSeek => "DeepSeek",
            Self::Ollama => "Ollama",
            Self::Grok => "xAI Grok",
            Self::Anthropic => "Anthropic Claude",
            Self::Qwen => "Alibaba Qwen",
            Self::Doubao => "ByteDance Doubao",
            Self::Kimi => "Moonshot Kimi",
            Self::LmStudio => "LM Studio",
            Self::CustomOpenAi => "OpenAI Compatible",
        }
    }

    pub fn wire_protocol(self) -> AiWireProtocol {
        match self {
            Self::Anthropic => AiWireProtocol::Anthropic,
            Self::Gemini => AiWireProtocol::GoogleGemini,
            _ => AiWireProtocol::OpenAiCompatible,
        }
    }

    pub fn default_host(self) -> &'static str {
        match self {
            Self::OpenAi => "https://api.openai.com/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta",
            Self::DeepSeek => "https://api.deepseek.com/v1",
            Self::Ollama => "http://localhost:11434/v1",
            Self::Grok => "https://api.x.ai/v1",
            Self::Anthropic => "https://api.anthropic.com/v1",
            Self::Qwen => "https://dashscope.aliyuncs.com/compatible-mode/v1",
            Self::Doubao => "https://ark.cn-beijing.volces.com/api/v3",
            Self::Kimi => "https://api.moonshot.cn/v1",
            Self::LmStudio => "http://localhost:1234/v1",
            Self::CustomOpenAi => "",
        }
    }

    pub fn requires_api_key(self) -> bool {
        !matches!(self, Self::Ollama | Self::LmStudio | Self::CustomOpenAi)
    }

    pub fn suggested_models(self) -> &'static [&'static str] {
        match self {
            Self::OpenAi => &["gpt-4.1", "gpt-4.1-mini", "gpt-4o", "o4-mini"],
            Self::Gemini => &["gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.0-flash"],
            Self::DeepSeek => &["deepseek-chat", "deepseek-reasoner"],
            Self::Ollama => &[
                "qwen2.5-coder:latest",
                "llama3.2:latest",
                "deepseek-r1:latest",
            ],
            Self::Grok => &["grok-3", "grok-3-mini"],
            Self::Anthropic => &[
                "claude-sonnet-4-20250514",
                "claude-3-7-sonnet-latest",
                "claude-3-5-haiku-latest",
            ],
            Self::Qwen => &["qwen-plus", "qwen-max", "qwen-coder-plus"],
            Self::Doubao => &["doubao-1-5-pro-32k-250115", "doubao-pro-32k"],
            Self::Kimi => &["moonshot-v1-8k", "moonshot-v1-32k", "kimi-k2-0711-preview"],
            Self::LmStudio => &["local-model"],
            Self::CustomOpenAi => &[],
        }
    }
}

pub fn new_assistant_id() -> String {
    format!("ai-{}", Uuid::new_v4().simple())
}

pub fn new_chat_id() -> String {
    format!("chat-{}", Uuid::new_v4().simple())
}

pub fn new_action_id() -> String {
    format!("action-{}", Uuid::new_v4().simple())
}

fn default_version() -> u32 {
    CURRENT_VERSION
}

fn default_temperature() -> f32 {
    0.7
}

fn default_true() -> bool {
    true
}

/// One configured AI assistant profile stored in `ai.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiAssistantProfile {
    pub id: String,
    pub name: String,
    pub provider: AiProviderKind,
    /// Blank uses `provider.default_host()`.
    pub api_host: String,
    /// Encrypted via `Key::encrypt` with AAD `ai/{id}/api_key`.
    pub api_key: Option<Secret>,
    pub model: String,
    pub max_tokens: Option<u32>,
    pub use_temperature: bool,
    pub temperature: f32,
    pub instructions: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for AiAssistantProfile {
    fn default() -> Self {
        Self {
            id: new_assistant_id(),
            name: String::new(),
            provider: AiProviderKind::OpenAi,
            api_host: String::new(),
            api_key: None,
            model: String::new(),
            max_tokens: None,
            use_temperature: false,
            temperature: default_temperature(),
            instructions: String::new(),
            extra: Map::new(),
        }
    }
}

impl AiAssistantProfile {
    pub fn new_for_provider(provider: AiProviderKind, name: impl Into<String>) -> Self {
        let model = provider
            .suggested_models()
            .first()
            .copied()
            .unwrap_or_default()
            .to_string();
        Self {
            id: new_assistant_id(),
            name: name.into(),
            provider,
            api_host: String::new(),
            api_key: None,
            model,
            max_tokens: None,
            use_temperature: false,
            temperature: default_temperature(),
            instructions: String::new(),
            extra: Map::new(),
        }
    }

    pub fn effective_host(&self) -> &str {
        let trimmed = self.api_host.trim();
        if trimmed.is_empty() {
            self.provider.default_host()
        } else {
            trimmed
        }
    }
}

/// Top-level `ai.json` configuration file (`version = 1`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfigFile {
    #[serde(default = "default_version")]
    pub version: u32,
    pub assistants: Vec<AiAssistantProfile>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for AiConfigFile {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            assistants: Vec::new(),
            extra: Map::new(),
        }
    }
}

impl AiConfigFile {
    pub fn api_key_aad(assistant_id: &str) -> String {
        format!("ai/{assistant_id}/api_key")
    }

    pub fn get(&self, id: &str) -> Option<&AiAssistantProfile> {
        self.assistants.iter().find(|a| a.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut AiAssistantProfile> {
        self.assistants.iter_mut().find(|a| a.id == id)
    }

    pub fn reveal_api_key(&self, id: &str, key: &Key) -> Result<Option<String>, CryptoError> {
        let Some(assistant) = self.get(id) else {
            return Ok(None);
        };
        let Some(secret) = &assistant.api_key else {
            return Ok(None);
        };
        key.decrypt(&Self::api_key_aad(id), secret).map(Some)
    }

    pub fn set_api_key(&mut self, id: &str, plain: Option<&str>, key: &Key) -> bool {
        let Some(assistant) = self.get_mut(id) else {
            return false;
        };
        assistant.api_key = plain
            .filter(|s| !s.is_empty())
            .map(|s| key.encrypt(&Self::api_key_aad(id), s));
        true
    }

    /// Re-encrypts every assistant's API key from `old` to `new`.
    /// Unreadable ciphertexts are cleared and their assistant names are returned.
    pub fn rekey(&mut self, old: &Key, new: &Key) -> Vec<String> {
        let mut cleared = Vec::new();
        for assistant in &mut self.assistants {
            let Some(secret) = assistant.api_key.take() else {
                continue;
            };
            let aad = Self::api_key_aad(&assistant.id);
            match old.decrypt(&aad, &secret) {
                Ok(plain) => {
                    assistant.api_key = Some(new.encrypt(&aad, &plain));
                }
                Err(_) => {
                    let label = if assistant.name.trim().is_empty() {
                        assistant.id.clone()
                    } else {
                        assistant.name.clone()
                    };
                    cleared.push(label);
                }
            }
        }
        cleared
    }

    pub fn has_any_encrypted_key(&self) -> bool {
        self.assistants.iter().any(|a| a.api_key.is_some())
    }

    pub fn load(path: &Path) -> Self {
        JsonStore::new(path).load()
    }

    pub fn save_atomic(&self, path: &Path) -> io::Result<()> {
        JsonStore::new(path).save(self)
    }
}

/// Attached schema/object selection reference saved on a chat thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttachedSchemaRef {
    pub connection_id: String,
    pub database: String,
    pub schema: Option<String>,
    pub objects: Vec<(ObjectKind, String)>,
    #[serde(default = "default_true")]
    pub include_field_types: bool,
    #[serde(default = "default_true")]
    pub include_foreign_keys: bool,
    #[serde(default = "default_true")]
    pub include_primary_keys: bool,
}

impl Default for AttachedSchemaRef {
    fn default() -> Self {
        Self {
            connection_id: String::new(),
            database: String::new(),
            schema: None,
            objects: Vec::new(),
            include_field_types: true,
            include_foreign_keys: true,
            include_primary_keys: true,
        }
    }
}

/// Reference to an open editor tab attached as context to a chat thread.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttachedTabRef {
    pub tab_id: String,
    pub title: String,
    pub kind: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMessageRole {
    SystemSummary,
    #[default]
    User,
    Assistant,
}

/// Side-by-side comparison reply from another assistant on the same prompt.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiCompareReply {
    pub assistant_id: String,
    pub assistant_name: String,
    pub model: String,
    pub content: String,
    pub error: Option<String>,
}

/// One message in an [`AiChatThread`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiMessage {
    pub id: String,
    pub role: AiMessageRole,
    pub content: String,
    pub assistant_id: Option<String>,
    pub assistant_name: Option<String>,
    pub model: Option<String>,
    pub created_at: String,
    pub compacted: bool,
    pub comparisons: Vec<AiCompareReply>,
}

/// Persisted chat conversation stored under `<config_dir>/ai_chats/<chat_id>.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiChatThread {
    #[serde(default = "default_version")]
    pub version: u32,
    pub id: String,
    pub title: String,
    pub assistant_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub attached_schemas: Vec<AttachedSchemaRef>,
    pub attached_tabs: Vec<AttachedTabRef>,
    pub messages: Vec<AiMessage>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for AiChatThread {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            id: new_chat_id(),
            title: String::new(),
            assistant_id: None,
            created_at: String::new(),
            updated_at: String::new(),
            attached_schemas: Vec::new(),
            attached_tabs: Vec::new(),
            messages: Vec::new(),
            extra: Map::new(),
        }
    }
}

pub fn chats_dir() -> PathBuf {
    chats_dir_in(&paths::config_dir())
}

pub fn chats_dir_in(root: &Path) -> PathBuf {
    root.join("ai_chats")
}

pub fn chat_path_in(root: &Path, chat_id: &str) -> PathBuf {
    chats_dir_in(root).join(format!("{}.json", encode_segment(chat_id)))
}

pub fn list_chats_in(root: &Path) -> Vec<AiChatThread> {
    let dir = chats_dir_in(root);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut threads = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Some(thread) = JsonStore::new(&path).load_optional::<AiChatThread>() {
            threads.push(thread);
        }
    }
    threads.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    threads
}

pub fn read_chat_in(root: &Path, chat_id: &str) -> Option<AiChatThread> {
    JsonStore::new(chat_path_in(root, chat_id)).load_optional()
}

pub fn write_chat_atomic_in(root: &Path, thread: &AiChatThread) -> io::Result<()> {
    JsonStore::new(chat_path_in(root, &thread.id)).save(thread)
}

pub fn delete_chat_in(root: &Path, chat_id: &str) -> io::Result<()> {
    let path = chat_path_in(root, chat_id);
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Output mode for a custom Ask AI action (`AIAssistantQueryDesignCustomModule`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiActionOutputFormat {
    #[default]
    Code,
    NaturalLanguage,
}

/// User-defined Ask AI prompt preset saved in `ai_actions.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomAiAction {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub output_format: AiActionOutputFormat,
    #[serde(default = "default_true")]
    pub include_selected_text: bool,
    pub include_all_text: bool,
    #[serde(default = "default_true")]
    pub include_current_schema: bool,
    #[serde(default = "default_true")]
    pub include_server_version: bool,
    pub pinned: bool,
}

impl Default for CustomAiAction {
    fn default() -> Self {
        Self {
            id: new_action_id(),
            name: String::new(),
            prompt: String::new(),
            output_format: AiActionOutputFormat::Code,
            include_selected_text: true,
            include_all_text: false,
            include_current_schema: true,
            include_server_version: true,
            pinned: false,
        }
    }
}

/// Top-level `ai_actions.json` configuration file (`version = 1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiActionsFile {
    #[serde(default = "default_version")]
    pub version: u32,
    pub actions: Vec<CustomAiAction>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for AiActionsFile {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            actions: Vec::new(),
            extra: Map::new(),
        }
    }
}

impl AiActionsFile {
    pub fn load(path: &Path) -> Self {
        JsonStore::new(path).load()
    }

    pub fn save_atomic(&self, path: &Path) -> io::Result<()> {
        JsonStore::new(path).save(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_config_encrypts_reveals_and_rekeys_api_keys_with_aad_isolation() {
        let old = Key::random();
        let new = Key::random();
        let mut first = AiAssistantProfile::new_for_provider(AiProviderKind::OpenAi, "Primary");
        first.id = "ai-1".into();
        let mut second =
            AiAssistantProfile::new_for_provider(AiProviderKind::Anthropic, "Secondary");
        second.id = "ai-2".into();

        let mut cfg = AiConfigFile {
            version: 1,
            assistants: vec![first, second],
            extra: Map::new(),
        };
        assert!(cfg.set_api_key("ai-1", Some("sk-secret-1"), &old));
        // Encrypt a stale key for ai-2 using a completely different key so rekey drops it.
        let lost = Key::random();
        assert!(cfg.set_api_key("ai-2", Some("sk-lost"), &lost));

        assert_eq!(
            cfg.reveal_api_key("ai-1", &old).unwrap().as_deref(),
            Some("sk-secret-1")
        );

        // Swapping ciphertext between assistants must fail decryption because AAD binds id.
        let stolen = cfg.assistants[0].api_key.clone().unwrap();
        assert!(
            old.decrypt(&AiConfigFile::api_key_aad("ai-2"), &stolen)
                .is_err()
        );

        let dropped = cfg.rekey(&old, &new);
        assert_eq!(dropped, vec!["Secondary".to_string()]);
        assert_eq!(
            cfg.reveal_api_key("ai-1", &new).unwrap().as_deref(),
            Some("sk-secret-1")
        );
        assert!(cfg.reveal_api_key("ai-1", &old).is_err());
        assert_eq!(cfg.assistants[1].api_key, None);
    }

    #[test]
    fn chat_thread_round_trips_and_resists_path_traversal() {
        let root = std::env::temp_dir().join(format!("naviduck-ai-chats-{}", Uuid::new_v4()));
        let mut thread = AiChatThread {
            id: "../escape".into(),
            title: "Indexes help".into(),
            assistant_id: Some("ai-1".into()),
            created_at: "2027-01-02T10:00:00Z".into(),
            updated_at: "2027-01-02T10:01:00Z".into(),
            messages: vec![AiMessage {
                id: "m1".into(),
                role: AiMessageRole::User,
                content: "How to optimize?".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let path = chat_path_in(&root, &thread.id);
        assert!(path.starts_with(chats_dir_in(&root)));
        assert!(
            !path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        );

        write_chat_atomic_in(&root, &thread).unwrap();
        thread.title = "Updated".into();
        write_chat_atomic_in(&root, &thread).unwrap();

        let listed = list_chats_in(&root);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "Updated");
        assert_eq!(read_chat_in(&root, &thread.id).unwrap().messages.len(), 1);

        delete_chat_in(&root, &thread.id).unwrap();
        assert!(list_chats_in(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn provider_presets_cover_all_protocols() {
        assert_eq!(
            AiProviderKind::OpenAi.wire_protocol(),
            AiWireProtocol::OpenAiCompatible
        );
        assert_eq!(
            AiProviderKind::Anthropic.wire_protocol(),
            AiWireProtocol::Anthropic
        );
        assert_eq!(
            AiProviderKind::Gemini.wire_protocol(),
            AiWireProtocol::GoogleGemini
        );
        assert!(!AiProviderKind::Ollama.requires_api_key());
        assert!(AiProviderKind::OpenAi.requires_api_key());
        assert_eq!(AiProviderKind::ALL.len(), 11);
    }
}
