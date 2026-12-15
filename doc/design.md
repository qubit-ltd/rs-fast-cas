# Current design

This document describes the current `qubit-fast-cas` API and behavior. The
[简体中文版本](design.zh_CN.md) covers the same contracts.

## Layers and data flow

`CasCell` owns one `qubit_atomic::Atomic<u64>`. `CasCell::new` is a `const fn`,
`CasCell::default()` initializes the word to `0`, and `#[repr(transparent)]`
preserves the exact size and alignment of `std::sync::atomic::AtomicU64` (and
`u64` where 64-bit atomics are 64-bit aligned) on targets supporting native
64-bit atomics. Its primitive operations (`load`, `store`, `swap`, and
`compare_set`) expose a focused atomic state word. `update` and `try_update`
provide functional transitions: a closure computes a candidate state and output,
then a strong compare-and-set commits the candidate. A lost race drops that
attempt's speculative output immediately and restarts the closure with the newly
observed state. `try_update` also stops when the closure returns a business
error.

`FastCas` applies a bounded conflict policy (`Once`, `Spin`, or `SpinYield`,
with `FastCasPolicy::default()` matching `FastCas::default()` at `Spin(16)`) to
a `CasCell` and returns typed decisions, success values, or terminal errors with
attempt metadata. `FastCasPolicy::normalize` canonicalizes zero budgets to `1`
and enforces `1 <= spin_attempts <= max_attempts` for `SpinYield` so initial
attempts never yield and direct enum literals behave identically to
constructors. `FastCasState` is an alias for `CasCell`. State and attempt values
are `u64` and `u32`, respectively.

## Memory ordering

Loads, stores, swaps, and strong compare-and-set use the `qubit-atomic` 0.19
default memory orderings:

- `Acquire` for `load`;
- `Release` for `store`;
- `AcqRel` for `swap`;
- strong compare-and-exchange with `AcqRel` on success and `Acquire` on failure
  for `compare_set` and all committed transitions (`CasCell::update`,
  `CasCell::try_update` returning `Ok`, `FastCasDecision::Update`, and
  `FastCas::compare_update[_with]`, even when `next == current`);
- `Acquire`-only load ordering (no read-modify-write) for read-only exits
  (`FastCasDecision::Finish`, `FastCasDecision::Abort`, and `CasCell::try_update`
  returning `Err`);
- `Relaxed` for `CasCell`'s `Debug` formatting, which is diagnostic-only.

## Retries, drops, panics, ABA, and fairness

`CasCell::update` and `try_update` have no retry bound or fairness guarantee.
Under sustained contention an operation can be delayed indefinitely, and its
transition closure can run repeatedly. Such closures should be cheap and should
not perform non-idempotent side effects. `FastCas::execute` and `update_by`
bound CAS attempts according to the normalized `FastCasPolicy` and return
`FastCasError::Conflict` when conflicts prevent committing within that budget.

Whenever a speculative update loses a CAS race in either `CasCell` or `FastCas`,
the business output value produced for that attempt is dropped before spinning,
yielding, or returning `FastCasError::Conflict`. If a transition closure panics
while computing a candidate state or decision, no CAS write runs for that
attempt and shared state is unchanged by it. Conversely, if a destructor for a
captured value panics while the closure is dropped after a successful CAS
commit, the state update has already committed and is not rolled back.

The state comparison observes only the current `u64` value. It cannot detect an
ABA sequence that changes a value and later restores it. Encode a generation
counter in the state word when intermediate transitions matter. Success and
error metadata describe the terminal attempt; another writer can change shared
state immediately afterward.

## One-shot compare-update and commit order

`FastCas::compare_update` and `FastCas::compare_update_with` execute a single
strong `compare_set` without a preliminary `load` and ignore the executor's
`FastCasPolicy`. On mismatch or a lost race they return `FastCasError::Conflict`
with `attempts == 1` and the `Acquire`-observed current value.
`compare_update_with` invokes its `FnOnce` output factory at most once, strictly
after a successful commit, passing `(expected, next)`. On conflict the factory
is dropped without running. If the factory panics, `next` has already been
committed and is not rolled back.

## Historical benchmark

Workload protocol notes and baseline measurements remain in the
[historical benchmark report](benchmark-20261112.md).

## Downstream integration and migration boundary

As observed in the local checkout on 2026-11-12, `rs-cas` does not declare a
`qubit-fast-cas` dependency and its crate root does not re-export this crate;
the extraction design's proposed re-export is historical, not a current
compatibility guarantee. `rs-state-machine`, `rs-progress`, and `rs-executor`
declare direct `qubit-fast-cas` dependencies. Their inspected call sites use the
policy, state, executor, or higher-level state-machine APIs; no inspected call
site directly uses `compare_update_with`, so the `FnOnce` relaxation requires no
migration there. This is a dated local source observation, not a claim about
remote repository state.

The crate targets Rust 1.100.1+ and retains the `u64` state representation.
Compared with `qubit-cas` 0.8's `usize` state and `qubit_atomic::Atomic<usize>`
alias, callers may need to convert state values and replace other low-level
atomic operations with `CasCell` methods or a separately owned atomic. The
focused `load`, `store`, `swap`, and `compare_set` methods remain available.
