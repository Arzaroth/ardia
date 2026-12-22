use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

const RECHECK_AFTER_SLEEP: Duration = Duration::from_secs(3600);

fn until_recheck(oldest: Option<Duration>, lifetime: Duration) -> Option<Duration> {
    oldest.map(|age| lifetime.saturating_sub(age).min(RECHECK_AFTER_SLEEP))
}

pub(crate) fn next_job<T>(
    inbox: &Receiver<T>,
    oldest: Option<Duration>,
    lifetime: Duration,
) -> Result<T, RecvTimeoutError> {
    match until_recheck(oldest, lifetime) {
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
    fn a_shown_toast_wakes_its_worker_hourly_and_no_toast_never_does() {
        let mut age = Duration::ZERO;
        let mut wakes = 0;
        while age < DAY {
            age += until_recheck(Some(age), DAY).expect("a shown toast expires");
            wakes += 1;
        }
        assert_eq!((wakes, age), (24, DAY));
        assert_eq!(until_recheck(None, DAY), None);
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
