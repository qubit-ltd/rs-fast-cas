// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Successful fast compare-and-swap results.

mod internal;

use internal::FastCasSuccessKind;

/// Successful [`crate::FastCas`] result carrying its state transition and
/// output.
///
/// # Type Parameters
///
/// - `R`: Business output produced by the successful operation.
///
/// # Examples
///
/// ```
/// use qubit_fast_cas::{FastCas, FastCasDecision, FastCasState};
///
/// let state = FastCasState::new(7);
/// let success = FastCas::once()
///     .execute(&state, |current| FastCasDecision::<_, ()>::Update {
///         next: current + 1,
///         output: "saved",
///     })
///     .expect("the update should succeed");
///
/// assert_eq!(success.previous(), 7);
/// assert_eq!(success.current(), 8);
/// assert_eq!(success.output(), &"saved");
/// ```
#[must_use = "fast CAS success results carry transition metadata and output"]
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct FastCasSuccess<R> {
    /// State observed by the successful attempt.
    previous: u64,
    /// State after completion.
    current: u64,
    /// Business output.
    output: R,
    /// Number of attempts consumed.
    attempts: u32,
    /// Decision path that produced the success.
    kind: FastCasSuccessKind,
}

impl<R> FastCasSuccess<R> {
    /// Creates a successful update result.
    ///
    /// # Parameters
    ///
    /// - `previous`: State observed by the successful attempt.
    /// - `current`: State after completion.
    /// - `output`: Business output.
    /// - `attempts`: Number of attempts consumed.
    ///
    /// # Returns
    ///
    /// A successful update result value.
    #[inline]
    pub(crate) const fn updated(previous: u64, current: u64, output: R, attempts: u32) -> Self {
        Self {
            previous,
            current,
            output,
            attempts,
            kind: FastCasSuccessKind::Updated,
        }
    }

    /// Creates a successful finish result.
    ///
    /// # Parameters
    ///
    /// - `current`: State observed when the operation finished.
    /// - `output`: Business output.
    /// - `attempts`: Number of attempts consumed.
    ///
    /// # Returns
    ///
    /// A successful finish result value.
    #[inline]
    pub(crate) const fn finished(current: u64, output: R, attempts: u32) -> Self {
        Self {
            previous: current,
            current,
            output,
            attempts,
            kind: FastCasSuccessKind::Finished,
        }
    }

    /// Returns the state observed before successful completion.
    ///
    /// # Returns
    ///
    /// The state code read by the successful attempt.
    #[must_use]
    #[inline]
    pub const fn previous(&self) -> u64 {
        self.previous
    }

    /// Returns the state after completion.
    ///
    /// # Returns
    ///
    /// The installed state for updates, or [`previous`](Self::previous) for
    /// finishes.
    #[must_use]
    #[inline]
    pub const fn current(&self) -> u64 {
        self.current
    }

    /// Returns a shared reference to the business output.
    ///
    /// # Returns
    ///
    /// The output produced by the operation.
    #[must_use = "inspect the business output"]
    #[inline]
    pub const fn output(&self) -> &R {
        &self.output
    }

    /// Returns the number of attempts consumed.
    ///
    /// # Returns
    ///
    /// Number of attempts executed by the operation.
    #[must_use]
    #[inline]
    pub const fn attempts(&self) -> u32 {
        self.attempts
    }

    /// Tests whether this success came from an update decision.
    ///
    /// # Returns
    ///
    /// `true` when the operation successfully executed an update decision,
    /// even if the installed state equals the previously observed state.
    #[must_use = "check whether the operation updated the state"]
    #[inline]
    pub const fn is_updated(&self) -> bool {
        matches!(self.kind, FastCasSuccessKind::Updated)
    }

    /// Tests whether this success came from a finish decision.
    ///
    /// # Returns
    ///
    /// `true` when the operation completed through a finish decision.
    #[must_use = "check whether the operation finished without an update"]
    #[inline]
    pub const fn is_finished(&self) -> bool {
        matches!(self.kind, FastCasSuccessKind::Finished)
    }

    /// Consumes this result and returns the business output.
    ///
    /// # Returns
    ///
    /// The output produced by the operation.
    #[must_use = "use the returned business output"]
    #[inline]
    pub fn into_output(self) -> R {
        self.output
    }
}
