#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SymKind {
    #[cfg(unix)]
    Text,
    #[cfg(unix)]
    Const,
    Data,
    #[cfg(unix)]
    Tlv,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BaseSym {
    pub(crate) unslid_addr: u64,
    pub(crate) kind: SymKind,
    pub(crate) exported: bool,
}
