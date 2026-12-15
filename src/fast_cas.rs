// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Policy-driven compare-and-swap executor for compact [`u64`] state codes.

use std::convert::Infallible;
use std::hint::spin_loop;
use std::thread;

use super::FastCasDecision;
use super::FastCasError;
use super::FastCasPolicy;
use super::FastCasState;
use super::FastCasSuccess;

/// Policy-driven compare-and-swap executor for `u64` state codes.
///
/// Use `FastCas` on hot paths where shared state is a compact integer code (for
/// example a small state-machine phase or lock word). The executor:
///
/// - Stores only a normalized [`FastCasPolicy`] (`Copy`, no heap).
/// - Retries when [`FastCasState::compare_set`] fails because another writer
///   changed the value between your `Acquire` load and strong CAS
///   (**conflict**). Business errors returned as [`FastCasDecision::Abort`] and
///   read-only completions returned as [`FastCasDecision::Finish`] perform no
///   read-modify-write and do **not** trigger retries.
/// - Expects the operation closure passed to [`Self::execute`] /
///   [`Self::update_by`] to be safe to call again after conflicts: re-read the
///   current code from the closure argument each time; avoid non-idempotent
///   side effects inside the closure. Any speculative output produced for an
///   attempt whose CAS loses a race is dropped before spinning, yielding, or
///   returning [`FastCasError::Conflict`].
/// - Compares only the current `u64` value and therefore does not detect ABA
///   changes. Encode a generation counter in the state word when intermediate
///   transitions must be detected.
/// - Reports the state observed by the terminal attempt. Another writer may
///   change the shared state immediately after that observation.
///
/// [`FastCas::compare_update`] and [`FastCas::compare_update_with`] perform a
/// **single** strong [`FastCasState::compare_set`] call (`AcqRel` on success,
/// `Acquire` on failure) and **ignore** the configured policy (no spin or retry
/// loop).
///
/// # Examples
///
/// Pick a constructor, share one [`FastCasState`] across threads, then run
/// [`Self::execute`], [`Self::update_by`], or a compare-update helper.
///
/// ```
/// use qubit_fast_cas::{FastCas, FastCasDecision, FastCasState};
///
/// const IDLE: u64 = 0;
/// const BUSY: u64 = 1;
///
/// let cas = FastCas::spin(32);
/// let state = FastCasState::new(IDLE);
///
/// let ok = cas
///     .execute(&state, |current| {
///         if current == IDLE {
///             FastCasDecision::update(BUSY, "go")
///         } else {
///             FastCasDecision::abort("not idle")
///         }
///     })
///     .unwrap();
///
/// assert_eq!(ok.current(), BUSY);
/// assert_eq!(*ok.output(), "go");
/// ```
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct FastCas {
    /// Normalized retry policy used for CAS conflicts.
    policy: FastCasPolicy,
}

impl FastCas {
    /// Creates a [`FastCas`] executor that performs one CAS attempt.
    ///
    /// Equivalent to [`FastCasPolicy::once`]. After the first lost CAS,
    /// [`FastCasError::Conflict`] is returned with the observed state.
    ///
    /// # Returns
    ///
    /// A single-attempt executor.
    ///
    /// # Examples
    ///
    /// ```
    /// use qubit_fast_cas::{FastCas, FastCasState};
    ///
    /// let cas = FastCas::once();
    /// assert_eq!(cas.policy().max_attempts(), 1);
    /// let _state = FastCasState::new(0);
    /// ```
    #[must_use]
    #[inline]
    pub const fn once() -> Self {
        Self {
            policy: FastCasPolicy::once(),
        }
    }

    /// Creates a [`FastCas`] executor that retries CAS conflicts immediately.
    ///
    /// Retries busy-spin in the current thread (emitting
    /// [`std::hint::spin_loop`] without calling [`std::thread::yield_now`])
    /// until success, abort, or the attempt budget is exhausted.
    ///
    /// # Parameters
    ///
    /// - `max_attempts`: Maximum number of CAS attempts. Zero is normalized to
    ///   one attempt.
    ///
    /// # Returns
    ///
    /// A spin executor.
    ///
    /// # Examples
    ///
    /// ```
    /// use qubit_fast_cas::FastCas;
    ///
    /// let cas = FastCas::spin(64);
    /// assert_eq!(cas.policy().max_attempts(), 64);
    /// ```
    #[must_use]
    #[inline]
    pub const fn spin(max_attempts: u32) -> Self {
        Self {
            policy: FastCasPolicy::spin(max_attempts),
        }
    }

    /// Creates a [`FastCas`] executor that spins first and then yields.
    ///
    /// The initial attempt never yields. After `spin_attempts` attempts,
    /// [`std::thread::yield_now`] runs before subsequent retries. Zero
    /// `spin_attempts` or `max_attempts` values are normalized to `1`, and
    /// `spin_attempts` values larger than `max_attempts` are capped at
    /// `max_attempts`.
    ///
    /// # Parameters
    ///
    /// - `spin_attempts`: Number of initial attempts to run before yielding.
    ///   Zero is normalized to one attempt, and values exceeding `max_attempts`
    ///   are capped at `max_attempts`.
    /// - `max_attempts`: Maximum number of CAS attempts. Zero is normalized to
    ///   one attempt.
    ///
    /// # Returns
    ///
    /// A spin-yield executor.
    ///
    /// # Examples
    ///
    /// ```
    /// use qubit_fast_cas::FastCas;
    ///
    /// let cas = FastCas::spin_yield(8, 128);
    /// let p = cas.policy();
    /// assert_eq!(p.max_attempts(), 128);
    /// ```
    #[must_use]
    #[inline]
    pub const fn spin_yield(spin_attempts: u32, max_attempts: u32) -> Self {
        Self {
            policy: FastCasPolicy::spin_yield(spin_attempts, max_attempts),
        }
    }

    /// Creates a [`FastCas`] executor from an explicit policy.
    ///
    /// The supplied policy is canonicalized with [`FastCasPolicy::normalize`]
    /// so unnormalized enum literals behave identically to policy constructors.
    ///
    /// # Parameters
    ///
    /// - `policy`: Retry policy used for CAS conflicts.
    ///
    /// # Returns
    ///
    /// An executor storing the normalized `policy`.
    #[must_use]
    #[inline]
    pub const fn with_policy(policy: FastCasPolicy) -> Self {
        Self {
            policy: policy.normalize(),
        }
    }

    /// Returns the normalized retry policy used by this executor.
    ///
    /// # Returns
    ///
    /// The configured retry policy.
    #[inline]
    pub const fn policy(&self) -> FastCasPolicy {
        self.policy
    }

    /// Executes a CAS operation described by a decision-returning closure.
    ///
    /// Each attempt loads `state` with `Acquire` ordering and invokes
    /// `operation(current)`:
    ///
    /// - [`FastCasDecision::Update`] attempts to commit `next` via a strong
    ///   [`FastCasState::compare_set`] (`AcqRel` on success, `Acquire` on
    ///   failure), even when `next == current`. If the CAS loses a race, the
    ///   speculative `output` from that attempt is dropped immediately before
    ///   spinning, yielding, or returning [`FastCasError::Conflict`].
    /// - [`FastCasDecision::Finish`] completes immediately without performing
    ///   any read-modify-write operation; synchronization on this path carries
    ///   only that attempt's `Acquire` load.
    /// - [`FastCasDecision::Abort`] fails immediately without performing any
    ///   read-modify-write operation; synchronization on this path carries only
    ///   that attempt's `Acquire` load.
    ///
    /// The closure may run **multiple times** across CAS conflicts. Success and
    /// error metadata capture an observation from the terminal attempt; they
    /// are not a promise that the shared state remains unchanged after this
    /// method returns.
    ///
    /// # Type Parameters
    ///
    /// - `R`: Business output returned after an update or finish decision.
    /// - `E`: Business error returned when the operation aborts.
    /// - `F`: Closure that evaluates a decision for each observed state.
    ///
    /// # Parameters
    ///
    /// - `state`: Shared state code.
    /// - `operation`: Operation to evaluate for each observed state.
    ///
    /// # Returns
    ///
    /// A success result when the operation updates or finishes.
    ///
    /// # Errors
    ///
    /// Returns [`FastCasError::Abort`] when `operation` aborts. Returns
    /// [`FastCasError::Conflict`] when CAS conflicts exhaust the retry policy.
    ///
    /// # Panics
    ///
    /// Propagates any panic raised by `operation`. If `operation` panics during
    /// an attempt, no CAS write is performed for that attempt and any
    /// speculative outputs from earlier conflicted attempts have already been
    /// dropped. If a value captured by `operation` panics in its destructor
    /// when `operation` is dropped after a committed
    /// [`FastCasDecision::Update`], the committed state change is not rolled
    /// back.
    ///
    /// # Examples
    ///
    /// ```
    /// use qubit_fast_cas::{FastCas, FastCasDecision, FastCasState};
    ///
    /// let cas = FastCas::spin(16);
    /// let state = FastCasState::new(0);
    ///
    /// let ok = cas
    ///     .execute(&state, |n| -> FastCasDecision<&str, ()> {
    ///         if n == 0 {
    ///             FastCasDecision::update(1, "first")
    ///         } else {
    ///             FastCasDecision::finish("noop")
    ///         }
    ///     })
    ///     .unwrap();
    ///
    /// assert_eq!(ok.current(), 1);
    /// assert_eq!(*ok.output(), "first");
    /// ```
    #[inline(always)]
    pub fn execute<R, E, F>(&self, state: &FastCasState, mut operation: F) -> Result<FastCasSuccess<R>, FastCasError<E>>
    where
        F: FnMut(u64) -> FastCasDecision<R, E>,
    {
        let max_attempts = self.policy.max_attempts();
        let mut attempts = 1;
        loop {
            let current = state.load();
            match operation(current) {
                FastCasDecision::Update { next, output } => match state.compare_set(current, next) {
                    Ok(()) => {
                        return Ok(FastCasSuccess::updated(current, next, output, attempts));
                    }
                    Err(actual) if attempts >= max_attempts => {
                        return Err(FastCasError::Conflict {
                            current: actual,
                            attempts,
                        });
                    }
                    Err(_) => {}
                },
                FastCasDecision::Finish { output } => {
                    return Ok(FastCasSuccess::finished(current, output, attempts));
                }
                FastCasDecision::Abort { error } => {
                    return Err(FastCasError::Abort {
                        current,
                        error,
                        attempts,
                    });
                }
            }
            attempts += 1;
            if self.policy.should_yield_before(attempts) {
                thread::yield_now();
            } else {
                spin_loop();
            }
        }
    }

    /// Executes a compact update operation.
    ///
    /// Each attempt loads `state` with `Acquire` ordering. `Ok((next, output))`
    /// maps to [`FastCasDecision::Update`] and commits `next` via a strong
    /// `AcqRel`/`Acquire` compare-and-set (even when `next == current`),
    /// dropping `output` immediately before retrying or returning
    /// [`FastCasError::Conflict`] if that CAS loses a race. `Err(error)` maps
    /// to [`FastCasDecision::Abort`], performing no read-modify-write and
    /// carrying only that attempt's `Acquire` load ordering.
    ///
    /// This is a thin wrapper over [`Self::execute`]; the same re-entrancy and
    /// conflict-retry rules apply.
    ///
    /// # Type Parameters
    ///
    /// - `R`: Business output returned after the update succeeds.
    /// - `E`: Business error returned when the closure rejects the update.
    /// - `F`: Closure that computes the next state and output.
    ///
    /// # Parameters
    ///
    /// - `state`: Shared state code.
    /// - `operation`: Operation to evaluate for each observed state.
    ///
    /// # Returns
    ///
    /// A success result after `next` is installed.
    ///
    /// # Errors
    ///
    /// Returns [`FastCasError::Abort`] when `operation` returns `Err`. Returns
    /// [`FastCasError::Conflict`] when CAS conflicts exhaust the retry policy.
    ///
    /// # Panics
    ///
    /// Propagates any panic raised by `operation`. A panic inside `operation`
    /// occurs before the CAS write for that attempt, leaving `state` unchanged
    /// by it; a panic while dropping values captured by `operation` after a
    /// successful commit does not roll back the committed state.
    ///
    /// # Examples
    ///
    /// ```
    /// use qubit_fast_cas::{FastCas, FastCasState};
    ///
    /// let cas = FastCas::default();
    /// let state = FastCasState::new(2);
    ///
    /// let ok = cas
    ///     .update_by(&state, |current| Ok::<(u64, u64), ()>((current + 1, current + 1)))
    ///     .unwrap();
    ///
    /// assert_eq!(ok.current(), 3);
    /// assert_eq!(ok.into_output(), 3);
    /// ```
    #[inline(always)]
    pub fn update_by<R, E, F>(
        &self,
        state: &FastCasState,
        mut operation: F,
    ) -> Result<FastCasSuccess<R>, FastCasError<E>>
    where
        F: FnMut(u64) -> Result<(u64, R), E>,
    {
        self.execute(state, |current| match operation(current) {
            Ok((next, output)) => FastCasDecision::update(next, output),
            Err(error) => FastCasDecision::abort(error),
        })
    }

    /// Attempts one fixed expected-to-next transition.
    ///
    /// Performs a single strong [`FastCasState::compare_set`] call (`AcqRel` on
    /// success, `Acquire` on failure) without a separate preliminary load, even
    /// when `expected == next`. The executor's [`FastCasPolicy`] is **not**
    /// consulted: there is no retry loop. When the current state differs from
    /// `expected` or another writer wins the race, this returns
    /// [`FastCasError::Conflict`] with `attempts == 1` and the `Acquire`-loaded
    /// `current` state.
    ///
    /// For multi-step or observe-then-decide logic that should obey
    /// [`Self::policy`], use [`Self::execute`] or [`Self::update_by`] instead.
    ///
    /// # Parameters
    ///
    /// - `state`: Shared state code.
    /// - `expected`: Required current state code.
    /// - `next`: State code to install when `expected` matches.
    ///
    /// # Returns
    ///
    /// A success result with unit output when the transition is installed.
    ///
    /// # Errors
    ///
    /// Returns [`FastCasError::Conflict`] (`attempts == 1`) if the current
    /// state is not `expected` or if the single CAS write loses a race.
    ///
    /// # Examples
    ///
    /// ```
    /// use qubit_fast_cas::{FastCas, FastCasState};
    ///
    /// let cas = FastCas::once();
    /// let state = FastCasState::new(0);
    ///
    /// let ok = cas.compare_update(&state, 0, 1).unwrap();
    /// assert!(ok.is_updated());
    /// assert_eq!(ok.current(), 1);
    /// ```
    #[inline]
    pub fn compare_update(
        &self,
        state: &FastCasState,
        expected: u64,
        next: u64,
    ) -> Result<FastCasSuccess<()>, FastCasError<Infallible>> {
        self.compare_update_with(state, expected, next, |_, _| ())
    }

    /// Attempts one fixed expected-to-next transition and computes output after
    /// success.
    ///
    /// Performs a single strong [`FastCasState::compare_set`] call (`AcqRel` on
    /// success, `Acquire` on failure, even when `expected == next`) and ignores
    /// [`Self::policy`]. The `output` closure runs at most once, **only** after
    /// a successful CAS commit; on conflict it is not invoked and is dropped
    /// before returning [`FastCasError::Conflict`] (`attempts == 1`).
    ///
    /// # Type Parameters
    ///
    /// - `R`: Output produced after the CAS succeeds.
    /// - `F`: One-shot closure that creates output from `(expected, next)`.
    ///
    /// # Parameters
    ///
    /// - `state`: Shared state code.
    /// - `expected`: Required current state code.
    /// - `next`: State code to install when `expected` matches.
    /// - `output`: Output factory invoked after a successful CAS write.
    ///
    /// # Returns
    ///
    /// A success result with the computed output.
    ///
    /// # Errors
    ///
    /// Returns [`FastCasError::Conflict`] (`attempts == 1`) if the current
    /// state is not `expected` or if the single CAS write loses a race.
    ///
    /// # Panics
    ///
    /// Propagates any panic raised by `output` (or by dropping `output` and its
    /// captures). Because `output` runs only after
    /// [`FastCasState::compare_set`] succeeds, `next` has already been
    /// committed to `state` and is not rolled back when `output` panics.
    ///
    /// # Examples
    ///
    /// ```
    /// use qubit_fast_cas::{FastCas, FastCasState};
    ///
    /// let cas = FastCas::once();
    /// let state = FastCasState::new(10);
    ///
    /// let ok = cas
    ///     .compare_update_with(&state, 10, 11, |prev, next| prev + next)
    ///     .unwrap();
    ///
    /// assert_eq!(ok.into_output(), 21);
    /// ```
    #[inline]
    pub fn compare_update_with<R, F>(
        &self,
        state: &FastCasState,
        expected: u64,
        next: u64,
        output: F,
    ) -> Result<FastCasSuccess<R>, FastCasError<Infallible>>
    where
        F: FnOnce(u64, u64) -> R,
    {
        let attempts = 1;
        match state.compare_set(expected, next) {
            Ok(()) => Ok(FastCasSuccess::updated(
                expected,
                next,
                output(expected, next),
                attempts,
            )),
            Err(current) => Err(FastCasError::Conflict { current, attempts }),
        }
    }
}

impl Default for FastCas {
    /// Creates the default fast CAS executor.
    ///
    /// Equivalent to calling [`FastCas::spin`] with `16` attempts: a small spin
    /// bound suitable for low-latency contention without yielding by default.
    ///
    /// # Returns
    ///
    /// A latency-oriented executor with a small spin budget.
    #[inline]
    fn default() -> Self {
        Self::spin(16)
    }
}
