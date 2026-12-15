// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Decision values returned by fast compare-and-swap operations.

/// Decision returned by one [`crate::FastCas`] operation attempt.
///
/// The operation may be called multiple times when CAS conflicts happen, so it
/// should be deterministic and free of non-idempotent side effects.
///
/// # Type Parameters
///
/// - `R`: Business output returned when the operation succeeds.
/// - `E`: Business error returned when the operation aborts.
///
/// # Examples
///
/// ```
/// use qubit_fast_cas::FastCasDecision;
///
/// let decision = FastCasDecision::<&str, ()>::update(2, "done");
/// assert!(matches!(decision, FastCasDecision::Update { next: 2, output: "done" }));
/// ```
#[must_use]
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum FastCasDecision<R, E> {
    /// Replace the current state with `next` via a strong `AcqRel`/`Acquire`
    /// compare-and-set (even when `next` equals the observed state) and return
    /// `output` after the CAS write succeeds.
    ///
    /// If the CAS loses a concurrent race, `output` is dropped before the
    /// executor spins, yields, or returns [`crate::FastCasError::Conflict`].
    Update {
        /// State code to install.
        next: u64,

        /// Business output returned after success, or dropped if this attempt's
        /// CAS loses a race.
        output: R,
    },

    /// Complete successfully without performing a read-modify-write operation.
    ///
    /// Synchronization on this path carries only the `Acquire` load that
    /// observed the current state.
    Finish {
        /// Business output returned immediately.
        output: R,
    },

    /// Stop immediately without performing a read-modify-write operation.
    ///
    /// Synchronization on this path carries only the `Acquire` load that
    /// observed the current state.
    Abort {
        /// Business error returned to the caller.
        error: E,
    },
}

impl<R, E> FastCasDecision<R, E> {
    /// Creates an update decision.
    ///
    /// # Parameters
    ///
    /// - `next`: State code to install.
    /// - `output`: Business output returned after the CAS succeeds.
    ///
    /// # Returns
    ///
    /// An update decision.
    #[inline]
    pub const fn update(next: u64, output: R) -> Self {
        Self::Update { next, output }
    }

    /// Creates a finish decision.
    ///
    /// # Parameters
    ///
    /// - `output`: Business output returned without writing.
    ///
    /// # Returns
    ///
    /// A finish decision.
    #[inline]
    pub const fn finish(output: R) -> Self {
        Self::Finish { output }
    }

    /// Creates an abort decision.
    ///
    /// # Parameters
    ///
    /// - `error`: Business error returned to the caller.
    ///
    /// # Returns
    ///
    /// An abort decision.
    #[inline]
    pub const fn abort(error: E) -> Self {
        Self::Abort { error }
    }
}
