//! What the core has no hands for: the network, the disk while a download runs, the system.

#![expect(
    clippy::result_large_err,
    reason = "a trouble carries the whole answer of a server, and is made once per connection at most"
)]

pub mod awake;
pub mod door;
mod grab;
mod host;
mod http;
mod inside;
mod media;
pub mod notify;
pub mod sound;
pub mod system;
mod trouble;
mod veins;

use std::sync::{Mutex, MutexGuard, PoisonError};

pub use self::host::Host;
pub use self::inside::Inside;

/// A thread that panicked with the lock left the data in one of its valid states: nothing here
/// changes it in more than one step.
fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Two digits for each byte.
fn hex(bytes: &[u8]) -> String {
    let digit = |half: u8| char::from_digit(half.into(), 16).unwrap_or_default();
    let digits = bytes
        .iter()
        .flat_map(|byte| [digit(byte >> 4), digit(byte & 15)]);
    digits.collect()
}
