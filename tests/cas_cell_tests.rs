// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::convert::Infallible;
use std::mem::align_of;
use std::mem::size_of;
use std::panic::AssertUnwindSafe;
use std::panic::catch_unwind;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::thread;

use qubit_fast_cas::CasCell;

static STATIC_CELL: CasCell = CasCell::new(42);

#[cfg(miri)]
const UPDATES_PER_THREAD: u64 = 32;
#[cfg(not(miri))]
const UPDATES_PER_THREAD: u64 = 2_000;

#[derive(Debug)]
struct DropTracked {
    tag: u64,
    drops: Arc<AtomicUsize>,
}

impl DropTracked {
    fn new(tag: u64, drops: &Arc<AtomicUsize>) -> Self {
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

#[test]
fn test_cas_cell_preserves_atomic_word_layout_and_traits() {
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send_sync::<CasCell>();
    assert_eq!(size_of::<CasCell>(), size_of::<AtomicU64>());
    assert_eq!(align_of::<CasCell>(), align_of::<AtomicU64>());
    assert_eq!(format!("{:?}", CasCell::new(7)), "CasCell { state: 7 }");
}

#[test]
fn test_cas_cell_const_new_supports_static_and_const_initialization() {
    const fn make_const_cell() -> CasCell {
        CasCell::new(99)
    }

    assert_eq!(STATIC_CELL.load(), 42);
    let const_cell = const { make_const_cell() };
    assert_eq!(const_cell.load(), 99);
}

#[test]
fn test_cas_cell_default_initializes_to_zero() {
    let cell = CasCell::default();

    assert_eq!(cell.load(), 0);
}

#[test]
fn test_cas_cell_load_store_swap_and_compare_set() {
    let cell = CasCell::new(1);

    assert_eq!(cell.load(), 1);

    cell.store(2);
    assert_eq!(cell.load(), 2);

    assert_eq!(cell.swap(3), 2);
    assert_eq!(cell.load(), 3);

    assert_eq!(cell.compare_set(2, 4), Err(3));
    assert_eq!(cell.load(), 3);

    assert_eq!(cell.compare_set(3, 4), Ok(()));
    assert_eq!(cell.load(), 4);
}

#[test]
fn test_cas_cell_supports_high_bits_and_u64_max_boundaries() {
    let high_base = u64::from(u32::MAX) + 1;
    let cell = CasCell::new(high_base);
    assert_eq!(cell.load(), high_base);

    let high_pattern = 0xDEAD_BEEF_CAFE_BABEu64;
    cell.store(high_pattern);
    assert_eq!(cell.load(), high_pattern);

    assert_eq!(cell.swap(u64::MAX - 2), high_pattern);
    assert_eq!(cell.compare_set(high_pattern, u64::MAX), Err(u64::MAX - 2));
    assert_eq!(cell.compare_set(u64::MAX - 2, u64::MAX - 1), Ok(()));

    let previous = cell.update(|current| (current.wrapping_add(1), current));
    assert_eq!(previous, u64::MAX - 1);
    assert_eq!(cell.load(), u64::MAX);

    let wrapped = cell
        .try_update(|current| Ok::<(u64, u64), Infallible>((current.wrapping_add(1), current)))
        .expect("wrapping transition from u64::MAX should commit");
    assert_eq!(wrapped, u64::MAX);
    assert_eq!(cell.load(), 0);
}

#[test]
fn test_cas_cell_update_returns_committed_output_and_allows_unit_discard() {
    let cell = CasCell::new(10);

    let output = cell.update(|current| (current + 5, current * 2));
    assert_eq!(output, 20);
    assert_eq!(cell.load(), 15);

    cell.update(|current| (current + 1, ()));
    assert_eq!(cell.load(), 16);
}

#[test]
fn test_cas_cell_update_retries_after_conflict() {
    let cell = CasCell::new(0);
    let mut calls = 0;

    let output = cell.update(|current| {
        calls += 1;
        if current == 0 {
            cell.store(10);
            (1, "stale")
        } else {
            (current + 1, "committed")
        }
    });

    assert_eq!(calls, 2);
    assert_eq!(output, "committed");
    assert_eq!(cell.load(), 11);
}

#[test]
fn test_cas_cell_try_update_returns_business_error_without_state_change() {
    let cell = CasCell::new(7);

    let error = cell
        .try_update(|current| {
            assert_eq!(current, 7);
            Err::<(u64, ()), _>("reject")
        })
        .expect_err("business error should stop update");

    assert_eq!(error, "reject");
    assert_eq!(cell.load(), 7);
}

#[test]
fn test_cas_cell_try_update_retries_after_conflict() {
    let cell = CasCell::new(5);
    let mut calls = 0;

    let output = cell
        .try_update(|current| {
            calls += 1;
            if current == 5 {
                cell.store(20);
                Ok::<(u64, u64), Infallible>((6, current))
            } else {
                Ok((current + 2, current))
            }
        })
        .expect("retry should eventually commit");

    assert_eq!(calls, 2);
    assert_eq!(output, 20);
    assert_eq!(cell.load(), 22);
}

#[test]
fn test_cas_cell_drops_speculative_outputs_before_retrying_or_panicking() {
    let cell = CasCell::new(0);
    let drops = Arc::new(AtomicUsize::new(0));
    let mut attempt = 0u64;

    let committed = cell.update(|current| {
        attempt += 1;
        if attempt <= 2 {
            assert_eq!(
                drops.load(Ordering::Relaxed),
                usize::try_from(attempt - 1).expect("attempt index fits usize")
            );
            cell.store(current + 10);
            (current + 1, DropTracked::new(attempt, &drops))
        } else {
            assert_eq!(drops.load(Ordering::Relaxed), 2);
            (current + 1, DropTracked::new(attempt, &drops))
        }
    });

    assert_eq!(committed.tag, 3);
    assert_eq!(drops.load(Ordering::Relaxed), 2);
    drop(committed);
    assert_eq!(drops.load(Ordering::Relaxed), 3);
    assert_eq!(cell.load(), 21);

    let retry_drops = Arc::new(AtomicUsize::new(0));
    let mut retry_attempt = 0u64;
    let panic_result = catch_unwind(AssertUnwindSafe(|| {
        let _: Result<DropTracked, ()> = cell.try_update(|current| {
            retry_attempt += 1;
            if retry_attempt == 1 {
                cell.store(current + 1);
                Ok((current + 2, DropTracked::new(1, &retry_drops)))
            } else {
                assert_eq!(retry_drops.load(Ordering::Relaxed), 1);
                panic!("retry panic after first speculative output dropped");
            }
        });
    }));
    assert!(panic_result.is_err());
    assert_eq!(retry_drops.load(Ordering::Relaxed), 1);
    assert_eq!(cell.load(), 22);
}

#[test]
fn test_update_panic_does_not_commit() {
    let cell = CasCell::new(7);
    let result = catch_unwind(|| {
        cell.update(|_| -> (u64, ()) { panic!("transition panic") });
    });
    assert!(result.is_err());
    assert_eq!(cell.load(), 7);
}

#[test]
fn test_try_update_panic_does_not_commit() {
    let cell = CasCell::new(7);
    let result = catch_unwind(|| {
        let _: Result<(), ()> = cell.try_update(|_| panic!("transition panic"));
    });
    assert!(result.is_err());
    assert_eq!(cell.load(), 7);
}

#[test]
fn test_cas_cell_concurrent_updates_preserve_every_increment() {
    const THREAD_COUNT: usize = 4;
    const HIGH_START: u64 = (1u64 << 40) + 7;

    let cell = Arc::new(CasCell::new(HIGH_START));
    let mut handles = Vec::with_capacity(THREAD_COUNT);
    for worker_index in 0..THREAD_COUNT {
        let cell = Arc::clone(&cell);
        handles.push(thread::spawn(move || {
            for step in 0..UPDATES_PER_THREAD {
                if (worker_index + usize::try_from(step).expect("step fits usize")) % 2 == 0 {
                    cell.update(|current| (current + 1, ()));
                } else {
                    cell.try_update(|current| Ok::<(u64, ()), Infallible>((current + 1, ())))
                        .expect("infallible try_update must commit");
                }
            }
        }));
    }
    for handle in handles {
        handle.join().expect("CasCell worker must not panic");
    }

    let expected = HIGH_START
        + u64::try_from(THREAD_COUNT).expect("thread count fits u64") * UPDATES_PER_THREAD;
    assert_eq!(cell.load(), expected);
}
