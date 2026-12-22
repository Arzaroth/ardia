#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum EngineReply {
    #[default]
    NotDue,
    Due(String),
    Missing,
    Late(String),
}

impl EngineReply {
    pub(super) fn is_due(&self, typed: &str) -> bool {
        matches!(self, Self::Due(due) if due == typed)
    }

    pub(super) fn is_late(&self, typed: &str) -> bool {
        matches!(self, Self::Late(late) if late == typed)
    }

    pub(super) fn expect(&mut self, typed: String) {
        if *self != Self::Missing {
            *self = Self::Due(typed);
        }
    }

    pub(super) fn came(&mut self, typed: String) {
        *self = if self.is_due(&typed) {
            Self::NotDue
        } else {
            Self::Late(typed)
        };
    }

    pub(super) fn never_came(&mut self) {
        *self = Self::Missing;
    }

    pub(super) fn stop_waiting(&mut self) {
        if *self != Self::Missing {
            *self = Self::NotDue;
        }
    }

    pub(super) fn reset(&mut self) {
        *self = Self::NotDue;
    }
}
