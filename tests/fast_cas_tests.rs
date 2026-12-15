// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::cell::Cell;
use std::convert::Infallible;
use std::panic::AssertUnwindSafe;
use std::panic::catch_unwind;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::thread;

use qubit_fast_cas::FastCas;
use qubit_fast_cas::FastCasDecision;
use qubit_fast_cas::FastCasError;
use qubit_fast_cas::FastCasPolicy;
use qubit_fast_cas::FastCasState;

#[cfg(miri)]
const UPDATES_PER_THREAD: u64 = 32;
#[cfg(not(miri))]
const UPDATES_PER_THREAD: u64 = 2_000;

type TestDecision = FastCasDecision<u64, &'static str>;
type TestOperation = fn(u64) -> TestDecision;
type TestUpdateOperation = fn(u64) -> Result<(u64, u64), &'static str>;

#[derive(Debug)]
struct DropTracked {
    tag: u32,
    drops: Arc<AtomicUsize>,
}

impl DropTracked {
    fn new(tag: u32, drops: &Arc<AtomicUsize>) -> Self {
        Self {
            tag,
            drops: Arc::clone(drops),
        }
    }
}

impl Drop for DropTracked {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::Relaxed);
    }
}

fn increment(current: u64) -> TestDecision {
    FastCasDecision::update(current + 1, current + 1)
}

fn finish_current(current: u64) -> TestDecision {
    FastCasDecision::finish(current)
}

fn abort_state(_current: u64) -> TestDecision {
    FastCasDecision::abort("state")
}

fn add_two(current: u64) -> Result<(u64, u64), &'static str> {
    Ok((current + 2, current + 2))
}

fn reject_update(_current: u64) -> Result<(u64, u64), &'static str> {
    Err("bad")
}

#[test]
fn test_fast_cas_constructors_and_policy_accessor() {
    assert_eq!(FastCas::once().policy(), FastCasPolicy::Once);
    assert_eq!(FastCas::spin(3).policy(), FastCasPolicy::Spin { max_attempts: 3 });
    assert_eq!(
        FastCas::spin_yield(1, 3).policy(),
        FastCasPolicy::SpinYield {
            spin_attempts: 1,
            max_attempts: 3,
        }
    );
    assert_eq!(FastCas::default().policy(), FastCasPolicy::spin(16));
    assert_eq!(
        FastCas::with_policy(FastCasPolicy::once()).policy(),
        FastCasPolicy::Once
    );

    let normalized_from_raw = FastCas::with_policy(FastCasPolicy::SpinYield {
        spin_attempts: 0,
        max_attempts: 4,
    });
    assert!(matches!(
        normalized_from_raw.policy(),
        FastCasPolicy::SpinYield {
            spin_attempts: 1,
            max_attempts: 4,
        }
    ));

    let capped_from_raw = FastCas::with_policy(FastCasPolicy::SpinYield {
        spin_attempts: 9,
        max_attempts: 2,
    });
    assert!(matches!(
        capped_from_raw.policy(),
        FastCasPolicy::SpinYield {
            spin_attempts: 2,
            max_attempts: 2,
        }
    ));
}

#[test]
fn test_fast_cas_execute_updates_finishes_and_aborts() {
    let state = FastCasState::new(0);
    let cas = FastCas::once();

    let increment: TestOperation = increment;
    let success = cas.execute(&state, increment).expect("update should succeed");
    assert_eq!(success.previous(), 0);
    assert_eq!(success.current(), 1);
    assert_eq!(success.into_output(), 1);
    assert_eq!(state.load(), 1);

    let finish_current: TestOperation = finish_current;
    let finished = cas.execute(&state, finish_current).expect("finish should succeed");
    assert_eq!(finished.previous(), 1);
    assert_eq!(finished.current(), 1);

    let abort_state: TestOperation = abort_state;
    let error = cas.execute(&state, abort_state).expect_err("abort should fail");
    assert!(matches!(
        error,
        FastCasError::Abort {
            current: 1,
            attempts: 1,
            ..
        }
    ));
    assert_eq!(error.into_error(), Some("state"));
}

/// Verifies that decision operations can mutate ordinary captured state.
#[test]
fn test_fast_cas_execute_accepts_fn_mut() {
    let state = FastCasState::new(0);
    let mut calls = 0;

    let success = FastCas::once()
        .execute(&state, |current| {
            calls += 1;
            FastCasDecision::<u64, Infallible>::update(current + 1, calls)
        })
        .expect("mutable operation should succeed");

    assert_eq!(calls, 1);
    assert_eq!(success.into_output(), 1);
}

#[test]
fn test_fast_cas_update_by_updates_aborts_retries_and_exhausts_budget() {
    let state = FastCasState::new(2);
    let cas = FastCas::once();

    let add_two: TestUpdateOperation = add_two;
    let success = cas.update_by(&state, add_two).expect("update should succeed");
    assert_eq!(success.previous(), 2);
    assert_eq!(success.current(), 4);
    assert_eq!(success.attempts(), 1);
    assert_eq!(success.into_output(), 4);

    let reject_update: TestUpdateOperation = reject_update;
    let error = cas
        .update_by(&state, reject_update)
        .expect_err("operation should abort");
    assert_eq!(error.current(), 4);
    assert_eq!(error.attempts(), 1);
    assert_eq!(error.into_error(), Some("bad"));

    state.store(0);
    let retried = FastCas::spin_yield(1, 3)
        .update_by(&state, |current| {
            if current < 2 {
                state.store(current + 1);
            }
            Ok::<(u64, u64), &'static str>((current + 10, current))
        })
        .expect("third attempt should commit");
    assert_eq!(retried.previous(), 2);
    assert_eq!(retried.current(), 12);
    assert_eq!(retried.attempts(), 3);
    assert_eq!(retried.into_output(), 2);
    assert_eq!(state.load(), 12);

    state.store(100);
    let conflict = FastCas::spin(3)
        .update_by(&state, |current| {
            state.store(current + 1);
            Ok::<(u64, u64), &'static str>((current + 5, current))
        })
        .expect_err("persistent conflict must exhaust spin(3)");
    assert!(conflict.is_conflict());
    assert_eq!(conflict.current(), 103);
    assert_eq!(conflict.attempts(), 3);
    assert_eq!(
        conflict.to_string(),
        "fast CAS operation failed due to state conflict after 3 attempts; latest state is 103"
    );
}

/// Verifies that compact update operations can mutate ordinary captured state.
#[test]
fn test_fast_cas_update_by_accepts_fn_mut() {
    let state = FastCasState::new(5);
    let mut calls = 0;

    let success = FastCas::once()
        .update_by(&state, |current| {
            calls += 1;
            Ok::<(u64, u64), Infallible>((current + 1, calls))
        })
        .expect("mutable update operation should succeed");

    assert_eq!(calls, 1);
    assert_eq!(success.into_output(), 1);
}

#[test]
fn test_fast_cas_compare_update_and_with_ignore_retry_policy_and_format_single_conflict() {
    let state = FastCasState::new(3);
    let cas = FastCas::spin(8);

    let wrong = cas
        .compare_update(&state, 2, 4)
        .expect_err("wrong expected state should conflict without retrying");
    assert!(wrong.is_conflict());
    assert_eq!(wrong.current(), 3);
    assert_eq!(wrong.attempts(), 1);
    assert_eq!(
        wrong.to_string(),
        "fast CAS operation failed due to state conflict after 1 attempt; latest state is 3"
    );
    assert_eq!(state.load(), 3);

    let factory_calls = Cell::new(0usize);
    let drops = Arc::new(AtomicUsize::new(0));
    let capture = DropTracked::new(7, &drops);
    let wrong_with = FastCas::spin_yield(2, 6)
        .compare_update_with(&state, 2, 9, |_, _| {
            factory_calls.set(factory_calls.get() + 1);
            capture
        })
        .expect_err("compare_update_with must ignore spin_yield policy on mismatch");
    assert!(wrong_with.is_conflict());
    assert_eq!(wrong_with.current(), 3);
    assert_eq!(wrong_with.attempts(), 1);
    assert_eq!(
        wrong_with.to_string(),
        "fast CAS operation failed due to state conflict after 1 attempt; latest state is 3"
    );
    assert_eq!(factory_calls.get(), 0);
    assert_eq!(drops.load(Ordering::Relaxed), 1);
    assert_eq!(state.load(), 3);

    let success = cas.compare_update(&state, 3, 4).expect("expected state should update");
    assert_eq!(success.previous(), 3);
    assert_eq!(success.current(), 4);
    assert_eq!(success.attempts(), 1);
    assert_eq!(success.into_output(), ());
}

#[test]
fn test_fast_cas_compare_update_with_runs_output_after_success() {
    let state = FastCasState::new(10);
    let cas = FastCas::once();

    let success = cas
        .compare_update_with(&state, 10, 11, |previous, current| current - previous)
        .expect("expected state should update");

    assert_eq!(success.previous(), 10);
    assert_eq!(success.current(), 11);
    assert_eq!(success.into_output(), 1);
}

#[test]
fn test_compare_output_consumes_capture() {
    let state = FastCasState::new(1);
    let message = String::from("committed");
    let success = FastCas::once()
        .compare_update_with(&state, 1, 2, move |_, _| message)
        .expect("transition should commit");
    assert_eq!(success.into_output(), "committed");
}

#[test]
fn test_compare_output_observes_commit_and_skips_conflict() {
    let state = FastCasState::new(1);
    let calls = Cell::new(0);
    let result = FastCas::once().compare_update_with(&state, 1, 2, |_, _| {
        calls.set(calls.get() + 1);
        assert_eq!(state.load(), 2);
    });
    assert!(result.is_ok());
    assert_eq!(calls.get(), 1);
    let result = FastCas::once().compare_update_with(&state, 1, 3, |_, _| {
        calls.set(calls.get() + 1);
    });
    assert!(result.expect_err("stale expected must conflict").is_conflict());
    assert_eq!(calls.get(), 1);
    assert_eq!(state.load(), 2);
}

#[test]
fn test_compare_output_panic_keeps_commit() {
    let state = FastCasState::new(1);
    let result = catch_unwind(|| {
        let _ = FastCas::once().compare_update_with(&state, 1, 2, |_, _| panic!("output panic"));
    });
    assert!(result.is_err());
    assert_eq!(state.load(), 2);
}

#[test]
fn test_fast_cas_execute_and_update_by_drop_speculative_outputs_across_conflicts() {
    let state = FastCasState::new(0);
    let drops = Arc::new(AtomicUsize::new(0));
    let mut attempt = 0u32;

    let success = FastCas::spin_yield(1, 4)
        .execute(&state, |current| {
            attempt += 1;
            assert_eq!(
                drops.load(Ordering::Relaxed),
                usize::try_from(attempt - 1).expect("attempt fits usize")
            );
            if attempt < 3 {
                state.store(current + 1);
                FastCasDecision::<DropTracked, &'static str>::update(
                    current + 10,
                    DropTracked::new(attempt, &drops),
                )
            } else {
                FastCasDecision::update(current + 10, DropTracked::new(attempt, &drops))
            }
        })
        .expect("third attempt should commit");
    assert_eq!(success.attempts(), 3);
    assert_eq!(success.output().tag, 3);
    assert_eq!(drops.load(Ordering::Relaxed), 2);
    drop(success);
    assert_eq!(drops.load(Ordering::Relaxed), 3);

    let abort_drops = Arc::new(AtomicUsize::new(0));
    let mut abort_attempt = 0u32;
    let abort_err = FastCas::spin(3)
        .execute(&state, |current| {
            abort_attempt += 1;
            if abort_attempt == 1 {
                state.store(current + 1);
                FastCasDecision::<DropTracked, &'static str>::update(
                    current + 5,
                    DropTracked::new(1, &abort_drops),
                )
            } else {
                assert_eq!(abort_drops.load(Ordering::Relaxed), 1);
                FastCasDecision::abort("cancelled")
            }
        })
        .expect_err("second attempt should abort");
    assert!(abort_err.is_abort());
    assert_eq!(abort_drops.load(Ordering::Relaxed), 1);

    let conflict_drops = Arc::new(AtomicUsize::new(0));
    let mut conflict_attempt = 0u32;
    let conflict_err = FastCas::spin_yield(0, 2)
        .update_by(&state, |current| {
            conflict_attempt += 1;
            state.store(current + 1);
            Ok::<(u64, DropTracked), &'static str>((
                current + 5,
                DropTracked::new(conflict_attempt, &conflict_drops),
            ))
        })
        .expect_err("two lost races must exhaust budget");
    assert!(conflict_err.is_conflict());
    assert_eq!(conflict_err.attempts(), 2);
    assert_eq!(conflict_drops.load(Ordering::Relaxed), 2);
}

#[test]
fn test_fast_cas_execute_and_update_by_panic_do_not_commit_panicking_attempt() {
    let state = FastCasState::new(10);
    let first_panic = catch_unwind(|| {
        let _: Result<_, FastCasError<()>> = FastCas::spin(4).execute(&state, |_| -> FastCasDecision<u64, ()> {
            panic!("execute panic on first attempt");
        });
    });
    assert!(first_panic.is_err());
    assert_eq!(state.load(), 10);

    let drops = Arc::new(AtomicUsize::new(0));
    let mut calls = 0u32;
    let retry_panic = catch_unwind(AssertUnwindSafe(|| {
        let _: Result<_, FastCasError<()>> = FastCas::spin_yield(1, 4).update_by(&state, |current| {
            calls += 1;
            if calls == 1 {
                state.store(25);
                Ok((99, DropTracked::new(1, &drops)))
            } else {
                assert_eq!(current, 25);
                assert_eq!(drops.load(Ordering::Relaxed), 1);
                panic!("update_by panic on retry attempt");
            }
        });
    }));
    assert!(retry_panic.is_err());
    assert_eq!(calls, 2);
    assert_eq!(drops.load(Ordering::Relaxed), 1);
    assert_eq!(state.load(), 25);
}

/// Verifies that fast CAS transitions support the full `u64` state range.
#[test]
fn test_fast_cas_compare_update_supports_u64_max() {
    let state = FastCasState::new(u64::MAX - 1);

    let success = FastCas::once()
        .compare_update(&state, u64::MAX - 1, u64::MAX)
        .expect("maximum u64 transition should succeed");

    assert_eq!(success.previous(), u64::MAX - 1);
    assert_eq!(success.current(), u64::MAX);
    assert_eq!(state.load(), u64::MAX);
}

#[test]
fn test_fast_cas_execute_contention_paths() {
    let state = FastCasState::new(0);
    let mode = Cell::new(0u64);
    let operation = |current| match mode.get() {
        0 => {
            if current == 0 {
                state.store(1);
            }
            FastCasDecision::update(current + 1, current + 1)
        }
        1 => {
            state.store(current + 1);
            FastCasDecision::update(current + 2, current + 2)
        }
        2 => {
            if current == 0 {
                state.store(1);
                FastCasDecision::update(2, 2)
            } else {
                FastCasDecision::finish(1)
            }
        }
        3 => {
            if current == 0 {
                state.store(1);
                FastCasDecision::update(2, 2)
            } else {
                FastCasDecision::abort("aborted")
            }
        }
        _ => {
            if current < 2 {
                state.store(current + 1);
            }
            FastCasDecision::update(current + 1, current + 1)
        }
    };

    mode.set(0);
    let success = FastCas::spin(3)
        .execute(&state, operation)
        .expect("second attempt should succeed");
    assert_eq!(success.previous(), 1);
    assert_eq!(success.current(), 2);
    assert_eq!(success.attempts(), 2);

    state.store(0);
    mode.set(1);
    let error = FastCas::once()
        .execute(&state, operation)
        .expect_err("single attempt should conflict");
    assert!(error.is_conflict());
    assert_eq!(error.current(), 1);
    assert_eq!(error.attempts(), 1);

    state.store(0);
    let error = FastCas::spin(2)
        .execute(&state, operation)
        .expect_err("attempt budget should be exhausted");
    assert_eq!(error.current(), 2);
    assert_eq!(error.attempts(), 2);

    state.store(0);
    mode.set(2);
    let success = FastCas::spin(2)
        .execute(&state, operation)
        .expect("finish after conflict should succeed");
    assert_eq!(success.previous(), 1);
    assert_eq!(success.current(), 1);
    assert_eq!(success.attempts(), 2);
    assert_eq!(success.into_output(), 1);

    state.store(0);
    mode.set(3);
    let error = FastCas::spin(2)
        .execute(&state, operation)
        .expect_err("abort after conflict should fail");
    assert_eq!(error.current(), 1);
    assert_eq!(error.attempts(), 2);
    assert_eq!(error.into_error(), Some("aborted"));

    state.store(0);
    mode.set(4);
    let success = FastCas::spin_yield(1, 3)
        .execute(&state, operation)
        .expect("third attempt should succeed");
    assert_eq!(success.previous(), 2);
    assert_eq!(success.current(), 3);
    assert_eq!(success.attempts(), 3);
}

/// Verifies that bounded policies preserve all updates under real contention.
#[test]
fn test_fast_cas_updates_shared_state_across_threads() {
    const THREAD_COUNT: usize = 4;

    let state = Arc::new(FastCasState::new(0));
    let mut workers = Vec::with_capacity(THREAD_COUNT);
    for _ in 0..THREAD_COUNT {
        let state = Arc::clone(&state);
        workers.push(thread::spawn(move || {
            let cas = FastCas::spin_yield(8, 64);
            for _ in 0..UPDATES_PER_THREAD {
                loop {
                    match cas.update_by(state.as_ref(), |current| Ok::<(u64, ()), Infallible>((current + 1, ()))) {
                        Ok(_) => break,
                        Err(FastCasError::Conflict { .. }) => {
                            thread::yield_now();
                        }
                        Err(FastCasError::Abort { error, .. }) => match error {},
                    }
                }
            }
        }));
    }
    for worker in workers {
        worker.join().expect("contention worker should finish");
    }

    assert_eq!(
        state.load(),
        u64::try_from(THREAD_COUNT).expect("thread count should fit u64") * UPDATES_PER_THREAD
    );
}
