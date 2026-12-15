// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Terminal fast compare-and-swap failures.

use std::error::Error;
use std::fmt;

/// Terminal [`crate::FastCas`] failure.
///
/// `E` is the business error returned when the operation aborts.
///
/// # Type Parameters
///
/// - `E`: Business error carried by [`Self::Abort`].
///
/// # Examples
///
/// ```
/// use qubit_fast_cas::FastCasError;
///
/// let error = FastCasError::<&str>::Conflict {
///     current: 7,
///     attempts: 3,
/// };
/// assert!(error.is_conflict());
/// assert_eq!(error.current(), 7);
/// assert_eq!(error.attempts(), 3);
/// ```
#[must_use = "terminal compare-and-swap failures should be handled"]
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum FastCasError<E> {
    /// The operation aborted from a user decision.
    Abort {
        /// State observed by the aborting attempt.
        current: u64,

        /// Business error returned by the operation.
        error: E,

        /// Number of attempts consumed before aborting.
        attempts: u32,
    },

    /// The operation failed to commit due to a state conflict within its
    /// attempt budget.
    ///
    /// For [`crate::FastCas::execute`] and [`crate::FastCas::update_by`], this
    /// means concurrent CAS conflicts exhausted the configured
    /// [`crate::FastCasPolicy`]. For one-shot
    /// [`crate::FastCas::compare_update`] and
    /// [`crate::FastCas::compare_update_with`], this means the single
    /// [`crate::FastCasState::compare_set`] attempt observed a state different
    /// from `expected` (`attempts == 1`).
    Conflict {
        /// Most recent state observed by the final failed CAS attempt.
        current: u64,

        /// Number of CAS attempts executed before returning conflict.
        attempts: u32,
    },
}

impl<E> FastCasError<E> {
    /// Returns the current state captured by the terminal failure.
    ///
    /// # Returns
    ///
    /// The observed state code at failure.
    #[must_use]
    #[inline]
    pub const fn current(&self) -> u64 {
        match self {
            Self::Abort { current, .. } | Self::Conflict { current, .. } => *current,
        }
    }

    /// Returns the number of attempts consumed before failure.
    ///
    /// # Returns
    ///
    /// Number of attempts executed by the operation.
    #[must_use]
    #[inline]
    pub const fn attempts(&self) -> u32 {
        match self {
            Self::Abort { attempts, .. } | Self::Conflict { attempts, .. } => *attempts,
        }
    }

    /// Tests whether this failure came from an abort decision.
    ///
    /// # Returns
    ///
    /// `true` for [`FastCasError::Abort`].
    #[must_use]
    #[inline]
    pub const fn is_abort(&self) -> bool {
        matches!(self, Self::Abort { .. })
    }

    /// Tests whether this failure came from a state conflict.
    ///
    /// # Returns
    ///
    /// `true` for [`FastCasError::Conflict`].
    #[must_use]
    #[inline]
    pub const fn is_conflict(&self) -> bool {
        matches!(self, Self::Conflict { .. })
    }

    /// Returns the business error for abort failures.
    ///
    /// # Returns
    ///
    /// `Some(error)` for abort failures, or `None` for conflict failures.
    #[inline]
    pub const fn error(&self) -> Option<&E> {
        match self {
            Self::Abort { error, .. } => Some(error),
            Self::Conflict { .. } => None,
        }
    }

    /// Consumes this failure and returns the business error when present.
    ///
    /// # Returns
    ///
    /// `Some(error)` for abort failures, or `None` for conflict failures.
    #[inline]
    pub fn into_error(self) -> Option<E> {
        match self {
            Self::Abort { error, .. } => Some(error),
            Self::Conflict { .. } => None,
        }
    }
}

impl<E> fmt::Display for FastCasError<E>
where
    E: fmt::Display,
{
    /// Formats the terminal failure with its observed state and attempt count.
    ///
    /// # Parameters
    ///
    /// - `formatter`: Formatter that receives the formatted failure text.
    ///
    /// # Returns
    ///
    /// The formatting result returned by `formatter`.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let attempts = self.attempts();
        let unit = if attempts == 1 { "attempt" } else { "attempts" };
        match self {
            Self::Abort { current, error, .. } => write!(
                formatter,
                "fast CAS operation aborted after {attempts} {unit} at state {current}: {error}",
            ),
            Self::Conflict { current, .. } => write!(
                formatter,
                "fast CAS operation failed due to state conflict after {attempts} {unit}; latest state is {current}",
            ),
        }
    }
}

impl<E> Error for FastCasError<E>
where
    E: Error + 'static,
{
    /// Returns the business error that caused an abort, when present.
    ///
    /// # Returns
    ///
    /// `Some(error)` for abort failures, or `None` for conflict failures.
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Abort { error, .. } => Some(error),
            Self::Conflict { .. } => None,
        }
    }
}
