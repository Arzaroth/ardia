use std::path::Path;

use ardia_import_readers::chromium_secrets::{Key, KeyProblem, keyring_key};

pub fn unlock(browser: &str, _user_data: Option<&Path>) -> Result<Key, KeyProblem> {
    use crate::os_secrets::secret_service::{Failure, chromium};
    let storage = chromium::safe_storage(browser).ok_or(KeyProblem::Absent)?;
    match chromium::keyring_secret(storage) {
        Ok(found) => Ok(keyring_key(found.as_deref().map(Vec::as_slice))),
        Err(Failure::NoService(_)) => Ok(keyring_key(None)),
        Err(other) => {
            log::info!(
                "[import] the keyring didn't give {}'s key: {}",
                storage.product,
                other.message()
            );
            Err(KeyProblem::Refused)
        }
    }
}
