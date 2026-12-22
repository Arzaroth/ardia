#[cfg(any(test, feature = "test-hooks"))]
mod counting;
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) use counting::bookmark;
#[cfg(any(test, feature = "test-hooks"))]
pub use counting::{Looked, counted};

#[cfg(not(any(test, feature = "test-hooks")))]
#[inline(always)]
pub(crate) fn bookmark<T>(node: T) -> T {
    node
}
