use std::path::Path;

use ardia_import_readers::chromium_secrets::{Key, KeyProblem};

pub fn unlock(_browser: &str, _user_data: Option<&Path>) -> Result<Key, KeyProblem> {
    Err(KeyProblem::Refused)
}
