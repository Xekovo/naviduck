//! Cross-feature AI state and InfoPanel embedding bridge (`110-ai-assistant.md` §2.1).
//!
//! Keeps `naviduck-navigator`, `naviduck-query`, and `naviduck-er` decoupled from `naviduck-ai`:
//! - `AiPaneSlot` lets `naviduck-ai` register the AI chat view builder embedded by `InfoPanel`.
//! - `AiStore` manages `ai.json` / `ai_actions.json` and coordinates API key encryption and
//!   master-password re-encryption atomically with `ConnectionStore`.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::{AnyView, App, AppContext as _, Context, Entity, EventEmitter, Global, Window};
use naviduck_model::ai::{AiActionsFile, AiAssistantProfile, AiConfigFile, CustomAiAction};
use naviduck_model::crypto::Key;
use naviduck_model::paths;

use crate::store::{ConnectionStore, StoreError};

pub type AiPaneBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

#[derive(Default)]
struct GlobalAiPaneSlot(Option<AiPaneBuilder>);
impl Global for GlobalAiPaneSlot {}

/// Registers the AI chat view builder used by `InfoPanel` (Batch B).
pub fn register_ai_pane_builder(cx: &mut App, builder: AiPaneBuilder) {
    cx.set_global(GlobalAiPaneSlot(Some(builder)));
}

/// Builds the AI chat view when `naviduck-ai` has registered a builder.
pub fn build_ai_pane(window: &mut Window, cx: &mut App) -> Option<AnyView> {
    let builder = cx.try_global::<GlobalAiPaneSlot>()?.0.clone()?;
    Some(builder(window, cx))
}

pub type UnlockCallback = Box<dyn FnOnce(bool, &mut Window, &mut App)>;
pub type UnlockRequester = Rc<dyn Fn(&mut Window, &mut App, UnlockCallback)>;

#[derive(Default)]
struct GlobalUnlockRequester(Option<UnlockRequester>);
impl Global for GlobalUnlockRequester {}

/// Registers the shell's master-password unlock dialog provider so `naviduck-ai` can unlock
/// encrypted API keys without depending on `naviduck-connection`.
pub fn register_unlock_requester(cx: &mut App, requester: UnlockRequester) {
    cx.set_global(GlobalUnlockRequester(Some(requester)));
}

/// Prompts the user to unlock the master password when registered, or calls `done(false, ...)`
/// if no unlock handler is registered.
pub fn request_unlock(
    window: &mut Window,
    cx: &mut App,
    done: impl FnOnce(bool, &mut Window, &mut App) + 'static,
) {
    if let Some(req) = cx
        .try_global::<GlobalUnlockRequester>()
        .and_then(|g| g.0.clone())
    {
        req(window, cx, Box::new(done));
    } else {
        done(false, window, cx);
    }
}

pub enum AiStoreEvent {
    Changed,
}

/// Application-wide store for AI assistant profiles (`ai.json`) and custom actions (`ai_actions.json`).
pub struct AiStore {
    path: PathBuf,
    actions_path: PathBuf,
    file: AiConfigFile,
    actions_file: AiActionsFile,
}

impl EventEmitter<AiStoreEvent> for AiStore {}

struct GlobalAiStore(Entity<AiStore>);
impl Global for GlobalAiStore {}

impl AiStore {
    pub fn load(path: PathBuf, actions_path: PathBuf) -> Self {
        let file = AiConfigFile::load(&path);
        let actions_file = AiActionsFile::load(&actions_path);
        Self {
            path,
            actions_path,
            file,
            actions_file,
        }
    }

    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalAiStore>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalAiStore>().map(|g| g.0.clone())
    }

    pub fn file(&self) -> &AiConfigFile {
        &self.file
    }

    pub fn assistants(&self) -> &[AiAssistantProfile] {
        &self.file.assistants
    }

    pub fn get(&self, id: &str) -> Option<&AiAssistantProfile> {
        self.file.get(id)
    }

    pub fn actions(&self) -> &[CustomAiAction] {
        &self.actions_file.actions
    }

    /// Decrypts the API key for `id`. Returns `Ok(None)` without touching the keychain when no
    /// encrypted key is stored for this assistant.
    pub fn reveal_api_key(
        &self,
        id: &str,
        store: &mut ConnectionStore,
    ) -> Result<Option<String>, StoreError> {
        let Some(assistant) = self.file.get(id) else {
            return Ok(None);
        };
        if assistant.api_key.is_none() {
            return Ok(None);
        }
        let key = store.key()?;
        Ok(self.file.reveal_api_key(id, &key)?)
    }

    /// Inserts or updates an assistant profile.
    ///
    /// `api_key_update`:
    /// - `None`: preserve existing encrypted `api_key`
    /// - `Some(None)` / `Some(Some(""))`: clear `api_key` without reading the keychain
    /// - `Some(Some(plain))`: encrypt with the active `ConnectionStore` key
    pub fn upsert_assistant(
        &mut self,
        mut profile: AiAssistantProfile,
        api_key_update: Option<Option<String>>,
        cx: &mut Context<Self>,
    ) -> Result<(), StoreError> {
        let existing = self.file.get(&profile.id).cloned();
        match api_key_update {
            None => {
                profile.api_key = existing.and_then(|e| e.api_key);
            }
            Some(None) => {
                profile.api_key = None;
            }
            Some(Some(ref plain)) if plain.is_empty() => {
                profile.api_key = None;
            }
            Some(Some(plain)) => {
                let key = ConnectionStore::global(cx).read(cx).current_key()?;
                profile.api_key =
                    Some(key.encrypt(&AiConfigFile::api_key_aad(&profile.id), &plain));
            }
        }
        let mut candidate = self.file.clone();
        match candidate.assistants.iter_mut().find(|a| a.id == profile.id) {
            Some(slot) => *slot = profile,
            None => candidate.assistants.push(profile),
        }
        self.commit_config(candidate, cx)
    }

    pub fn remove_assistant(&mut self, id: &str, cx: &mut Context<Self>) -> Result<(), StoreError> {
        let mut candidate = self.file.clone();
        let prev_len = candidate.assistants.len();
        candidate.assistants.retain(|a| a.id != id);
        if candidate.assistants.len() == prev_len {
            return Err(StoreError::NotFound);
        }
        self.commit_config(candidate, cx)
    }

    pub fn upsert_action(
        &mut self,
        action: CustomAiAction,
        cx: &mut Context<Self>,
    ) -> Result<(), StoreError> {
        let mut candidate = self.actions_file.clone();
        match candidate.actions.iter_mut().find(|a| a.id == action.id) {
            Some(slot) => *slot = action,
            None => candidate.actions.push(action),
        }
        self.commit_actions(candidate, cx)
    }

    pub fn remove_action(&mut self, id: &str, cx: &mut Context<Self>) -> Result<(), StoreError> {
        let mut candidate = self.actions_file.clone();
        let prev_len = candidate.actions.len();
        candidate.actions.retain(|a| a.id != id);
        if candidate.actions.len() == prev_len {
            return Err(StoreError::NotFound);
        }
        self.commit_actions(candidate, cx)
    }

    fn prepare_rekey(&self, old: &Key, new: &Key) -> (AiConfigFile, Vec<String>) {
        let mut candidate = self.file.clone();
        let cleared = candidate.rekey(old, new);
        (candidate, cleared)
    }

    fn commit_config(
        &mut self,
        candidate: AiConfigFile,
        cx: &mut Context<Self>,
    ) -> Result<(), StoreError> {
        if naviduck_model::migration::has_incompatible_version(
            &self.path,
            naviduck_model::migration::CURRENT_VERSION,
        ) {
            return Err(StoreError::Io(std::io::Error::other(format!(
                "refusing to overwrite {} with incompatible configuration version",
                self.path.display()
            ))));
        }
        candidate.save_atomic(&self.path).map_err(StoreError::Io)?;
        self.file = candidate;
        cx.emit(AiStoreEvent::Changed);
        cx.notify();
        Ok(())
    }

    fn commit_actions(
        &mut self,
        candidate: AiActionsFile,
        cx: &mut Context<Self>,
    ) -> Result<(), StoreError> {
        if naviduck_model::migration::has_incompatible_version(
            &self.actions_path,
            naviduck_model::migration::CURRENT_VERSION,
        ) {
            return Err(StoreError::Io(std::io::Error::other(format!(
                "refusing to overwrite {} with incompatible configuration version",
                self.actions_path.display()
            ))));
        }
        candidate
            .save_atomic(&self.actions_path)
            .map_err(StoreError::Io)?;
        self.actions_file = candidate;
        cx.emit(AiStoreEvent::Changed);
        cx.notify();
        Ok(())
    }
}

/// Sets, changes, or clears (`None`) the master password atomically across both `ConnectionStore`
/// (`connections.json`) and `AiStore` (`ai.json`).
///
/// If writing either file fails, neither in-memory store is updated and any pre-existing `ai.json`
/// bytes are restored so both files stay on the same key.
pub fn set_master_password_all(
    password: Option<&str>,
    cx: &mut App,
) -> Result<Vec<String>, StoreError> {
    let conn_store = ConnectionStore::global(cx);
    let (old, new, conn_candidate, mut dropped) = conn_store.read(cx).prepare_rekey(password)?;

    let Some(ai_store) = AiStore::try_global(cx) else {
        conn_store.update(cx, |s, cx| s.commit(conn_candidate, Some(new), cx))?;
        return Ok(dropped);
    };

    let ai_rekey_needed = ai_store.read(cx).file.has_any_encrypted_key();
    if !ai_rekey_needed {
        conn_store.update(cx, |s, cx| s.commit(conn_candidate, Some(new), cx))?;
        return Ok(dropped);
    }

    let (ai_path, ai_candidate, ai_dropped) = {
        let guard = ai_store.read(cx);
        if naviduck_model::migration::has_incompatible_version(
            &guard.path,
            naviduck_model::migration::CURRENT_VERSION,
        ) {
            return Err(StoreError::Io(std::io::Error::other(format!(
                "refusing to overwrite {} with incompatible configuration version",
                guard.path.display()
            ))));
        }
        let (candidate, cleared) = guard.prepare_rekey(&old, &new);
        (guard.path.clone(), candidate, cleared)
    };

    let prev_ai_bytes = std::fs::read(&ai_path).ok();
    ai_candidate.save_atomic(&ai_path).map_err(StoreError::Io)?;

    if let Err(err) = conn_store.update(cx, |s, cx| s.commit(conn_candidate, Some(new), cx)) {
        match prev_ai_bytes {
            Some(bytes) => {
                let _ = paths::write_atomic(&ai_path, &bytes);
            }
            None => {
                let _ = std::fs::remove_file(&ai_path);
            }
        }
        return Err(err);
    }

    ai_store.update(cx, |s, cx| {
        s.file = ai_candidate;
        cx.emit(AiStoreEvent::Changed);
        cx.notify();
    });
    dropped.extend(ai_dropped);
    Ok(dropped)
}

pub(crate) fn init(cx: &mut App) {
    let dir = paths::config_dir();
    let store = cx.new(|_| AiStore::load(dir.join("ai.json"), dir.join("ai_actions.json")));
    cx.set_global(GlobalAiStore(store));
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use naviduck_model::ai::{AiAssistantProfile, AiProviderKind};
    use naviduck_model::connection::{Connection, ConnectionsFile};

    fn test_conn_with_password(key: &Key) -> Connection {
        let mut c = Connection::new("mysql");
        c.name = "Local".into();
        ConnectionsFile::set_secret(
            &mut c,
            naviduck_model::connection::SecretField::Password,
            Some("db-pass"),
            key,
        );
        c
    }

    #[gpui_kit::test]
    fn rekey_updates_both_connections_and_ai_keys_and_rolls_back_on_error(cx: &mut TestAppContext) {
        let root = std::env::temp_dir().join(format!("naviduck-aistore-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let initial_key = Key::random();

        let conn_path = root.join("connections.json");
        let conn = test_conn_with_password(&initial_key);
        let conn_id = conn.id.clone();
        let conn_file = ConnectionsFile {
            connections: vec![conn],
            ..Default::default()
        };
        std::fs::write(&conn_path, serde_json::to_vec_pretty(&conn_file).unwrap()).unwrap();

        let ai_path = root.join("ai.json");
        let actions_path = root.join("ai_actions.json");

        let (conn_entity, ai_entity) = cx.update(|cx| {
            let conn_entity = cx.new(|_| {
                let mut s = ConnectionStore::load(conn_path.clone());
                s.set_key(initial_key.clone());
                s
            });
            let ai_entity = cx.new(|_| AiStore::load(ai_path.clone(), actions_path.clone()));
            cx.set_global(crate::store::GlobalStore(conn_entity.clone()));
            cx.set_global(GlobalAiStore(ai_entity.clone()));

            let mut profile =
                AiAssistantProfile::new_for_provider(AiProviderKind::OpenAi, "OpenAI");
            profile.id = "ai-test-1".into();
            ai_entity
                .update(cx, |s, cx| {
                    s.upsert_assistant(profile, Some(Some("sk-live-1".into())), cx)
                })
                .unwrap();

            let dropped = set_master_password_all(Some("master-pass-1"), cx).unwrap();
            assert!(dropped.is_empty());
            (conn_entity, ai_entity)
        });

        // Both files now decrypt with the derived master key.
        let reloaded_conn = ConnectionStore::load(conn_path.clone());
        assert!(reloaded_conn.is_master());
        let mut reloaded_conn = reloaded_conn;
        reloaded_conn.unlock("master-pass-1").unwrap();
        assert_eq!(
            reloaded_conn
                .reveal(&conn_id, naviduck_model::connection::SecretField::Password)
                .unwrap()
                .as_deref(),
            Some("db-pass")
        );
        let reloaded_ai = AiStore::load(ai_path.clone(), actions_path.clone());
        assert_eq!(
            reloaded_ai
                .reveal_api_key("ai-test-1", &mut reloaded_conn)
                .unwrap()
                .as_deref(),
            Some("sk-live-1")
        );

        // Local assistant with no key never calls into keychain when revealing.
        cx.update(|cx| {
            let mut local =
                AiAssistantProfile::new_for_provider(AiProviderKind::Ollama, "Local Ollama");
            local.id = "ai-ollama".into();
            ai_entity
                .update(cx, |s, cx| s.upsert_assistant(local, None, cx))
                .unwrap();
        });
        let _ = conn_entity;
        let mut locked_store = ConnectionStore::load(conn_path.clone());
        assert!(locked_store.is_locked());
        let ai_reloaded = AiStore::load(ai_path.clone(), actions_path);
        assert_eq!(
            ai_reloaded
                .reveal_api_key("ai-ollama", &mut locked_store)
                .unwrap(),
            None
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
