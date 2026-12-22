#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RemoteRows {
    #[default]
    Settled,
    Awaited,
}
