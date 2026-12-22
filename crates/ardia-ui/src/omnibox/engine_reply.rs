#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum EngineReply {
    #[default]
    NeverAsked,
    NotDue,
    Due(String),
    Missing,
}

impl EngineReply {
    pub(super) fn is_due(&self, typed: &str) -> bool {
        matches!(self, Self::Due(due) if due == typed)
    }

    pub(super) fn reset(&mut self) {
        if *self != Self::NeverAsked {
            *self = Self::NotDue;
        }
    }

    pub(super) fn expect(&mut self, typed: String) {
        if matches!(self, Self::NotDue | Self::Due(_)) {
            *self = Self::Due(typed);
        }
    }

    pub(super) fn stop_waiting(&mut self) {
        if matches!(self, Self::Due(_)) {
            *self = Self::NotDue;
        }
    }

    pub(super) fn never_came(&mut self) {
        if *self != Self::NeverAsked {
            *self = Self::Missing;
        }
    }
}
