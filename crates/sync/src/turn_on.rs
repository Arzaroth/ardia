use std::path::Path;

use super::{SyncEngine, TurnOnError, vault};

const HOLDS_DATA: &str = "it already holds synced data. Enter your recovery phrase to join it.";

impl SyncEngine {
    pub fn turn_on(&self, folder: &str) -> Result<(), TurnOnError> {
        self.set_up_in(folder, true)
    }

    pub fn turn_on_in_empty(&self, folder: &str) -> Result<(), TurnOnError> {
        self.set_up_in(folder, false)
    }

    pub(super) fn check_location(
        &self,
        location: &str,
        beside_data: bool,
    ) -> Result<(), TurnOnError> {
        let holds_data = match self.remote_store(location) {
            Some(_) if beside_data => return Ok(()),
            Some(storage) => storage
                .chains()
                .map(|chains| !chains.is_empty())
                .map_err(|problem| problem.to_string()),
            None => {
                vault::has_sync_data(Path::new(location)).map_err(|problem| problem.to_string())
            }
        };
        match holds_data {
            Ok(true) if !beside_data => Err(TurnOnError::Folder(HOLDS_DATA.to_owned())),
            Ok(_) => Ok(()),
            Err(problem) => Err(TurnOnError::Folder(problem)),
        }
    }
}
