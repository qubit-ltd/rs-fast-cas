// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Retry policy for fast compare-and-swap operations.

/// Controls how [`crate::FastCas`] responds when compare-and-swap loses a race.
///
/// Every policy executes at least one CAS attempt, and the initial attempt
/// never yields the current thread before trying the CAS. Constructors and
/// [`FastCasPolicy::normalize`] therefore enforce two invariants:
///
/// - `max_attempts >= 1` (a zero attempt budget is normalized to `1`);
/// - for [`FastCasPolicy::SpinYield`], `1 <= spin_attempts <= max_attempts`
///   (zero `spin_attempts` is normalized to `1`, and values larger than
///   `max_attempts` are capped at `max_attempts`).
///
/// Even if callers construct enum variant literals with unnormalized fields
/// directly, [`FastCasPolicy::normalize`], [`FastCasPolicy::max_attempts`],
/// [`FastCasPolicy::should_yield_before`], [`PartialEq`], [`Eq`], and
/// [`crate::FastCas::with_policy`] all evaluate the normalized form so public
/// behavior remains consistent.
///
/// # Examples
///
/// ```
/// use qubit_fast_cas::FastCasPolicy;
///
/// let policy = FastCasPolicy::spin_yield(2, 5);
/// assert_eq!(policy.max_attempts(), 5);
/// assert!(!policy.should_yield_before(1));
/// assert!(!policy.should_yield_before(2));
/// assert!(policy.should_yield_before(3));
/// ```
#[must_use]
#[derive(Debug, Clone, Copy)]
pub enum FastCasPolicy {
    /// Try the operation once and return conflict on the first failed CAS.
    Once,

    /// Retry immediately until CAS succeeds, the operation aborts, or the
    /// attempt budget is exhausted.
    Spin {
        /// Maximum number of CAS attempts, including the first attempt.
        max_attempts: u32,
    },

    /// Spin for a short prefix, then yield between retries until the attempt
    /// budget is exhausted.
    SpinYield {
        /// Number of initial attempts to run without yielding (`>= 1` in
        /// normalized form).
        spin_attempts: u32,

        /// Maximum number of CAS attempts, including the first attempt.
        max_attempts: u32,
    },
}

impl FastCasPolicy {
    /// Creates a policy that performs one CAS attempt.
    ///
    /// # Returns
    ///
    /// A single-attempt policy.
    #[inline]
    pub const fn once() -> Self {
        Self::Once
    }

    /// Creates an immediate-spin retry policy.
    ///
    /// # Parameters
    ///
    /// - `max_attempts`: Maximum number of CAS attempts. Zero is normalized to
    ///   one attempt.
    ///
    /// # Returns
    ///
    /// A spin policy with a non-zero attempt budget.
    #[inline]
    pub const fn spin(max_attempts: u32) -> Self {
        Self::Spin {
            max_attempts: normalize_attempts(max_attempts),
        }
    }

    /// Creates a spin-then-yield retry policy.
    ///
    /// Because the initial attempt never yields before executing its CAS, a
    /// `spin_attempts` value of `0` is normalized to `1` (meaning the initial
    /// attempt runs immediately and every subsequent retry yields). Values
    /// larger than the normalized `max_attempts` are capped at `max_attempts`.
    ///
    /// # Parameters
    ///
    /// - `spin_attempts`: Number of initial attempts to run before yielding.
    ///   Zero is normalized to one attempt, and values exceeding
    ///   `max_attempts` are capped at `max_attempts`.
    /// - `max_attempts`: Maximum number of CAS attempts. Zero is normalized to
    ///   one attempt.
    ///
    /// # Returns
    ///
    /// A normalized spin-yield policy satisfying
    /// `1 <= spin_attempts <= max_attempts`.
    #[inline]
    pub const fn spin_yield(spin_attempts: u32, max_attempts: u32) -> Self {
        let max_attempts = normalize_attempts(max_attempts);
        let spin_attempts = normalize_attempts(spin_attempts);
        let spin_attempts = if spin_attempts < max_attempts {
            spin_attempts
        } else {
            max_attempts
        };
        Self::SpinYield {
            spin_attempts,
            max_attempts,
        }
    }

    /// Returns the canonical normalized form of this policy.
    ///
    /// Zero attempt counts are raised to `1`, and [`Self::SpinYield`] caps
    /// `spin_attempts` at the normalized `max_attempts`.
    ///
    /// # Returns
    ///
    /// A policy value with normalized attempt bounds.
    #[inline]
    pub const fn normalize(self) -> Self {
        match self {
            Self::Once => Self::Once,
            Self::Spin { max_attempts } => Self::spin(max_attempts),
            Self::SpinYield {
                spin_attempts,
                max_attempts,
            } => Self::spin_yield(spin_attempts, max_attempts),
        }
    }

    /// Returns the maximum number of attempts allowed by this policy.
    ///
    /// # Returns
    ///
    /// A non-zero attempt count.
    #[must_use]
    #[inline]
    pub const fn max_attempts(self) -> u32 {
        match self.normalize() {
            Self::Once => 1,
            Self::Spin { max_attempts } | Self::SpinYield { max_attempts, .. } => max_attempts,
        }
    }

    /// Returns whether the caller should yield before executing `next_attempt`.
    ///
    /// This predicate is evaluated on [`Self::normalize`]. Because normalized
    /// [`Self::SpinYield`] policies always have `spin_attempts >= 1`, passing
    /// `0` or `1` always returns `false`, matching [`crate::FastCas::execute`]
    /// (which never yields before the initial attempt). For `next_attempt > 1`,
    /// [`Self::SpinYield`] returns `true` whenever `next_attempt` exceeds the
    /// normalized `spin_attempts` threshold (including values above
    /// [`Self::max_attempts`]).
    ///
    /// # Parameters
    ///
    /// - `next_attempt`: One-based index of the upcoming attempt. Values `<= 1`
    ///   never yield; values `> max_attempts` still evaluate against the
    ///   normalized spin threshold.
    ///
    /// # Returns
    ///
    /// `true` when [`std::thread::yield_now`] should run before `next_attempt`.
    #[must_use]
    #[inline]
    pub const fn should_yield_before(self, next_attempt: u32) -> bool {
        match self.normalize() {
            Self::SpinYield { spin_attempts, .. } => next_attempt > spin_attempts,
            Self::Once | Self::Spin { .. } => false,
        }
    }
}

impl Default for FastCasPolicy {
    /// Returns the default retry policy (`FastCasPolicy::spin(16)`).
    ///
    /// Matches [`crate::FastCas::default`].
    ///
    /// # Returns
    ///
    /// A latency-oriented spin policy with 16 maximum attempts.
    #[inline]
    fn default() -> Self {
        Self::spin(16)
    }
}

impl PartialEq for FastCasPolicy {
    /// Compares two policies by their canonical [`Self::normalize`] forms.
    ///
    /// # Parameters
    ///
    /// - `other`: Policy compared against `self`.
    ///
    /// # Returns
    ///
    /// `true` when both policies normalize to the same variant and bounds.
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        match (self.normalize(), other.normalize()) {
            (Self::Once, Self::Once) => true,
            (
                Self::Spin { max_attempts: left },
                Self::Spin {
                    max_attempts: right,
                },
            ) => left == right,
            (
                Self::SpinYield {
                    spin_attempts: left_spin,
                    max_attempts: left_max,
                },
                Self::SpinYield {
                    spin_attempts: right_spin,
                    max_attempts: right_max,
                },
            ) => left_spin == right_spin && left_max == right_max,
            _ => false,
        }
    }
}

impl Eq for FastCasPolicy {}

/// Normalizes an attempt budget so every policy can execute at least once.
///
/// # Parameters
///
/// - `attempts`: Requested attempt budget.
///
/// # Returns
///
/// `attempts` when non-zero, otherwise `1`.
#[must_use]
#[inline]
const fn normalize_attempts(attempts: u32) -> u32 {
    if attempts == 0 { 1 } else { attempts }
}
