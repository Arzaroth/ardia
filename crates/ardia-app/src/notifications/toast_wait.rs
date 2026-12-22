use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

fn until_expiry(oldest: Option<Duration>, lifetime: Duration) -> Option<Duration> {
    oldest.map(|age| lifetime.saturating_sub(age))
}

pub(crate) fn next_job<T>(
    inbox: &Receiver<T>,
    oldest: Option<Duration>,
    lifetime: Duration,
) -> Result<T, RecvTimeoutError> {
    match until_expiry(oldest, lifetime) {
        Some(left) => inbox.recv_timeout(left),
        None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const DAY: Duration = Duration::from_secs(24 * 3600);

    #[test]
    fn a_shown_toast_wakes_its_worker_once_a_day_and_no_toast_never_does() {
        let mut age = Duration::ZERO;
        let mut wakes = 0;
        while age < DAY {
            age += until_expiry(Some(age), DAY).expect("a shown toast expires");
            wakes += 1;
        }
        assert_eq!((wakes, age), (1, DAY));
        assert_eq!(until_expiry(None, DAY), None);
    }

    #[test]
    fn jobs_an_expired_toast_and_a_closed_inbox_all_end_the_wait() {
        let (jobs, inbox) = mpsc::channel();
        jobs.send(7).unwrap();
        assert_eq!(next_job(&inbox, None, DAY), Ok(7));
        assert_eq!(
            next_job(&inbox, Some(DAY), DAY),
            Err(RecvTimeoutError::Timeout)
        );
        drop(jobs);
        assert_eq!(
            next_job(&inbox, None, DAY),
            Err(RecvTimeoutError::Disconnected)
        );
    }
}
