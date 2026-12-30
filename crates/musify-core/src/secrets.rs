//! Server credentials (Subsonic passwords and API keys, Jellyfin access tokens) in the OS credential
//! store. Secrets never touch the settings files or logs.

use std::collections::HashMap;

use parking_lot::Mutex;

use crate::paths;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    #[error("invalid server id")]
    InvalidServerId,
    /// The text of the store's own error, which never contains the secret.
    #[error("the credential store failed: {0}")]
    Store(String),
}

/// Where the secrets of the configured servers are kept. All calls block.
pub trait Secrets: Send + Sync {
    /// `None` when nothing is saved for the server (or the store cannot be read).
    fn load(&self, server_id: &str) -> Option<String>;
    fn save(&self, server_id: &str, secret: &str) -> Result<(), SecretError>;
    fn delete(&self, server_id: &str);
}

/// The account a server's secret is stored under, as Musify 1.x named it.
fn account(server_id: &str) -> Result<String, SecretError> {
    if server_id.is_empty() || server_id.len() > 128 {
        return Err(SecretError::InvalidServerId);
    }
    Ok(format!("server:{server_id}"))
}

fn entry(service: &str, server_id: &str) -> Result<keyring::Entry, SecretError> {
    keyring::Entry::new(service, &account(server_id)?)
        .map_err(|e| SecretError::Store(e.to_string()))
}

/// Windows Credential Manager, under the identifier of the profile in use.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyringSecrets;

/// A secret saved under the old app name: moved to the new service name (best effort).
fn take_old_secret(server_id: &str, new: &keyring::Entry) -> Option<String> {
    let old = entry(paths::OLD_IDENTIFIER, server_id).ok()?;
    let secret = old.get_password().ok()?;
    if new.set_password(&secret).is_ok() {
        let _ = old.delete_credential();
    }
    Some(secret)
}

impl Secrets for KeyringSecrets {
    fn load(&self, server_id: &str) -> Option<String> {
        let service = paths::identifier();
        let entry = entry(&service, server_id)
            .map_err(|e| log::warn!("cannot open the credential store: {e}"))
            .ok()?;
        match entry.get_password() {
            Ok(secret) => Some(secret),
            // Only the real profile takes over: a test profile must not move the sign-ins away.
            Err(keyring::Error::NoEntry) if service == paths::IDENTIFIER => {
                take_old_secret(server_id, &entry)
            }
            Err(keyring::Error::NoEntry) => None,
            Err(e) => {
                log::warn!("cannot read the credential store: {e}");
                None
            }
        }
    }

    fn save(&self, server_id: &str, secret: &str) -> Result<(), SecretError> {
        entry(&paths::identifier(), server_id)?
            .set_password(secret)
            .map_err(|e| SecretError::Store(e.to_string()))
    }

    fn delete(&self, server_id: &str) {
        let service = paths::identifier();
        // A server that was never used since the rename still has its secret under the old name.
        let old = (service == paths::IDENTIFIER).then_some(paths::OLD_IDENTIFIER);
        for service in std::iter::once(service.as_str()).chain(old) {
            let result = entry(service, server_id).and_then(|e| match e.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(SecretError::Store(e.to_string())),
            });
            if let Err(e) = result {
                log::warn!("cannot delete a stored credential: {e}");
            }
        }
    }
}

/// Keeps secrets for as long as it lives: for tests.
#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<String, String>>);

impl Secrets for MemorySecrets {
    fn load(&self, server_id: &str) -> Option<String> {
        self.0.lock().get(server_id).cloned()
    }

    fn save(&self, server_id: &str, secret: &str) -> Result<(), SecretError> {
        account(server_id)?;
        self.0
            .lock()
            .insert(server_id.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, server_id: &str) {
        self.0.lock().remove(server_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_those_of_musify_1() {
        assert_eq!(account("abc").as_deref(), Ok("server:abc"));
        assert_eq!(account(""), Err(SecretError::InvalidServerId));
        assert_eq!(account(&"x".repeat(129)), Err(SecretError::InvalidServerId));
        assert!(account(&"x".repeat(128)).is_ok());
    }

    #[test]
    fn memory_secrets_keep_and_forget() {
        let secrets = MemorySecrets::default();
        assert_eq!(secrets.load("a"), None);
        assert_eq!(secrets.save("a", "one"), Ok(()));
        assert_eq!(secrets.save("a", "two"), Ok(()));
        assert_eq!(secrets.load("a").as_deref(), Some("two"));
        secrets.delete("a");
        assert_eq!(secrets.load("a"), None);
        assert!(secrets.save("", "x").is_err());
    }
}
