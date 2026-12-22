#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnreadReason {
    Looking,
    NoAnswer,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreadBrowser {
    pub id: String,
    pub name: String,
    pub reason: UnreadReason,
}
