//! Cache immutable discoveries while allowing transient reads to recover.
use std::{
    io,
    time::{Duration, Instant},
};

const RETRY_DELAY: Duration = Duration::from_secs(2);

#[derive(Debug)]
struct Failure {
    kind: io::ErrorKind,
    message: String,
    retry_at: Option<Instant>,
}

#[derive(Debug)]
pub(crate) struct DiscoveryCache<T> {
    value: Option<T>,
    failure: Option<Failure>,
}

impl<T> Default for DiscoveryCache<T> {
    fn default() -> Self {
        Self {
            value: None,
            failure: None,
        }
    }
}

impl<T> DiscoveryCache<T> {
    pub(crate) fn get_or_try_init(
        &mut self,
        now: Instant,
        discover: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<&T> {
        if let Some(failure) = &self.failure {
            if failure.retry_at.is_none_or(|retry| now < retry) {
                return Err(io::Error::new(failure.kind, failure.message.clone()));
            }
        }
        if self.value.is_none() {
            match discover() {
                Ok(value) => {
                    self.value = Some(value);
                    self.failure = None;
                }
                Err(error) => {
                    let permanent = matches!(
                        error.kind(),
                        io::ErrorKind::InvalidData | io::ErrorKind::Unsupported
                    );
                    self.failure = Some(Failure {
                        kind: error.kind(),
                        message: error.to_string(),
                        retry_at: (!permanent).then_some(now + RETRY_DELAY),
                    });
                    return Err(error);
                }
            }
        }
        self.value
            .as_ref()
            .ok_or_else(|| io::Error::other("Discovery cache did not initialize"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_errors_back_off_then_recover_without_losing_their_kind() {
        let mut cache = DiscoveryCache::default();
        let now = Instant::now();
        assert_eq!(
            cache
                .get_or_try_init(now, || Err::<usize, _>(io::Error::from(
                    io::ErrorKind::Interrupted
                )))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(
            cache
                .get_or_try_init(now + Duration::from_millis(100), || panic!("must back off"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(
            *cache.get_or_try_init(now + RETRY_DELAY, || Ok(42)).unwrap(),
            42
        );
        assert_eq!(
            *cache
                .get_or_try_init(now + RETRY_DELAY * 2, || panic!("success must be reused"))
                .unwrap(),
            42
        );
    }

    #[test]
    fn unsupported_layouts_stay_cached_until_the_session_is_replaced() {
        let mut cache = DiscoveryCache::<usize>::default();
        let now = Instant::now();
        assert!(cache
            .get_or_try_init(now, || Err(io::Error::from(io::ErrorKind::InvalidData)))
            .is_err());
        assert!(cache
            .get_or_try_init(now + Duration::from_secs(60), || panic!(
                "layout is unchanged"
            ))
            .is_err());
        assert_eq!(
            *DiscoveryCache::default()
                .get_or_try_init(now, || Ok(7))
                .unwrap(),
            7
        );
    }
}
