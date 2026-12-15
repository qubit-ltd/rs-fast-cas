# Qubit Fast CAS

[![Rust CI](https://github.com/qubit-ltd/rs-fast-cas/actions/workflows/ci.yml/badge.svg)](https://github.com/qubit-ltd/rs-fast-cas/actions/workflows/ci.yml)
[![Coverage](https://img.shields.io/endpoint?url=https://qubit-ltd.github.io/rs-fast-cas/coverage-badge.json)](https://qubit-ltd.github.io/rs-fast-cas/coverage/)
[![Crates.io](https://img.shields.io/crates/v/qubit-fast-cas.svg?color=blue)](https://crates.io/crates/qubit-fast-cas)
[![Rust](https://img.shields.io/badge/rust-1.100.1+-blue.svg?logo=rust)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](LICENSE)
[![English Document](https://img.shields.io/badge/Document-English-blue.svg)](README.md)

面向可复用 `u64` 状态机的轻量级 compare-and-swap（CAS）原语。

`CasCell` 持有一个可在 `const` 与 `static` 上下文初始化的原子 `u64` 状态字，并提供
无界重试的函数式更新循环；`FastCas` 在此基础上增加有界自旋/让出策略以及强类型的
成功、错误和尝试次数信息，不引入堆分配、钩子或执行报告。

## 安装

需要 Rust **1.100.1** 或更高版本。

```toml
[dependencies]
qubit-fast-cas = "^0.4"
```

## CasCell

当 CAS 冲突只是内部并发细节，并且更新应持续重试直至提交或被业务错误中止时，使用
`CasCell`。

```rust
use qubit_fast_cas::CasCell;

static STATE: CasCell = CasCell::new(10);

let previous = STATE.update(|current| (current + 1, current));

assert_eq!(previous, 10);
assert_eq!(STATE.load(), 11);
```

并发冲突发生后，`update` 和 `try_update` 的闭包可能执行多次。因此闭包应保持低开销，
并避免不可重复执行的副作用。

## FastCas

当调用方需要明确的冲突尝试预算和尝试次数信息时，使用 `FastCas`。闭包可返回
`FastCasDecision::update` 提交新状态、返回 `FastCasDecision::finish` 在不写入的
情况下成功结束，或返回 `FastCasDecision::abort` 立即携带业务错误中止。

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

`FastCasState` 是 `CasCell` 的类型别名，所有状态值均使用 `u64`。单次辅助方法
`FastCas::compare_update` 与 `FastCas::compare_update_with` 仅执行一次强
`compare_set`（`attempts == 1`），忽略执行器上配置的重试策略。

## 并发语义

- **内存序**：`load` 使用 `Acquire`；`store` 使用 `Release`；`swap` 使用
  `AcqRel`；`compare_set` 与所有提交写入的更新路径（`CasCell::update`、
  `CasCell::try_update`、`FastCasDecision::Update` 与
  `FastCas::compare_update[_with]`，即使写入的新值等于旧值）均使用强 CAS，成功为
  `AcqRel`、失败为 `Acquire`。只读退出路径（`FastCasDecision::Finish`、
  `FastCasDecision::Abort` 以及 `CasCell::try_update` 返回 `Err`）不执行读改写，
  仅具备当次 `load` 的 `Acquire` 内存序。`CasCell` 的 `Debug` 格式化使用 `Relaxed`
  读取，仅用于诊断输出。
- **投机输出析构与异常展开**：当某次投机更新在 CAS 竞争中失利时，该次尝试已构造的
  业务输出值会在进入下一次重试或返回 `FastCasError::Conflict` 前立即释放。转换闭包在
  CAS 提交前发生 panic 不会修改共享状态；而 `compare_update_with` 的提交后输出工厂
  发生 panic（或提交成功后闭包捕获值在析构时发生 panic）不会回滚已提交的状态。
- **公平性与 ABA**：`CasCell::update` 和 `try_update` 的重试不保证公平性，也没有完成
  时间上界；需要有界冲突预算时应使用 `FastCas`。比较操作只检查当前 `u64` 值，无法检测
  ABA 变化；若必须识别中间状态变化，应在状态字中编码版本号。成功或错误元数据中的状态值
  只代表终止尝试时的观测，其他写入者随后可能立即改变共享状态。

## 从 qubit-cas 0.8 迁移

Fast CAS 状态值从 `usize` 改为 `u64`。`FastCasState` 也从
`qubit_atomic::Atomic<usize>` 的别名改为 `CasCell` 的别名。`load`、`store`、
`swap` 和 `compare_set` 仍可直接使用；其他 `Atomic` 操作应改用
`CasCell::update`/`try_update`，或在确实需要底层操作时自行持有独立的原子类型。

## 更多资料

- [当前设计说明](doc/design.zh_CN.md)：架构分层、并发契约与迁移边界。
- [API 文档](https://docs.rs/qubit-fast-cas)：docs.rs 在线参考。
- [历史基准报告](doc/benchmark-20261112.md)：基准测试协议说明与基线测量记录。

## 测试

当前 crate 未定义 Cargo feature，因此 `--all-features` 与 `--no-default-features`
验证同一套 API。

```bash
cargo test --locked
./.infra/bin/ci-check.sh
./.infra/bin/coverage.sh
```

## 许可证

Copyright (c) 2025 - 2026. Haixing Hu. All rights reserved.

本项目基于 Apache License 2.0 授权。完整许可证文本请参阅 [LICENSE](LICENSE)。

## 贡献

欢迎贡献。请遵循 Rust API 指南，及时更新公共 API 文档与测试；提交 Pull Request
前，请运行 `./.infra/bin/align-ci.sh` 格式化代码，并运行
`./.infra/bin/ci-check.sh` 检查 CI 要求。

## 作者

**Haixing Hu** - *Qubit Co. Ltd.*

仓库地址：[https://github.com/qubit-ltd/rs-fast-cas](https://github.com/qubit-ltd/rs-fast-cas)
