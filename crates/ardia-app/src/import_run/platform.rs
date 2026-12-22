use ardia_platform::OsKind;
use ardia_state::platform_copy::SECRET_STORE;

use crate::import_readers::chromium_secrets::KeyProblem;

use crate::platform::browser_import as browser;

pub(super) use browser::{dia_tabs_from_dia, read_dia_sidebar, read_safari};

pub(super) fn unlock_problem(name: &str, problem: KeyProblem) -> String {
    match problem {
        KeyProblem::Absent => format!(
            "{name}'s key isn't in {SECRET_STORE}, so its passwords, cookies and payment cards can't be decrypted. Skip the encrypted data to import everything else."
        ),
        KeyProblem::Refused => unlock_refused(name),
    }
}

pub(super) fn secrets_left_behind(name: &str, secrets: &str, problem: KeyProblem) -> String {
    let why = match (problem, OsKind::current()) {
        (KeyProblem::Absent, _) => format!("its key isn't in {SECRET_STORE}"),
        (KeyProblem::Refused, OsKind::Mac) => "macOS didn't allow access to its key".to_owned(),
        (KeyProblem::Refused, OsKind::Linux) => {
            "the system keyring didn't allow access to its key".to_owned()
        }
        (KeyProblem::Refused, OsKind::Windows) => {
            "Windows didn't open its key for this user".to_owned()
        }
    };
    format!("{name}'s {secrets} weren't imported: {why}.")
}

fn unlock_refused(name: &str) -> String {
    match OsKind::current() {
        OsKind::Mac => format!(
            "macOS didn't allow access to {name}'s keychain item. Try again, or skip the encrypted data."
        ),
        OsKind::Linux => format!(
            "The system keyring didn't allow access to {name}'s key. Unlock your keyring and try again, or skip the encrypted data."
        ),
        OsKind::Windows => format!(
            "Windows didn't open {name}'s encryption key for this user. Try again, or skip the encrypted data."
        ),
    }
}
