use super::platform::new_xkb_context;
use std::{
    env,
    ffi::OsString,
    io,
    thread::{self, JoinHandle},
};
use xkbcommon::xkb::compose::{self, State, Table};

struct OnlyReference(Table);

unsafe impl Send for OnlyReference {}

type Loading = JoinHandle<Option<OnlyReference>>;

pub(super) struct Compose {
    loading: Option<Loading>,
    state: Option<State>,
}

impl Compose {
    pub(super) fn load() -> Self {
        match on_worker(read_table) {
            Ok(loading) => Self {
                loading: Some(loading),
                state: None,
            },
            Err(_) => Self {
                loading: None,
                state: read_table().map(start),
            },
        }
    }

    pub(super) fn take(&mut self) -> Option<State> {
        if let Some(loading) = self.loading.take() {
            self.state = match loading.join() {
                Ok(table) => table.map(|OnlyReference(table)| start(table)),
                Err(_) => read_table().map(start),
            };
        }
        self.state.take()
    }

    pub(super) fn put_back(&mut self, state: State) {
        self.state = Some(state);
    }

    pub(super) fn loaded(&mut self) -> Option<&mut State> {
        self.state.as_mut()
    }
}

fn on_worker(read: impl FnOnce() -> Option<Table> + Send + 'static) -> io::Result<Loading> {
    thread::Builder::new()
        .name("compose-table".into())
        .spawn(move || read().map(OnlyReference))
}

fn start(table: Table) -> State {
    State::new(&table, compose::STATE_NO_FLAGS)
}

fn read_table() -> Option<Table> {
    let context = new_xkb_context()
        .inspect_err(|error| log::error!("the compose table wasn't read: {error:#}"))
        .ok()?;
    env::var_os("LC_CTYPE")
        .into_iter()
        .chain([OsString::from("C")])
        .find_map(|locale| {
            Table::new_from_locale(&context, &locale, compose::COMPILE_NO_FLAGS).ok()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use xkbcommon::xkb::{Keysym, Status};

    fn acute_table() -> Option<Table> {
        Table::new_from_buffer(
            &new_xkb_context().ok()?,
            "<dead_acute> <e> : \"é\" eacute\n",
            "en_US.UTF-8",
            compose::FORMAT_TEXT_V1,
            compose::COMPILE_NO_FLAGS,
        )
        .ok()
    }

    fn press(compose: &mut Compose, keysym: Keysym) -> (Status, Option<String>) {
        let mut state = compose.take().expect("the table loads");
        state.feed(keysym);
        let result = (state.status(), state.utf8());
        compose.put_back(state);
        result
    }

    #[test]
    fn keys_pressed_before_the_table_is_ready_still_compose() {
        let (allow, allowed) = mpsc::channel();
        let mut compose = Compose {
            loading: on_worker(move || {
                allowed.recv().ok()?;
                acute_table()
            })
            .ok(),
            state: None,
        };
        assert!(compose.loaded().is_none());
        allow.send(()).unwrap();

        assert_eq!(press(&mut compose, Keysym::dead_acute).0, Status::Composing);
        assert_eq!(
            press(&mut compose, Keysym::e),
            (Status::Composed, Some("é".into()))
        );
    }

    #[test]
    fn a_reset_forgets_a_half_typed_sequence_and_keeps_the_table() {
        let mut compose = Compose {
            loading: on_worker(acute_table).ok(),
            state: None,
        };
        press(&mut compose, Keysym::dead_acute);
        compose.loaded().unwrap().reset();

        assert_eq!(press(&mut compose, Keysym::e).0, Status::Nothing);
        press(&mut compose, Keysym::dead_acute);
        assert_eq!(press(&mut compose, Keysym::e).0, Status::Composed);
    }

    #[test]
    fn a_missing_table_leaves_keys_uncomposed() {
        let mut compose = Compose {
            loading: on_worker(|| None).ok(),
            state: None,
        };
        assert!(compose.take().is_none());
        assert!(compose.take().is_none());
    }
}
