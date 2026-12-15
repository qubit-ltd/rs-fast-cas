// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use qubit_fast_cas::FastCas;
use qubit_fast_cas::FastCasPolicy;

#[test]
fn test_fast_cas_policy_default_matches_fast_cas_default() {
    assert_eq!(FastCasPolicy::default(), FastCasPolicy::spin(16));
    assert_eq!(FastCasPolicy::default(), FastCas::default().policy());
}

#[test]
fn test_fast_cas_policy_once_uses_one_attempt() {
    let policy = FastCasPolicy::once();

    assert_eq!(policy, FastCasPolicy::Once);
    assert_eq!(policy.normalize(), FastCasPolicy::Once);
    assert_eq!(policy.max_attempts(), 1);
    assert!(!policy.should_yield_before(0));
    assert!(!policy.should_yield_before(1));
    assert!(!policy.should_yield_before(2));
}

#[test]
fn test_fast_cas_policy_spin_normalizes_attempts() {
    let policy = FastCasPolicy::spin(0);

    assert_eq!(policy, FastCasPolicy::Spin { max_attempts: 1 });
    assert_eq!(FastCasPolicy::Spin { max_attempts: 0 }, policy);
    assert_eq!(
        FastCasPolicy::Spin { max_attempts: 0 }.normalize(),
        FastCasPolicy::Spin { max_attempts: 1 }
    );
    assert_eq!(FastCasPolicy::Spin { max_attempts: 0 }.max_attempts(), 1);
    assert!(!policy.should_yield_before(0));
    assert!(!policy.should_yield_before(1));
    assert!(!policy.should_yield_before(2));
}

#[test]
fn test_fast_cas_policy_spin_yield_normalizes_zero_and_caps_spin_attempts() {
    let zero_spin = FastCasPolicy::spin_yield(0, 5);
    assert_eq!(
        zero_spin,
        FastCasPolicy::SpinYield {
            spin_attempts: 1,
            max_attempts: 5,
        }
    );
    assert_eq!(zero_spin, FastCasPolicy::spin_yield(1, 5));
    assert_eq!(zero_spin.max_attempts(), 5);
    assert!(!zero_spin.should_yield_before(0));
    assert!(!zero_spin.should_yield_before(1));
    assert!(zero_spin.should_yield_before(2));
    assert!(zero_spin.should_yield_before(5));

    let both_zero = FastCasPolicy::spin_yield(0, 0);
    assert_eq!(
        both_zero,
        FastCasPolicy::SpinYield {
            spin_attempts: 1,
            max_attempts: 1,
        }
    );
    assert_eq!(both_zero.max_attempts(), 1);
    assert!(!both_zero.should_yield_before(1));
    assert!(both_zero.should_yield_before(2));

    let capped = FastCasPolicy::spin_yield(10, 3);
    assert_eq!(
        capped,
        FastCasPolicy::SpinYield {
            spin_attempts: 3,
            max_attempts: 3,
        }
    );
    assert_eq!(capped.max_attempts(), 3);
    assert!(!capped.should_yield_before(3));
    assert!(capped.should_yield_before(4));
}

#[test]
fn test_fast_cas_policy_unnormalized_literals_behave_like_constructors() {
    let raw_over_spin = FastCasPolicy::SpinYield {
        spin_attempts: 10,
        max_attempts: 3,
    };
    assert_eq!(raw_over_spin, FastCasPolicy::spin_yield(10, 3));
    assert_eq!(raw_over_spin.max_attempts(), 3);
    assert!(!raw_over_spin.should_yield_before(1));
    assert!(!raw_over_spin.should_yield_before(3));
    assert!(raw_over_spin.should_yield_before(4));

    let raw_zero = FastCasPolicy::SpinYield {
        spin_attempts: 0,
        max_attempts: 0,
    };
    assert_eq!(raw_zero, FastCasPolicy::spin_yield(1, 1));
    assert_eq!(raw_zero.max_attempts(), 1);
    assert!(!raw_zero.should_yield_before(0));
    assert!(!raw_zero.should_yield_before(1));
    assert!(raw_zero.should_yield_before(2));

    assert_ne!(FastCasPolicy::once(), FastCasPolicy::spin(1));
    assert_ne!(FastCasPolicy::spin(1), FastCasPolicy::spin(2));
    assert_ne!(FastCasPolicy::spin(1), FastCasPolicy::spin_yield(1, 1));
    assert_ne!(FastCasPolicy::spin_yield(1, 5), FastCasPolicy::spin_yield(2, 5));
    assert_ne!(FastCasPolicy::spin_yield(2, 5), FastCasPolicy::spin_yield(2, 6));
}
