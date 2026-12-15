// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! An atomic `u64` cell with functional compare-and-swap updates.

use std::convert::Infallible;
use std::fmt;

use qubit_atomic::Atomic;

/// An atomic `u64` cell with reusable compare-and-swap update loops.
///
/// `CasCell::default()` initializes the state word to `0`. Because the type is
/// annotated with `#[repr(transparent)]` around `qubit_atomic::Atomic<u64>`, it
/// has the exact same size and alignment as [`std::sync::atomic::AtomicU64`]
/// (and `u64` on targets where 64-bit atomics have 64-bit alignment) on targets
/// that support native 64-bit atomics.
///
/// Primitive operations use fixed synchronization orderings:
///
/// - [`Self::load`] uses `Acquire` ordering;
/// - [`Self::store`] uses `Release` ordering;
/// - [`Self::swap`] uses `AcqRel` ordering;
/// - [`Self::compare_set`] performs a strong compare-and-exchange with `AcqRel`
///   ordering on success and `Acquire` ordering on failure;
/// - [`fmt::Debug`] reads the state with `Relaxed` ordering for diagnostics
///   only and does not establish cross-thread happens-before edges.
///
/// Update closures passed to [`Self::update`] and [`Self::try_update`] may run
/// multiple times when concurrent writers cause CAS conflicts. They should
/// derive their result only from the supplied state and avoid non-idempotent
/// side effects. When a speculative attempt loses a CAS race, the business
/// output constructed by that attempt is dropped immediately before retrying.
///
/// Functional updates retry without fairness or a completion bound. Sustained
/// contention can therefore delay an update indefinitely. Comparisons use only
/// the current `u64` value and do not detect ABA changes; callers that must
/// detect an intermediate change should encode a generation counter in the
/// state word.
///
/// # Examples
///
/// ```
/// use qubit_fast_cas::CasCell;
///
/// static GLOBAL: CasCell = CasCell::new(1);
///
/// let previous = GLOBAL.update(|current| (current + 1, current));
/// assert_eq!(previous, 1);
/// assert_eq!(GLOBAL.load(), 2);
/// ```
#[derive(Default)]
#[repr(transparent)]
pub struct CasCell {
    /// Atomic state word owned by this cell.
    state: Atomic<u64>,
}

/// Formats the state using a relaxed atomic read.
impl fmt::Debug for CasCell {
    /// Writes the state value obtained with `Relaxed` ordering.
    ///
    /// # Parameters
    ///
    /// - `f`: Formatter that receives the `CasCell` representation.
    ///
    /// # Returns
    ///
    /// The formatting result returned by `f`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CasCell")
            .field("state", &self.state.load_relaxed())
            .finish()
    }
}

impl CasCell {
    /// Creates a cell initialized with `value`.
    ///
    /// Usable in `const` and `static` items as well as at runtime.
    ///
    /// # Parameters
    ///
    /// - `value`: Initial state word.
    ///
    /// # Returns
    ///
    /// A new cell containing `value`.
    ///
    /// # Examples
    ///
    /// ```
    /// use qubit_fast_cas::CasCell;
    ///
    /// static STATE: CasCell = CasCell::new(7);
    /// assert_eq!(STATE.load(), 7);
    /// ```
    #[must_use]
    #[inline]
    pub const fn new(value: u64) -> Self {
        Self {
            state: Atomic::<u64>::const_new(value),
        }
    }

    /// Loads the current state word with `Acquire` ordering.
    ///
    /// # Returns
    ///
    /// The currently stored value.
    #[must_use]
    #[inline]
    pub fn load(&self) -> u64 {
        self.state.load()
    }

    /// Stores a state word with `Release` ordering.
    ///
    /// # Parameters
    ///
    /// - `value`: Value to store.
    #[inline]
    pub fn store(&self, value: u64) {
        self.state.store(value);
    }

    /// Atomically replaces the state word with `AcqRel` ordering and returns
    /// its previous value.
    ///
    /// # Parameters
    ///
    /// - `value`: Replacement value.
    ///
    /// # Returns
    ///
    /// The value stored before the swap.
    #[must_use]
    #[inline]
    pub fn swap(&self, value: u64) -> u64 {
        self.state.swap(value)
    }

    /// Replaces `expected` with `next` when the current value matches, using a
    /// strong compare-and-exchange (`AcqRel` on success, `Acquire` on failure).
    ///
    /// # Parameters
    ///
    /// - `expected`: Value required for the update to succeed.
    /// - `next`: Replacement value.
    ///
    /// # Returns
    ///
    /// `Ok(())` when the value was replaced.
    ///
    /// # Errors
    ///
    /// Returns `Err(actual)` with the `Acquire`-loaded current value when it
    /// differs from `expected`.
    #[inline]
    pub fn compare_set(&self, expected: u64, next: u64) -> Result<(), u64> {
        self.state.compare_exchange(expected, next).map(|_| ())
    }

    /// Repeatedly computes and installs a new state until a strong CAS commits.
    ///
    /// Reads the initial state with `Acquire` ordering and commits `(next, _)`
    /// via a strong compare-and-exchange (`AcqRel` on success, `Acquire` on
    /// failure), even when `next == current`. The closure may run multiple
    /// times after CAS conflicts; whenever an attempt loses the CAS race, the
    /// speculative output `R` produced by that attempt is dropped immediately
    /// before the next retry. Only the output from the committed attempt is
    /// returned.
    ///
    /// This unbounded loop does not guarantee fairness or completion under
    /// sustained contention.
    ///
    /// # Type Parameters
    ///
    /// - `R`: Business output returned by the committed transition.
    /// - `F`: Reusable closure that computes the replacement state and output.
    ///
    /// # Parameters
    ///
    /// - `operation`: State transition evaluated for each observed value.
    ///
    /// # Returns
    ///
    /// The business output from the successfully committed transition.
    ///
    /// # Panics
    ///
    /// Propagates any panic raised by `operation`. If `operation` panics while
    /// computing a candidate transition, no CAS write runs for that attempt and
    /// the shared state is left unchanged by it (any outputs from earlier lost
    /// attempts have already been dropped). If a value captured by `operation`
    /// panics in its destructor while `operation` is dropped after a successful
    /// CAS commit, the state update has already been committed and is not
    /// rolled back.
    #[inline]
    pub fn update<R, F>(&self, mut operation: F) -> R
    where
        F: FnMut(u64) -> (u64, R),
    {
        match self.try_update(|current| Ok::<(u64, R), Infallible>(operation(current))) {
            Ok(output) => output,
            Err(error) => match error {},
        }
    }

    /// Repeatedly computes and installs a fallible state transition.
    ///
    /// Reads the initial state with `Acquire` ordering. When `operation`
    /// returns `Ok((next, output))`, commits `next` via a strong
    /// compare-and-exchange (`AcqRel` on success, `Acquire` on failure), even
    /// when `next == current`; if that CAS loses a race, `output` is dropped
    /// immediately before retrying with the newly observed `Acquire`-loaded
    /// value. When `operation` returns `Err(error)`, the loop stops immediately
    /// without performing any read-modify-write operation, so synchronization
    /// on the error path carries only the `Acquire` load that observed that
    /// state.
    ///
    /// CAS conflicts retry without an attempt limit, fairness guarantee, or
    /// completion bound under sustained contention. The closure may run more
    /// than once and should avoid non-idempotent side effects.
    ///
    /// # Type Parameters
    ///
    /// - `R`: Business output returned by the committed transition.
    /// - `E`: Business error that stops the transition without retrying.
    /// - `F`: Reusable closure that computes a fallible replacement state and
    ///   output.
    ///
    /// # Parameters
    ///
    /// - `operation`: Fallible transition evaluated for each observed value.
    ///
    /// # Returns
    ///
    /// The business output from the successfully committed transition.
    ///
    /// # Errors
    ///
    /// Returns the business error produced by `operation` without mutating the
    /// cell or retrying.
    ///
    /// # Panics
    ///
    /// Propagates any panic raised by `operation`. A panic inside `operation`
    /// occurs before the CAS write for that attempt, leaving the state
    /// unchanged by that attempt. If a value captured by `operation` panics
    /// while being dropped after a successful CAS commit, the committed state
    /// update is not rolled back.
    #[inline]
    pub fn try_update<R, E, F>(&self, operation: F) -> Result<R, E>
    where
        F: FnMut(u64) -> Result<(u64, R), E>,
    {
        self.state.try_update_with_strong_cas(operation)
    }
}
