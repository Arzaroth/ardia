use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::{Condvar, Mutex};

use crate::platform::plugin_secrets as keychain;

pub const PLUGIN_KEYCHAIN_SERVICE: &str = "Ardia Connected Accounts";
pub const EARLIER_PLUGIN_KEYCHAIN_SERVICE: &str = "Ardia Plugins";

pub fn read_moving_earlier(
    current: impl FnOnce() -> Result<Option<String>, String>,
    earlier: impl FnOnce() -> Result<Option<String>, String>,
    keep: impl FnOnce(&str) -> Result<(), String>,
    forget_earlier: impl FnOnce() -> Result<(), String>,
) -> Result<Option<String>, String> {
    if let Some(value) = current()? {
        return Ok(Some(value));
    }
    let Some(value) = earlier()? else {
        return Ok(None);
    };
    if keep(&value).is_ok() {
        let _ = forget_earlier();
    }
    Ok(Some(value))
}
#[cfg(test)]
pub const ISOLATED_FILE: &str = "Plugin Secrets.json";
pub const MAX_KEYS: usize = 64;
pub const MAX_VALUE_BYTES: usize = 16 * 1024;
const MAX_ISOLATED_BYTES: u64 = 16 << 20;

pub fn is_secret_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub fn secret_account(plugin: &str, key: &str) -> String {
    format!("ardia.plugin.{plugin}.{key}")
}

pub fn index_account(plugin: &str) -> String {
    format!("ardia.plugin-index.{plugin}")
}

#[derive(Default)]
struct ClearingNow {
    plugins: BTreeMap<String, usize>,
    waiting: usize,
}

#[derive(Default)]
pub struct Clearing {
    now: Mutex<ClearingNow>,
    ended: Condvar,
}

pub struct ClearingPlugin {
    clearing: Arc<Clearing>,
    plugin: String,
}

impl Clearing {
    pub fn begin(self: &Arc<Self>, plugin: &str) -> ClearingPlugin {
        *self
            .now
            .lock()
            .plugins
            .entry(plugin.to_owned())
            .or_default() += 1;
        ClearingPlugin {
            clearing: Arc::clone(self),
            plugin: plugin.to_owned(),
        }
    }

    pub fn wait_until_cleared(&self, plugin: &str) {
        let mut now = self.now.lock();
        now.waiting += 1;
        while now.plugins.contains_key(plugin) {
            self.ended.wait(&mut now);
        }
        now.waiting -= 1;
    }

    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.now.lock().waiting
    }
}

impl Drop for ClearingPlugin {
    fn drop(&mut self) {
        let mut now = self.clearing.now.lock();
        if let Some(count) = now.plugins.get_mut(&self.plugin) {
            *count -= 1;
            if *count == 0 {
                now.plugins.remove(&self.plugin);
            }
        }
        self.clearing.ended.notify_all();
    }
}

pub struct PluginSecrets {
    isolated: Option<PathBuf>,
    lock: Mutex<()>,
    #[cfg(test)]
    silent: Option<Arc<silent::SilentStore>>,
}

impl PluginSecrets {
    pub fn keychain() -> Self {
        PluginSecrets {
            isolated: None,
            lock: Mutex::new(()),
            #[cfg(test)]
            silent: None,
        }
    }

    #[cfg(test)]
    pub fn isolated(dir: PathBuf) -> Self {
        PluginSecrets {
            isolated: Some(dir.join(ISOLATED_FILE)),
            lock: Mutex::new(()),
            silent: None,
        }
    }

    #[cfg(test)]
    pub fn answered_by(mut self, silent: Option<Arc<silent::SilentStore>>) -> Self {
        self.silent = silent;
        self
    }

    fn load(path: &Path) -> Option<BTreeMap<String, String>> {
        let recovered = crate::state_files::read_recovering(
            path,
            MAX_ISOLATED_BYTES,
            crate::state_files::string_map,
            crate::state_files::Restore::NowUnderCallersLock,
        )
        .ok()?;
        match recovered.bytes {
            Some(bytes) => serde_json::from_slice(&bytes).ok(),
            None if recovered.primary_broken => None,
            None => Some(BTreeMap::new()),
        }
    }

    fn read(&self, account: &str) -> Result<Option<String>, String> {
        #[cfg(test)]
        if let Some(silent) = &self.silent {
            silent.ask()?;
        }
        match &self.isolated {
            Some(path) => Ok(Self::load(path)
                .ok_or("The secrets file can't be read.")?
                .get(account)
                .cloned()),
            None => keychain::get(account),
        }
    }

    fn write(&self, account: &str, value: Option<&str>) -> Result<(), String> {
        match &self.isolated {
            Some(path) => {
                let mut all = Self::load(path).ok_or("The secrets file can't be read.")?;
                match value {
                    Some(value) => all.insert(account.to_owned(), value.to_owned()),
                    None => all.remove(account),
                };
                let json = serde_json::to_vec(&all).map_err(|e| e.to_string())?;
                ardia_fs::durable::replace(
                    path,
                    &json,
                    ardia_fs::durable::Options::keeping_backup(crate::state_files::string_map)
                        .private(),
                )
                .map_err(|e| e.to_string())
            }
            None => match value {
                Some(value) => keychain::set(account, value),
                None => keychain::delete(account),
            },
        }
    }

    fn index(&self, plugin: &str) -> Result<Vec<String>, String> {
        match self.read(&index_account(plugin))? {
            None => Ok(Vec::new()),
            Some(text) => {
                serde_json::from_str(&text).map_err(|_| keychain::INDEX_UNREADABLE.to_owned())
            }
        }
    }

    pub fn keys(&self, plugin: &str) -> Result<Vec<String>, String> {
        let _guard = self.lock.lock();
        self.index(plugin)
    }

    pub fn get(&self, plugin: &str, key: &str) -> Result<Option<String>, String> {
        let _guard = self.lock.lock();
        self.read(&secret_account(plugin, key))
    }

    pub fn set(&self, plugin: &str, key: &str, value: &str) -> Result<(), String> {
        self.set_while(plugin, key, value, || true).map(|_| ())
    }

    pub fn set_while(
        &self,
        plugin: &str,
        key: &str,
        value: &str,
        still_running: impl FnOnce() -> bool,
    ) -> Result<bool, String> {
        let _guard = self.lock.lock();
        if !still_running() {
            return Ok(false);
        }
        let mut index = self.index(plugin)?;
        if !index.iter().any(|k| k == key) {
            if index.len() >= MAX_KEYS {
                return Err(format!("A plugin keeps at most {MAX_KEYS} secrets."));
            }
            index.push(key.to_owned());
            self.write(
                &index_account(plugin),
                Some(&serde_json::to_string(&index).unwrap_or_default()),
            )?;
        }
        self.write(&secret_account(plugin, key), Some(value))
            .map(|()| true)
    }

    pub fn delete(&self, plugin: &str, key: &str) -> Result<(), String> {
        let _guard = self.lock.lock();
        self.write(&secret_account(plugin, key), None)?;
        let mut index = self.index(plugin)?;
        index.retain(|k| k != key);
        self.write(
            &index_account(plugin),
            Some(&serde_json::to_string(&index).unwrap_or_default()),
        )
    }

    pub fn clear(&self, plugin: &str) -> Result<(), String> {
        let _guard = self.lock.lock();
        let Some(raw) = self
            .read(&index_account(plugin))
            .map_err(|problem| format!("{problem} {}", keychain::leftover(plugin, 0)))?
        else {
            return Ok(());
        };
        let keys: Vec<String> =
            serde_json::from_str(&raw).map_err(|_| keychain::INDEX_UNREADABLE.to_owned())?;
        let remaining: Vec<String> = keys
            .into_iter()
            .filter(|key| self.write(&secret_account(plugin, key), None).is_err())
            .collect();
        let indexed = if remaining.is_empty() {
            self.write(&index_account(plugin), None)
        } else {
            self.write(
                &index_account(plugin),
                Some(&serde_json::to_string(&remaining).unwrap_or_default()),
            )
        };
        match (indexed, remaining.len()) {
            (Ok(()), 0) => Ok(()),
            (_, count) => Err(keychain::leftover(plugin, count)),
        }
    }
}

#[cfg(test)]
pub mod silent;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_for_a_plugin_waits_until_every_clearing_of_it_ends() {
        let clearing = Arc::new(Clearing::default());
        let first = clearing.begin("p");
        let second = clearing.begin("p");
        clearing.wait_until_cleared("q");
        let order = Arc::new(Mutex::new(Vec::new()));
        let caller = {
            let (clearing, order) = (Arc::clone(&clearing), Arc::clone(&order));
            std::thread::spawn(move || {
                clearing.wait_until_cleared("p");
                order.lock().push("called");
            })
        };
        while clearing.waiting() == 0 && order.lock().is_empty() {
            std::thread::yield_now();
        }
        drop(first);
        order.lock().push("cleared");
        drop(second);
        caller.join().unwrap();
        assert_eq!(*order.lock(), ["cleared", "called"]);
    }

    #[test]
    fn isolated_secrets_round_trip_with_an_index() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = PluginSecrets::isolated(dir.path().to_path_buf());
        assert_eq!(secrets.get("p", "token").unwrap(), None);
        secrets.set("p", "token", "abc").unwrap();
        assert_eq!(secrets.get("p", "token").unwrap().as_deref(), Some("abc"));
        assert_eq!(secrets.index("p").unwrap(), vec!["token"]);
        secrets.delete("p", "token").unwrap();
        assert_eq!(secrets.get("p", "token").unwrap(), None);
        assert!(secrets.index("p").unwrap().is_empty());
        secrets.set("p", "a", "1").unwrap();
        secrets.set("p", "b", "2").unwrap();
        secrets.set("v3.p", "a", "9").unwrap();
        secrets.set("q", "a", "3").unwrap();
        secrets.clear("p").unwrap();
        assert_eq!(secrets.get("p", "a").unwrap(), None);
        assert_eq!(secrets.get("p", "b").unwrap(), None);
        assert!(secrets.keys("p").unwrap().is_empty());
        assert_eq!(secrets.get("v3.p", "a").unwrap().as_deref(), Some("9"));
        assert_eq!(secrets.get("q", "a").unwrap().as_deref(), Some("3"));
        secrets.clear("never-saved").unwrap();
        assert!(is_secret_key("api_key-2"));
        assert!(!is_secret_key("bad key"));
    }

    #[test]
    fn a_secret_under_the_earlier_service_moves_on_first_read() {
        let moved = std::cell::RefCell::new(Vec::<String>::new());
        let value = read_moving_earlier(
            || Ok(None),
            || Ok(Some("token".into())),
            |value| {
                moved.borrow_mut().push(format!("keep {value}"));
                Ok(())
            },
            || {
                moved.borrow_mut().push("forget".into());
                Ok(())
            },
        );
        assert_eq!(value, Ok(Some("token".into())));
        assert_eq!(*moved.borrow(), ["keep token", "forget"]);
    }

    #[test]
    fn the_earlier_copy_stays_when_it_couldnt_be_moved_and_a_current_one_wins() {
        let forgot = std::cell::Cell::new(false);
        let value = read_moving_earlier(
            || Ok(None),
            || Ok(Some("token".into())),
            |_| Err("refused".into()),
            || {
                forgot.set(true);
                Ok(())
            },
        );
        assert_eq!(value, Ok(Some("token".into())));
        assert!(!forgot.get());
        let current = read_moving_earlier(
            || Ok(Some("new".into())),
            || panic!("the earlier service isn't read when the current one has it"),
            |_| Ok(()),
            || Ok(()),
        );
        assert_eq!(current, Ok(Some("new".into())));
    }
}
