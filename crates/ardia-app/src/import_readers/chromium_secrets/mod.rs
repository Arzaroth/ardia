#[cfg(not(windows))]
pub use crate::platform::chromium_secrets::*;
pub use ardia_import_readers::chromium_secrets::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeychainItem {
    pub service: String,
    pub account: String,
}

pub fn keychain_items(browser: &str) -> Vec<KeychainItem> {
    crate::import::definition(browser)
        .map(|definition| definition.keychain_items())
        .unwrap_or_default()
        .into_iter()
        .map(|(service, account)| KeychainItem { service, account })
        .collect()
}

const ITEM_NOT_FOUND: i32 = -25300;

pub fn first_secret(
    items: &[KeychainItem],
    read: impl Fn(&KeychainItem) -> Result<Vec<u8>, i32>,
) -> Result<zeroize::Zeroizing<Vec<u8>>, KeyProblem> {
    for item in items {
        match read(item) {
            Ok(secret) if !secret.is_empty() => return Ok(zeroize::Zeroizing::new(secret)),
            Ok(_) | Err(ITEM_NOT_FOUND) => {}
            Err(code) => {
                log::info!("[import] keychain error {code} reading {}", item.service);
                return Err(KeyProblem::Refused);
            }
        }
    }
    Err(KeyProblem::Absent)
}

pub fn keychain_service(browser: &str) -> Option<String> {
    keychain_items(browser)
        .first()
        .map(|item| item.service.clone())
}

#[cfg(test)]
mod tests {
    use super::{ITEM_NOT_FOUND, KeyProblem, first_secret, keychain_items, keychain_service};

    #[test]
    fn a_key_that_is_gone_is_told_apart_from_one_that_was_refused() {
        let items = keychain_items("chromeBeta");
        assert_eq!(items.len(), 2);
        let absent = first_secret(&items, |_| Err(ITEM_NOT_FOUND));
        assert_eq!(absent.unwrap_err(), KeyProblem::Absent);
        let empty = first_secret(&items, |_| Ok(Vec::new()));
        assert_eq!(empty.unwrap_err(), KeyProblem::Absent);
        for code in [-128, -25293, -25308, -1] {
            let refused = first_secret(&items, |_| Err(code));
            assert_eq!(refused.unwrap_err(), KeyProblem::Refused);
        }
        let second = first_secret(&items, |item| {
            if *item == items[1] {
                Ok(b"key".to_vec())
            } else {
                Err(ITEM_NOT_FOUND)
            }
        });
        assert_eq!(second.unwrap().as_slice(), b"key");
        assert_eq!(
            first_secret(&[], |_| Ok(b"key".to_vec())).unwrap_err(),
            KeyProblem::Absent
        );
    }

    #[test]
    fn browsers_name_their_keychain_items() {
        assert_eq!(
            keychain_service("chrome").as_deref(),
            Some("Chrome Safe Storage")
        );
        assert_eq!(keychain_service("arc").as_deref(), Some("Arc Safe Storage"));
        assert_eq!(keychain_service("safari"), None);
    }
}
