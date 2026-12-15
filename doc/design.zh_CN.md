# 当前设计

本文说明 `qubit-fast-cas` 当前 API 与行为约定。[English version](design.md)
覆盖相同的设计契约。

## 分层与数据流

`CasCell` 持有一个 `qubit_atomic::Atomic<u64>`。`CasCell::new` 为 `const fn`，
`CasCell::default()` 将状态字初始化为 `0`，且 `#[repr(transparent)]` 在支持原生
64 位原子的目标平台上保持与 `std::sync::atomic::AtomicU64`（以及 64 位对齐目标上的
`u64`）完全一致的大小和对齐。`load`、`store`、`swap` 和 `compare_set` 提供聚焦的
原子状态字操作；`update` 与 `try_update` 接受函数式状态转换：闭包计算候选状态和
输出，再由强 compare-and-set 尝试提交。若竞争失利，当次尝试构造的投机输出会立即被
释放，随后闭包使用新观测到的状态重新计算。`try_update` 还会在闭包返回业务错误时
立即停止。

`FastCas` 在 `CasCell` 上应用有界冲突策略（`Once`、`Spin` 或 `SpinYield`，其中
`FastCasPolicy::default()` 与 `FastCas::default()` 均为 `Spin(16)`），并返回带
尝试次数信息的强类型决策、成功值或终止错误。`FastCasPolicy::normalize` 将零尝试预算
提升为 `1`，并对 `SpinYield` 强制满足 `1 <= spin_attempts <= max_attempts`，保证
首次尝试绝不让出线程，同时使直接构造的枚举字面量与构造器行为完全一致。`FastCasState`
是 `CasCell` 的类型别名。状态值使用 `u64`，尝试次数使用 `u32`。

## 内存序

读取、写入、交换和强 compare-and-set 使用 `qubit-atomic` 0.19 默认内存序：

- `load` 使用 `Acquire`；
- `store` 使用 `Release`；
- `swap` 使用 `AcqRel`；
- `compare_set` 与所有提交写入的转换路径（`CasCell::update`、`CasCell::try_update`
  返回 `Ok`、`FastCasDecision::Update` 以及 `FastCas::compare_update[_with]`，即使
  `next == current`）均执行强 CAS，成功为 `AcqRel`，失败为 `Acquire`；
- 只读退出路径（`FastCasDecision::Finish`、`FastCasDecision::Abort` 以及
  `CasCell::try_update` 返回 `Err`）不执行任何读改写，仅具备当次 `load` 的 `Acquire`
  内存序；
- `CasCell` 的 `Debug` 格式化使用 `Relaxed` 读取，仅用于诊断展示。

## 重试、投机输出析构、Panic、ABA 与公平性

`CasCell::update` 和 `try_update` 没有重试上限，也不保证公平性。持续竞争时，某次
操作可能长期得不到完成，转换闭包也可能重复运行；因此闭包应保持轻量，避免产生不可
重复执行的副作用。`FastCas::execute` 与 `update_by` 按归一化后的 `FastCasPolicy`
限制 CAS 尝试次数，在预算内因状态冲突未能提交时返回 `FastCasError::Conflict`。

无论在 `CasCell` 还是 `FastCas` 中，一旦某次投机更新在 CAS 竞争中失利，该次尝试已
构造的业务输出都会在自旋、让出或返回 `FastCasError::Conflict` 之前立即 `drop`。
如果转换闭包在计算候选状态或决策期间发生 panic，当次尝试尚未执行 CAS 写入，共享状态
不会被该次尝试修改；反之，若 CAS 已成功提交，而在函数返回释放闭包捕获值时析构函数发生
panic，已提交的状态变更不会回滚。

状态比较只检查当前 `u64` 值，无法识别先改变、随后又恢复原值的 ABA 序列。如果业务必须
识别中间状态变化，应在状态字中编码版本号。成功或错误元数据描述终止尝试时的观测；其他
线程可能紧接着再次修改共享状态。

## 单次条件更新与提交顺序

`FastCas::compare_update` 与 `FastCas::compare_update_with` 直接执行单次强
`compare_set`（无独立前置 `load`），不启用执行器上的 `FastCasPolicy`。当观测值与
`expected` 不匹配或单次 CAS 竞争失利时，返回 `attempts == 1` 且携带 `Acquire` 观测值的
`FastCasError::Conflict`。`compare_update_with` 仅在提交成功后调用至多一次 `FnOnce`
输出工厂并传入 `(expected, next)`；冲突时不会运行该工厂并直接将其释放。如果输出工厂
发生 panic，状态变更 `next` 已经提交，不会回滚。

## 历史基准

工作负载计时协议说明与早期基线测量结果保留在[历史基准报告](benchmark-20261112.md)中。

## 下游集成与迁移边界

截至 2026-11-12 对本地 checkout 的检查，`rs-cas` 未声明 `qubit-fast-cas` 依赖，
crate 根模块也没有重导出本 crate；提取设计中计划的重导出属于历史方案，不是当前的
兼容性保证。`rs-state-machine`、`rs-progress` 与 `rs-executor` 声明了直接依赖。已检查
的调用点使用策略、状态、执行器或更高层状态机 API；没有调用点直接使用
`compare_update_with`，因此将其约束放宽为 `FnOnce` 无需下游迁移。这是带日期的本地
源码观察，不代表远端仓库的最新状态。

本 crate 面向 Rust 1.100.1 及以上版本，状态表示保持为 `u64`。相较于 `qubit-cas` 0.8
中的 `usize` 状态及 `qubit_atomic::Atomic<usize>` 类型别名，调用方可能需要转换状态值，
并将其他底层原子操作改用 `CasCell` 方法，或单独持有所需原子类型。`load`、`store`、
`swap` 和 `compare_set` 仍可使用。
