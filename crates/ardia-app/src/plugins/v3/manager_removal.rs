use std::sync::Arc;

use ardia_ui::plugins::model::{PluginRemoval, RemovalIdentity, SecretsLeft};
use futures::channel::oneshot;

use super::super::host::secrets::SecretStore;
use super::{Manager, WorkGuard};

impl Manager {
    pub fn remove_in_background(
        self: &Arc<Self>,
        name: &str,
        confirmed: &RemovalIdentity,
    ) -> oneshot::Receiver<PluginRemoval> {
        let guard = WorkGuard::enter(self);
        let (tell, removal) = oneshot::channel();
        let (plugin, confirmed) = (name.to_owned(), confirmed.clone());
        let started = crate::counted::thread_under(
            "ardia-plugins-v3-remove",
            crate::counted::token(),
            move || {
                let guard = guard;
                let manager = &guard.0;
                let removal = if manager.owns_official(&plugin) {
                    manager.remove_confirmed_official(&plugin, &confirmed)
                } else {
                    manager.remove_confirmed_user(&plugin, &confirmed)
                };
                let _ = tell.send(removal);
            },
        );
        if let Err(problem) = started {
            log::warn!(target: "ardia_app::plugins::v3", "couldn't start removing {name}: {problem}");
        }
        removal
    }

    #[cfg(test)]
    pub(crate) fn hold_lifecycle(&self) -> parking_lot::MutexGuard<'_, ()> {
        self.lifecycle.lock()
    }

    fn plugin_secrets(&self) -> Option<crate::plugins::secrets::PluginSecrets> {
        #[cfg(test)]
        {
            Some(if self.config.isolated {
                crate::plugins::secrets::PluginSecrets::isolated(self.config.data_dir.clone())
                    .answered_by(self.silent_secrets.lock().clone())
            } else {
                crate::plugins::secrets::PluginSecrets::keychain()
            })
        }
        #[cfg(not(test))]
        {
            (!self.config.isolated).then(crate::plugins::secrets::PluginSecrets::keychain)
        }
    }

    #[cfg(test)]
    pub(crate) fn answer_secrets_with(
        &self,
        store: Arc<crate::plugins::secrets::silent::SilentStore>,
    ) {
        *self.silent_secrets.lock() = Some(store);
    }

    pub(super) fn clear_secrets_later(&self, name: &str) -> Option<SecretsLeft> {
        let secrets = self.plugin_secrets()?;
        let clearing = self.clearing.begin(name);
        let (tell, left) = oneshot::channel();
        let plugin = name.to_owned();
        let started = crate::counted::thread_under(
            "ardia-plugin-secrets",
            crate::counted::token(),
            move || {
                let problems: Vec<String> = [SecretStore::namespace(&plugin), plugin.clone()]
                    .iter()
                    .filter_map(|kept| secrets.clear(kept).err())
                    .collect();
                drop(clearing);
                let problem = (!problems.is_empty()).then(|| problems.join(" "));
                if let Some(problem) = &problem {
                    log::warn!(target: "ardia_app::plugins::v3", "{plugin}'s secrets weren't all cleared: {problem}");
                }
                let _ = tell.send(problem);
            },
        );
        if let Err(problem) = started {
            log::warn!(target: "ardia_app::plugins::v3", "{name}'s secrets couldn't be cleared: {problem}");
        }
        Some(left)
    }
}
