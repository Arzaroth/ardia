use notify::EventKind;
use std::time::Duration;

pub(super) const DEBOUNCE: Duration = Duration::from_millis(25);

pub(super) fn is_edit(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) | EventKind::Any
    )
}
