//! The accounts signed in to. Their details are a JSON file; their tokens
//! are only ever in Windows' Credential Manager.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::endpoints::{hostname, html_url, is_dot_com};

/// An account. It has no `Debug`, and its token is never written with it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub login: String,
    pub endpoint: String,
    #[serde(skip)]
    pub token: String,
    #[serde(default)]
    pub emails: Vec<String>,
    /// The first email, the main one, shows on the account's profile.
    #[serde(default)]
    pub shows_email: bool,
    #[serde(default)]
    pub avatar_url: String,
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub client_id: Option<String>,
    /// "free" or a paid plan, once GitHub said.
    #[serde(default)]
    pub plan: Option<String>,
    /// When the token stops working, in seconds since 1970.
    #[serde(default)]
    pub token_expires_at: Option<u64>,
}

impl Account {
    /// What tells accounts apart: the server and the login, in any case.
    pub fn key(&self) -> String {
        format!("{}/users/{}", self.endpoint, self.login).to_lowercase()
    }

    pub fn host(&self) -> String {
        hostname(&html_url(&self.endpoint)).unwrap_or_else(|| self.endpoint.clone())
    }

    pub fn friendly_name(&self) -> &str {
        if self.name.is_empty() { &self.login } else { &self.name }
    }

    pub fn is_expired(&self, now: SystemTime) -> bool {
        let now = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        self.token_expires_at.is_some_and(|at| at <= now)
    }
}

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, user: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// Secrets kept in memory, for tests.
#[derive(Default)]
pub struct MemorySecrets(Mutex<BTreeMap<String, String>>);

impl SecretStore for MemorySecrets {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, _: &str, secret: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(key.into(), secret.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

/// The user's own credentials in Windows, on this computer.
pub struct CredentialManager;

#[cfg(windows)]
impl CredentialManager {
    fn target(key: &str) -> Vec<u16> {
        format!("Espalier - {key}").encode_utf16().chain([0]).collect()
    }

    fn last_error() -> (u32, String) {
        let error = std::io::Error::last_os_error();
        (error.raw_os_error().unwrap_or_default() as u32, error.to_string())
    }
}

#[cfg(windows)]
impl SecretStore for CredentialManager {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
        use windows_sys::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};
        let target = Self::target(key);
        let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `target` ends in a zero and outlives the call; on success
        // Windows gives a credential that's ours until CredFree.
        unsafe {
            if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) == 0 {
                let (code, message) = Self::last_error();
                return if code == ERROR_NOT_FOUND { Ok(None) } else { Err(message) };
            }
            let blob = (*credential).CredentialBlob;
            let bytes = if blob.is_null() { Vec::new() } else { std::slice::from_raw_parts(blob, (*credential).CredentialBlobSize as usize).to_vec() };
            CredFree(credential.cast());
            String::from_utf8(bytes).map(Some).map_err(|_| "The saved credential isn't text.".into())
        }
    }

    fn set(&self, key: &str, user: &str, secret: &str) -> Result<(), String> {
        use windows_sys::Win32::Security::Credentials::{CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};
        let mut target = Self::target(key);
        let mut user: Vec<u16> = user.encode_utf16().chain([0]).collect();
        let mut blob = secret.as_bytes().to_vec();
        // SAFETY: every pointer is to a buffer that outlives the call, and a
        // zeroed CREDENTIALW is valid.
        unsafe {
            let mut credential: CREDENTIALW = std::mem::zeroed();
            credential.Type = CRED_TYPE_GENERIC;
            credential.TargetName = target.as_mut_ptr();
            credential.UserName = user.as_mut_ptr();
            credential.CredentialBlob = blob.as_mut_ptr();
            credential.CredentialBlobSize = blob.len() as u32;
            credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
            if CredWriteW(&credential, 0) == 0 { Err(Self::last_error().1) } else { Ok(()) }
        }
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
        use windows_sys::Win32::Security::Credentials::{CredDeleteW, CRED_TYPE_GENERIC};
        let target = Self::target(key);
        // SAFETY: `target` ends in a zero and outlives the call.
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            let (code, message) = Self::last_error();
            if code != ERROR_NOT_FOUND {
                return Err(message);
            }
        }
        Ok(())
    }
}

/// The accounts, in the order signed in to with GitHub.com's first.
pub struct AccountsStore {
    file: Option<PathBuf>,
    secrets: Box<dyn SecretStore>,
    accounts: Vec<Account>,
    /// Accounts whose token couldn't be read, or isn't there.
    unreadable: Vec<Account>,
}

impl AccountsStore {
    pub fn load(file: Option<PathBuf>, secrets: Box<dyn SecretStore>) -> Self {
        let saved = file.as_deref().map(read).unwrap_or_default();
        let mut store = Self { file, secrets, accounts: Vec::new(), unreadable: Vec::new() };
        store.sort_out(saved);
        store
    }

    fn sort_out(&mut self, saved: Vec<Account>) {
        for mut account in saved {
            match self.secrets.get(&account.key()) {
                Ok(Some(token)) if !token.is_empty() => {
                    account.token = token;
                    self.accounts.push(account);
                }
                _ => self.unreadable.push(account),
            }
        }
        self.accounts.sort_by_key(|a| !is_dot_com(&a.endpoint));
    }

    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    pub fn unreadable(&self) -> &[Account] {
        &self.unreadable
    }

    /// Reads the tokens that couldn't be read again.
    pub fn retry(&mut self) {
        let waiting = std::mem::take(&mut self.unreadable);
        self.sort_out(waiting);
    }

    /// Adds an account, or replaces the one with its login and server.
    pub fn add(&mut self, account: Account) -> Result<(), String> {
        let key = account.key();
        self.secrets
            .set(&key, &account.login, &account.token)
            .map_err(|e| format!("Couldn't save the account's token in Windows' Credential Manager. {e}"))?;
        self.unreadable.retain(|a| a.key() != key);
        match self.accounts.iter_mut().find(|a| a.key() == key) {
            Some(existing) => *existing = account,
            None => self.accounts.push(account),
        }
        self.accounts.sort_by_key(|a| !is_dot_com(&a.endpoint));
        self.save()
    }

    /// Signs an account out: its token is deleted first, and if it can't be
    /// the account stays.
    pub fn remove(&mut self, key: &str) -> Result<(), String> {
        self.secrets.delete(key).map_err(|e| format!("Couldn't delete the account's token from Windows' Credential Manager. {e}"))?;
        self.accounts.retain(|a| a.key() != key);
        self.unreadable.retain(|a| a.key() != key);
        self.save()
    }

    /// Signs out the account whose token a server rejected, unless it has a
    /// newer token by now.
    pub fn invalidate(&mut self, endpoint: &str, token: &str) -> Option<Account> {
        let account = self.accounts.iter().find(|a| a.endpoint == endpoint && a.token == token)?.clone();
        self.remove(&account.key()).ok()?;
        Some(Account { token: String::new(), ..account })
    }

    /// The account for a repository on `endpoint`: the one named, or the
    /// only one there.
    pub fn account_for(&self, endpoint: &str, login: Option<&str>) -> Option<&Account> {
        let mut there = self.accounts.iter().filter(|a| a.endpoint.eq_ignore_ascii_case(endpoint));
        if let Some(login) = login {
            return there.find(|a| a.login.eq_ignore_ascii_case(login));
        }
        let first = there.next()?;
        there.next().is_none().then_some(first)
    }

    fn save(&self) -> Result<(), String> {
        let Some(file) = &self.file else { return Ok(()) };
        let everyone: Vec<&Account> = self.accounts.iter().chain(&self.unreadable).collect();
        let write = || -> std::io::Result<()> {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let temp = file.with_extension("json.tmp");
            std::fs::write(&temp, serde_json::to_vec_pretty(&everyone)?)?;
            std::fs::rename(&temp, file)
        };
        write().map_err(|e| format!("Couldn't save the account. {e}"))
    }
}

/// The saved accounts. One that can't be read is left out, not all of them.
fn read(file: &Path) -> Vec<Account> {
    let values: Vec<serde_json::Value> = std::fs::read(file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    let mut accounts: Vec<Account> = Vec::new();
    for account in values.into_iter().filter_map(|v| serde_json::from_value::<Account>(v).ok()) {
        match accounts.iter_mut().find(|a| a.key() == account.key()) {
            Some(earlier) => *earlier = account,
            None => accounts.push(account),
        }
    }
    accounts
}
