//! 独立 RNG 子流系统（技术架构 §7.1）。
//!
//! 规则：
//! - 每个子系统拥有独立状态，新增随机调用不会影响其他子系统的序列。
//! - 所有状态可序列化并随快照恢复。
//! - 禁止在模拟逻辑中使用系统随机数（`std::time`、`rand::thread_rng` 等）。
//!
//! 实现：PCG-XSH-RR 32 位变体（O'Neill 2014），状态为 128 bit（state + increment）。
//! 每条子流用 SplitMix64 从 (world_seed, stream_id, branch_namespace) 派生，
//! 因此不同世界、不同子流、不同分支天然不重叠。

use serde::{Deserialize, Serialize};

/// RNG 子流标识。Stage 0 只启用前两个，其余建立接口以备后续阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RngStreamId {
    /// 世界生成（地形、水系）。与运行态分离。
    WorldGeneration,
    /// 环境（P1 天气/季节/扰动）。
    Environment,
    /// 生命变异（遗传突变）。
    LifeMutation,
    /// 繁殖。
    Reproduction,
    /// 灾害。
    Disaster,
    /// 实验干预（玩家手动投放、参数改动）。
    Experiment,
    /// 社会过程（Stage 5A：社会性状突变、非亲代照料抽样）。
    Social,
}

impl RngStreamId {
    pub const COUNT: usize = 7;

    pub fn index(self) -> usize {
        match self {
            RngStreamId::WorldGeneration => 0,
            RngStreamId::Environment => 1,
            RngStreamId::LifeMutation => 2,
            RngStreamId::Reproduction => 3,
            RngStreamId::Disaster => 4,
            RngStreamId::Experiment => 5,
            RngStreamId::Social => 6,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            RngStreamId::WorldGeneration => "world_generation",
            RngStreamId::Environment => "environment",
            RngStreamId::LifeMutation => "life_mutation",
            RngStreamId::Reproduction => "reproduction",
            RngStreamId::Disaster => "disaster",
            RngStreamId::Experiment => "experiment",
            RngStreamId::Social => "social",
        }
    }

    pub const ALL: [RngStreamId; RngStreamId::COUNT] = [
        RngStreamId::WorldGeneration,
        RngStreamId::Environment,
        RngStreamId::LifeMutation,
        RngStreamId::Reproduction,
        RngStreamId::Disaster,
        RngStreamId::Experiment,
        RngStreamId::Social,
    ];
}

const PCG_MULTIPLIER: u64 = 6364136223846793005;

/// SplitMix64：用于从种子派生各子流的初始状态。
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 单一 RNG 子流。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RngStream {
    id: RngStreamId,
    /// PCG 内部状态。
    state: u64,
    /// PCG 增量（必须为奇数）。
    increment: u64,
    /// 已产生的 64 位输出次数，便于报告与诊断。
    draws: u64,
}

impl RngStream {
    /// 从世界种子、子流 ID 和分支命名空间确定性派生。
    ///
    /// `branch_namespace` 为 0 表示主分支；实验分支使用非 0 且唯一的值，
    /// 保证分支随机序列与父分支不同但可复现。
    pub fn derive(world_seed: u64, id: RngStreamId, branch_namespace: u64) -> Self {
        let mut seeder = world_seed
            ^ (id.index() as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ branch_namespace.wrapping_mul(0xD6E8_FEB8_6659_FD93)
            ^ 0x0DE0_5EED_0BAD_F00D;
        let init_state = splitmix64(&mut seeder);
        let inc_raw = splitmix64(&mut seeder);
        let increment = (inc_raw << 1) | 1;

        let mut stream = Self {
            id,
            state: 0,
            increment,
            draws: 0,
        };
        // PCG 标准初始化：先用固定增量推进一次再叠加种子。
        stream.state = stream.state.wrapping_add(init_state);
        stream.next_u32();
        // 预热不属于对外抽样，计数归零，保证 `draws` = 实际交给调用方的随机数个数。
        stream.draws = 0;
        stream
    }

    pub fn id(&self) -> RngStreamId {
        self.id
    }

    pub fn draws(&self) -> u64 {
        self.draws
    }

    /// 状态指纹：把完整 128 位内部状态与抽样计数压成 64 位。
    ///
    /// 用于报告与测试断言「某子流状态未被扰动」。不消耗任何随机数。
    pub fn state_fingerprint(&self) -> u64 {
        let mut h = crate::hash::StableHasher::new().domain("cv.rng.stream.v1");
        h.write_str(self.id.as_str());
        h.write_u64(self.state);
        h.write_u64(self.increment);
        h.write_u64(self.draws);
        h.finish()
    }

    /// 生成 32 位随机数。
    pub fn next_u32(&mut self) -> u32 {
        let old = self.state;
        self.state = old
            .wrapping_mul(PCG_MULTIPLIER)
            .wrapping_add(self.increment);
        self.draws += 1;
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rot = (old >> 59) as u32;
        xorshifted.rotate_right(rot)
    }

    /// 生成 64 位随机数。
    pub fn next_u64(&mut self) -> u64 {
        ((self.next_u32() as u64) << 32) | self.next_u32() as u64
    }

    /// 生成 `[0, 1)` 的 f64。使用 53 位有效位，保证跨平台一致的位模式。
    pub fn next_f64(&mut self) -> f64 {
        let bits = self.next_u64() >> 11;
        (bits as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    /// 生成 `[min, max)` 的 f64。
    pub fn range_f64(&mut self, min: f64, max: f64) -> f64 {
        debug_assert!(max >= min);
        min + (max - min) * self.next_f64()
    }

    /// 生成 `[0, n)` 的整数，使用拒绝采样避免取模偏差。
    pub fn next_bounded(&mut self, n: u32) -> u32 {
        assert!(n > 0, "next_bounded 的上界必须为正");
        let threshold = n.wrapping_neg() % n;
        loop {
            let r = self.next_u32();
            if r >= threshold {
                return r % n;
            }
        }
    }

    /// 以概率 `p` 返回 true。
    pub fn next_bool(&mut self, p: f64) -> bool {
        self.next_f64() < p
    }

    /// 分支派生：同一子流在指定分支下的独立副本。父流状态不被修改。
    pub fn fork(&self, branch_namespace: u64) -> Self {
        // 用当前状态与分支命名空间重新派生，避免复制后两条流走同一序列。
        let mut seeder = self
            .state
            .rotate_left(17)
            .wrapping_add(self.increment)
            .wrapping_add(branch_namespace.wrapping_mul(0xA24B_AED4_963E_E407));
        let init_state = splitmix64(&mut seeder);
        let inc_raw = splitmix64(&mut seeder);
        let increment = (inc_raw << 1) | 1;
        let mut stream = Self {
            id: self.id,
            state: 0,
            increment,
            draws: 0,
        };
        stream.state = stream.state.wrapping_add(init_state);
        stream.next_u32();
        stream
    }
}

/// 全部子流的容器。以固定顺序保存，便于快照与哈希稳定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RngRegistry {
    streams: Vec<RngStream>,
}

impl RngRegistry {
    pub fn derive_all(world_seed: u64) -> Self {
        Self::derive_for_branch(world_seed, 0)
    }

    pub fn derive_for_branch(world_seed: u64, branch_namespace: u64) -> Self {
        let streams = RngStreamId::ALL
            .iter()
            .map(|id| RngStream::derive(world_seed, *id, branch_namespace))
            .collect();
        Self { streams }
    }

    pub fn stream(&self, id: RngStreamId) -> &RngStream {
        &self.streams[id.index()]
    }

    /// 取得可变子流。调用方必须明确指定子流，禁止跨系统借用。
    pub fn stream_mut(&mut self, id: RngStreamId) -> &mut RngStream {
        &mut self.streams[id.index()]
    }

    /// 派生一个新分支的 RNG 注册表，父注册表保持不变。
    pub fn fork_branch(&self, branch_namespace: u64) -> Self {
        let streams = self
            .streams
            .iter()
            .map(|s| s.fork(branch_namespace))
            .collect();
        Self { streams }
    }

    pub fn streams(&self) -> &[RngStream] {
        &self.streams
    }

    /// 追加缺失子流（仅旧档迁移使用）。
    ///
    /// Stage 5A 新增 `Social` 子流后，v2–v5 快照里的注册表只有 6 条；
    /// 缺失项按 `(seed, id, branch_namespace)` 派生补齐，已存在的流状态不变。
    /// 只允许在末尾追加，且顺序必须与 `RngStreamId::ALL` 一致。
    pub fn append_streams(
        &mut self,
        world_seed: u64,
        branch_namespace: u64,
        missing: &[RngStreamId],
    ) {
        for id in missing {
            self.streams
                .push(RngStream::derive(world_seed, *id, branch_namespace));
        }
    }

    pub fn total_draws(&self) -> u64 {
        self.streams.iter().map(|s| s.draws).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_sequence() {
        let mut a = RngStream::derive(42, RngStreamId::WorldGeneration, 0);
        let mut b = RngStream::derive(42, RngStreamId::WorldGeneration, 0);
        for _ in 0..128 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    #[test]
    fn streams_are_independent() {
        let mut base = RngStream::derive(7, RngStreamId::Environment, 0);
        let mut with_extra = RngStream::derive(7, RngStreamId::Environment, 0);
        // 提前多消耗一些，模拟“新增随机调用”。
        for _ in 0..37 {
            with_extra.next_u32();
        }
        // 其他子流不受影响。
        let mut other_a = RngStream::derive(7, RngStreamId::LifeMutation, 0);
        let mut other_b = RngStream::derive(7, RngStreamId::LifeMutation, 0);
        for _ in 0..16 {
            assert_eq!(other_a.next_u64(), other_b.next_u64());
        }
        // 原流仍按自身状态推进。
        assert_ne!(base.next_u64(), with_extra.next_u64());
    }

    #[test]
    fn different_streams_differ() {
        let mut a = RngStream::derive(99, RngStreamId::Disaster, 0);
        let mut b = RngStream::derive(99, RngStreamId::Experiment, 0);
        let va: Vec<u64> = (0..8).map(|_| a.next_u64()).collect();
        let vb: Vec<u64> = (0..8).map(|_| b.next_u64()).collect();
        assert_ne!(va, vb);
    }

    #[test]
    fn state_roundtrip_via_json() {
        let mut reg = RngRegistry::derive_all(1234);
        for _ in 0..10 {
            reg.stream_mut(RngStreamId::Environment).next_u64();
        }
        let json = serde_json::to_string(&reg).unwrap();
        let mut restored: RngRegistry = serde_json::from_str(&json).unwrap();
        let mut original = reg.clone();
        for _ in 0..10 {
            assert_eq!(
                original.stream_mut(RngStreamId::Environment).next_u64(),
                restored.stream_mut(RngStreamId::Environment).next_u64()
            );
        }
    }

    #[test]
    fn f64_in_unit_interval() {
        let mut s = RngStream::derive(5, RngStreamId::Reproduction, 0);
        for _ in 0..10_000 {
            let v = s.next_f64();
            assert!((0.0..1.0).contains(&v));
        }
    }

    #[test]
    fn bounded_respects_range() {
        let mut s = RngStream::derive(11, RngStreamId::Disaster, 0);
        for _ in 0..10_000 {
            assert!(s.next_bounded(7) < 7);
        }
    }

    #[test]
    fn fork_differs_from_parent() {
        let parent = RngStream::derive(3, RngStreamId::LifeMutation, 0);
        let mut forked = parent.fork(1);
        let mut parent = parent;
        assert_ne!(forked.next_u64(), parent.next_u64());
    }
}
