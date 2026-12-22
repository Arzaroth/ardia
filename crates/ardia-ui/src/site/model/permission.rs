#[derive(Clone, Debug, Default, PartialEq)]
pub struct PermissionAsk {
    pub id: String,
    pub origin: String,
    pub permissions: Vec<String>,
    pub temporary: bool,
}
