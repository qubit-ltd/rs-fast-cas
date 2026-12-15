# Qubit Fast CAS

[![Rust CI](https://github.com/qubit-ltd/rs-fast-cas/actions/workflows/ci.yml/badge.svg)](https://github.com/qubit-ltd/rs-fast-cas/actions/workflows/ci.yml)
[![Coverage](https://img.shields.io/endpoint?url=https://qubit-ltd.github.io/rs-fast-cas/coverage-badge.json)](https://qubit-ltd.github.io/rs-fast-cas/coverage/)
[![Crates.io](https://img.shields.io/crates/v/qubit-fast-cas.svg?color=blue)](https://crates.io/crates/qubit-fast-cas)
[![Rust](https://img.shields.io/badge/rust-1.100.1+-blue.svg?logo=rust)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](LICENSE)
[![中文文档](https://img.shields.io/badge/文档-中文版-blue.svg)](README.zh_CN.md)

Lightweight compare-and-swap primitives for reusable `u64` state machines.

`CasCell` owns one atomic `u64` state word (usable in `const` and `static` items)
and provides unbounded functional update loops. `FastCas` adds bounded
spin/yield retry policies and typed success/error metadata without allocation,
hooks, or execution reports.

## Installation

Requires Rust **1.100.1** or later.

```toml
[dependencies]
qubit-fast-cas = "^0.4"
```

## CasCell

Use `CasCell` when conflicts are an internal concurrency detail and the update
should keep retrying until it commits or the operation returns a business
error.

```rust
use qubit_fast_cas::CasCell;

static STATE: CasCell = CasCell::new(10);

let previous = STATE.update(|current| (current + 1, current));

assert_eq!(previous, 10);
assert_eq!(STATE.load(), 11);
```

`update` and `try_update` closures may run more than once after concurrent CAS
conflicts. Keep them cheap and avoid non-idempotent side effects.

## FastCas

Use `FastCas` when callers need an explicit conflict budget and attempt
metadata. Return `FastCasDecision::update` to commit a new state,
`FastCasDecision::finish` to complete without writing, or
`FastCasDecision::abort` to stop immediately with a business error.

```rust
use qubit_fast_cas::{FastCas, FastCasDecision, FastCasState};

let state = FastCasState::new(0);
let success = FastCas::spin_yield(8, 64)
    .execute(&state, |current| {
        if current == 0 {
            FastCasDecision::update(1, "started")
        } else if current == 1 {
            FastCasDecision::finish("already running")
        } else {
            FastCasDecision::abort("invalid state")
        }
    })
    .expect("state should transition");

assert_eq!(success.current(), 1);
assert_eq!(success.into_output(), "started");
```

`FastCasState` is an alias for `CasCell`. All state values use `u64`. One-shot
helpers `FastCas::compare_update` and `FastCas::compare_update_with` execute a
single strong `compare_set` call (`attempts == 1`) and ignore the executor's
retry policy.

## Concurrency semantics

- **Memory ordering**: `load` uses `Acquire`; `store` uses `Release`; `swap`
  uses `AcqRel`; `compare_set` and committed updates (`CasCell::update`,
  `CasCell::try_update`, `FastCasDecision::Update`, and
  `FastCas::compare_update[_with]`, even when installing the same `u64` value)
  use strong `AcqRel` on success and `Acquire` on failure. Read-only exits
  (`FastCasDecision::Finish`, `FastCasDecision::Abort`, and `CasCell::try_update`
  returning `Err`) perform no read-modify-write and carry only the `Acquire`
  load of that attempt. `CasCell`'s `Debug` formatting uses `Relaxed` ordering.
- **Speculative output drop and panics**: When an update attempt loses a CAS
  race, its speculative output value is dropped before the loop retries or
  returns `FastCasError::Conflict`. A panic inside a transition closure happens
  before that attempt's CAS write and leaves shared state unchanged by it; a
  panic in `compare_update_with`'s post-commit output factory (or when dropping
  captured values after a committed CAS) does not roll back the committed state.
- **Fairness and ABA**: `CasCell::update` and `try_update` retry without
  fairness or a completion bound; use `FastCas` when a bounded conflict budget
  is required. Comparisons inspect only the current `u64` value and cannot
  detect ABA sequences—encode a generation counter in the state word when
  intermediate transitions matter. Returned state metadata reflects the terminal
  attempt's observation and may become stale immediately afterward.

## Migrating from qubit-cas 0.8

Fast CAS state values changed from `usize` to `u64`. `FastCasState` also changed
from an alias for `qubit_atomic::Atomic<usize>` to an alias for `CasCell`.
Primitive `load`, `store`, `swap`, and `compare_set` operations remain
available. Replace other `Atomic` operations with `CasCell::update` or
`try_update`, or own a separate atomic type when lower-level operations are
required.

## Learn more

- [Current design](doc/design.md) for architecture, concurrency contracts, and
  migration boundaries.
- [API documentation](https://docs.rs/qubit-fast-cas) on docs.rs.
- [Historical benchmark report](doc/benchmark-20261112.md) for workload
  protocol notes and baseline measurements.

## Testing

This crate currently defines no Cargo features, so `--all-features` and
`--no-default-features` exercise the same crate API.

```bash
cargo test --locked
./.infra/bin/ci-check.sh
./.infra/bin/coverage.sh
```

## License

Copyright (c) 2025 - 2026. Haixing Hu. All rights reserved.

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE) for the
full license text.

## Contributing

Contributions are welcome. Please follow the Rust API guidelines, keep public
API documentation and tests current, and run `./.infra/bin/align-ci.sh` to
format code and `./.infra/bin/ci-check.sh` to satisfy CI requirements before
submitting a pull request.

## Author

**Haixing Hu** - *Qubit Co. Ltd.*

Repository: [https://github.com/qubit-ltd/rs-fast-cas](https://github.com/qubit-ltd/rs-fast-cas)
