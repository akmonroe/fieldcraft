//! Headless picture drawing is wired through [`crate::view`] in FieldCraft; the Android shell
//! only needs a drain hook on exit so teardown matches SolidCraft's lifecycle API.

use std::time::Duration;

/// Wait up to `within` for in-flight headless pictures. The desktop blocks on a GPU gate;
/// Android has none yet, so shutdown always succeeds.
pub fn close(_within: Duration) -> bool {
    true
}