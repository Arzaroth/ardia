use super::*;

impl RemoteStore for Drive {
    fn sealed_limit(&self) -> usize {
        MEDIA_LIMIT
    }

    fn chains(&self) -> Result<HashSet<String>, RemoteError> {
        Ok(Drive::chains(self)?)
    }

    fn state(&self, chain: &str) -> Result<bool, RemoteError> {
        Ok(Drive::state(self, chain)?)
    }

    fn create_chain(&self, chain: &str) -> Result<(), RemoteError> {
        Ok(Drive::create_chain(self, chain)?)
    }

    fn delete_chain(&self, chain: &str) -> Result<(), RemoteError> {
        Ok(Drive::delete_chain(self, chain)?)
    }

    fn scope(&self, chain: &str, scope: &str) -> Result<BTreeMap<String, Vec<Entry>>, RemoteError> {
        Ok(Drive::scope(self, chain, scope)?)
    }

    fn candidates(&self, chain: &str, scope: &str, id: &str) -> Result<Vec<Entry>, RemoteError> {
        Ok(Drive::candidates(self, chain, scope, id)?)
    }

    fn write(
        &self,
        chain: &str,
        scope: &str,
        id: &str,
        data: &[u8],
        access: &Access,
    ) -> Result<(), RemoteError> {
        Ok(Drive::write(self, chain, scope, id, data, access)?)
    }

    fn download(&self, row: &Entry) -> Result<Option<Vec<u8>>, RemoteError> {
        Ok(Drive::download(self, row)?)
    }

    fn delete(&self, row: &Entry) -> Result<(), RemoteError> {
        Ok(Drive::delete(self, row)?)
    }

    fn begin_read(&self) {
        Drive::begin_read(self);
    }

    fn prioritize(
        &self,
        scope: &str,
        by_name: BTreeMap<String, Vec<Entry>>,
    ) -> Vec<(String, Vec<Entry>)> {
        Drive::prioritize(self, scope, by_name)
    }

    fn has_read_time(&self) -> bool {
        Drive::has_read_time(self)
    }

    fn admit_read(&self, scope: &str, id: &str, size: u64) -> bool {
        Drive::admit_read(self, scope, id, size)
    }

    fn finish_read(&self, scope: &str) {
        Drive::finish_read(self, scope);
    }

    fn rejected(&self, row: &Entry) -> bool {
        Drive::rejected(self, row)
    }

    fn reject_copy(&self, row: Entry) {
        Drive::reject_copy(self, row);
    }
}
