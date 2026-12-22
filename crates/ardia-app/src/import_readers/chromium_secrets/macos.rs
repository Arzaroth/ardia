use std::path::Path;

use ardia_import_readers::chromium_secrets::{Key, KeyProblem, derive_key};
use zeroize::Zeroizing;

use crate::import_readers::chromium_secrets::{KeychainItem, first_secret, keychain_items};

pub fn keychain_secret(items: &[KeychainItem]) -> Result<Zeroizing<Vec<u8>>, KeyProblem> {
    first_secret(items, |item| {
        security_framework::passwords::get_generic_password(&item.service, &item.account)
            .map_err(|error| error.code())
    })
}

pub fn unlock(browser: &str, _user_data: Option<&Path>) -> Result<Key, KeyProblem> {
    keychain_secret(&keychain_items(browser)).map(|secret| derive_key(&secret))
}
