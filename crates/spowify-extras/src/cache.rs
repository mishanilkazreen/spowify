//! Remembers answers in memory, one request at a time for each, and waits when Spotify asks to.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use crate::error::{Error, Result};
use crate::link::{Call, Link, Service};

pub const DEFAULT_WAIT: Duration = Duration::from_secs(60);
pub const MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);
/// How long before a refused query is tried again.
const REFUSED_WAIT: Duration = Duration::from_secs(60 * 60);
const CALL_TIMEOUT: Duration = Duration::from_secs(20);

type Slot<T> = Arc<tokio::sync::Mutex<Option<(Instant, Arc<T>)>>>;

/// The latest answers of one kind.
pub struct Shelf<T> {
    lifetime: Duration,
    capacity: usize,
    /// Most recently used first.
    slots: Mutex<VecDeque<(String, Slot<T>)>>,
}

impl<T> Shelf<T> {
    pub fn new(lifetime: Duration, capacity: usize) -> Self {
        Self {
            lifetime,
            capacity,
            slots: Mutex::default(),
        }
    }

    /// Returns the answer for `key`, loading it if it is missing or old. Callers who ask while it
    /// loads share the answer.
    pub async fn get(&self, key: &str, load: impl Future<Output = Result<T>>) -> Result<Arc<T>> {
        let asked = Instant::now();
        let slot = self.slot(key);
        let mut held = slot.lock().await;
        if let Some((loaded, value)) = held.as_ref()
            && (loaded.elapsed() < self.lifetime || *loaded > asked)
        {
            return Ok(Arc::clone(value));
        }
        let value = Arc::new(load.await?);
        *held = Some((Instant::now(), Arc::clone(&value)));
        Ok(value)
    }

    fn slot(&self, key: &str) -> Slot<T> {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let known = slots.iter().position(|(known, _)| known == key);
        let entry = known
            .and_then(|index| slots.remove(index))
            .unwrap_or_else(|| (key.to_owned(), Slot::default()));
        let slot = Arc::clone(&entry.1);
        slots.push_front(entry);
        slots.truncate(self.capacity);
        slot
    }
}

/// What must not be asked yet.
#[derive(Default)]
pub struct Limits {
    services: Mutex<HashMap<Service, Instant>>,
    refused: Mutex<HashMap<String, Instant>>,
}

impl Limits {
    /// Sends `call`, unless Spotify asked to wait or refused this query lately.
    pub async fn call(&self, link: &impl Link, call: &Call) -> Result<Vec<u8>> {
        let service = call.service();
        if let Some(until) = lock(&self.services).get(&service) {
            let left = until.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                return Err(Error::RateLimited {
                    retry_after_secs: left.as_secs().max(1),
                });
            }
        }
        let refused = call
            .operation()
            .and_then(|name| lock(&self.refused).get(name).copied());
        if refused.is_some_and(|until| until > Instant::now()) {
            return Err(Error::QueryRefused);
        }
        let Ok(answer) = tokio::time::timeout(CALL_TIMEOUT, link.call(call)).await else {
            // librespot sleeps out Spotify's short waits itself, so a limit can look like this.
            self.wait(service, DEFAULT_WAIT);
            return Err(Error::Network);
        };
        match &answer {
            Err(Error::RateLimited { retry_after_secs }) => {
                self.wait(
                    service,
                    Duration::from_secs(*retry_after_secs).min(MAX_WAIT),
                );
            }
            Err(Error::QueryRefused) => {
                if let Some(name) = call.operation() {
                    tracing::warn!(name, "Spotify refused a query");
                    lock(&self.refused).insert(name.to_owned(), Instant::now() + REFUSED_WAIT);
                }
            }
            Err(_) if link.is_closed() => return Err(Error::NotAvailable),
            _ => {}
        }
        answer
    }

    fn wait(&self, service: Service, wait: Duration) {
        lock(&self.services).insert(service, Instant::now() + wait);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
