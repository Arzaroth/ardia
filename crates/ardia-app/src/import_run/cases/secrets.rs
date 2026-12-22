use super::*;
use crate::import_readers::chromium_secrets::{KeyProblem, Outcome};
use ardia_state::platform_copy::SECRET_STORE;

fn read_without_key(problem: KeyProblem) -> ReadProfile {
    let mut plan = plan_for(
        "arc",
        "home/Library/Application Support/Arc/User Data/Default",
        &["passwords"],
    );
    plan.source_name = "Arc".into();
    let mut read = ReadProfile::default();
    read::chromium::read_secrets(
        &plan,
        &plan.profiles[0],
        &Err(problem),
        &AtomicBool::new(false),
        &mut read,
    );
    read
}

#[test]
fn passwords_left_behind_for_want_of_a_key_say_why_and_never_send_anyone_to_the_browser() {
    let absent = read_without_key(KeyProblem::Absent);
    let said = format!("Arc's passwords weren't imported: its key isn't in {SECRET_STORE}.");
    assert_eq!(absent.notes, std::slice::from_ref(&said));
    assert_eq!(absent.passwords.unwrap().unwrap_err(), said);
    let refused = read_without_key(KeyProblem::Refused);
    assert!(refused.passwords.unwrap().is_err());
    assert_ne!(refused.notes, [said]);
    for problem in [KeyProblem::Absent, KeyProblem::Refused] {
        let step = platform::unlock_problem("Arc", problem);
        for text in [&step, &read_without_key(problem).notes[0]] {
            let text = text.to_lowercase();
            assert!(
                !text.contains("open arc") && !text.contains("unlock arc"),
                "{text}"
            );
        }
    }
    let gone = platform::unlock_problem("Arc", KeyProblem::Absent);
    assert!(gone.contains("Skip the encrypted data") && !gone.contains("Try again"));
}

#[test]
fn passwords_only_the_browser_itself_can_open_say_so() {
    let mut read = ReadProfile::default();
    let sealed = |app_only| Outcome::<u8> {
        items: Vec::new(),
        undecryptable: 2,
        app_only,
    };
    assert!(read::chromium::decrypted(sealed(2), "password", "Arc", &mut read).is_err());
    assert!(read::chromium::decrypted(sealed(1), "password", "Arc", &mut read).is_err());
    assert_eq!(
        read.notes,
        [
            "2 passwords from Arc couldn't be decrypted: on Windows, only Arc itself can do that.",
            "2 passwords from Arc couldn't be decrypted."
        ]
    );
}
