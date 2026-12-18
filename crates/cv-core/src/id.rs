//! 永久唯一 `organism_id` 分配器（技术架构 §6.2、PRD §5.7.2、参数手册 ID-001/ID-002）。
//!
//! 编码方案（128-bit 语义，落在 64 位紧凑表示）：
//!
//! ```text
//! bit 63..48   world_namespace   (16 bit，世界标识)
//! bit 47..32   branch_namespace  (16 bit，0 = 主分支)
//! bit 31..0    sequence          (32 bit，分支内单调递增)
//! ```
//!
//! 语义保证：
//! - 同一世界不同分支的 ID 天然不冲突（branch_namespace 不同）。
//! - 分支继承快照中已存在的 ID；分支内新 ID 从快照恢复的 `next_sequence` 继续。
//! - 已分配的 ID 永不回收；死亡个体只是退出活体集合，不影响分配器。
//! - 分配器状态随快照持久化，恢复不得回退。
//!
//! 说明：文档允许“世界命名空间 + 单调递增序号或等价 128-bit 方案”。
//! 这里采用 64 位紧凑方案，避免在 Stage 0 引入 128 位整数序列化开销；
//! 若后续需要更大空间，升级 `schema_version` 并用 `u128` 扩展，属于兼容性演进。

use serde::{Deserialize, Serialize};

const SEQUENCE_BITS: u32 = 32;
const BRANCH_SHIFT: u32 = SEQUENCE_BITS;
const WORLD_SHIFT: u32 = SEQUENCE_BITS + 16;

/// 永久个体标识。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct OrganismId(u64);

impl OrganismId {
    /// 由三部分组合。`world_namespace` 与 `branch_namespace` 各 16 位。
    pub fn compose(world_namespace: u16, branch_namespace: u16, sequence: u32) -> Self {
        Self(
            ((world_namespace as u64) << WORLD_SHIFT)
                | ((branch_namespace as u64) << BRANCH_SHIFT)
                | sequence as u64,
        )
    }

    pub fn raw(self) -> u64 {
        self.0
    }

    /// 从原始 64 位值还原。仅用于快照反序列化，不参与 ID 分配。
    pub fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub fn world_namespace(self) -> u16 {
        (self.0 >> WORLD_SHIFT) as u16
    }

    pub fn branch_namespace(self) -> u16 {
        ((self.0 >> BRANCH_SHIFT) & 0xFFFF) as u16
    }

    pub fn sequence(self) -> u32 {
        (self.0 & 0xFFFF_FFFF) as u32
    }

    /// 便于 CLI/报告展示的稳定字符串形式，如 `w3f2-b00-0000000a`。
    pub fn display(self) -> String {
        format!(
            "w{:04x}-b{:02x}-{:08x}",
            self.world_namespace(),
            self.branch_namespace(),
            self.sequence()
        )
    }
}

/// 分配器状态。必须随快照持久化（ID-002）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganismIdAllocator {
    world_namespace: u16,
    branch_namespace: u16,
    next_sequence: u32,
    /// 已分配总数（含本分支创建，不含从快照继承的历史 ID）。用于诊断。
    allocated_in_branch: u64,
}

impl OrganismIdAllocator {
    /// 新建分配器。`world_namespace` 通常取自世界种子的低位。
    pub fn new(world_namespace: u16, branch_namespace: u16) -> Self {
        Self {
            world_namespace,
            branch_namespace,
            next_sequence: 0,
            allocated_in_branch: 0,
        }
    }

    /// 从世界种子确定性派生世界命名空间，避免不同种子世界撞号。
    pub fn world_namespace_from_seed(seed: u64) -> u16 {
        let mixed = seed ^ (seed >> 32) ^ 0xA5A5_5A5A_A5A5_5A5A;
        // 使用 SplitMix64 的混合步骤提高低位随机性。
        let mut z = mixed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z & 0xFFFF) as u16
    }

    pub fn world_namespace(&self) -> u16 {
        self.world_namespace
    }

    pub fn branch_namespace(&self) -> u16 {
        self.branch_namespace
    }

    pub fn next_sequence(&self) -> u32 {
        self.next_sequence
    }

    pub fn allocated_in_branch(&self) -> u64 {
        self.allocated_in_branch
    }

    /// 分配一个新的永久 ID。序号只增不减。
    pub fn allocate(&mut self) -> Result<OrganismId, String> {
        let seq = self.next_sequence;
        let next = seq
            .checked_add(1)
            .ok_or_else(|| "organism_id 序号在本分支内耗尽".to_string())?;
        self.next_sequence = next;
        self.allocated_in_branch += 1;
        Ok(OrganismId::compose(
            self.world_namespace,
            self.branch_namespace,
            seq,
        ))
    }

    /// 从快照继承：确保继承来的最大序号不会导致后续分配重复。
    ///
    /// 仅在加载旧快照/合并分支时使用。正常加载已包含 `next_sequence`，
    /// 本方法是确定性的安全兜底，不改变既有 ID。
    pub fn observe_existing(&mut self, id: OrganismId) {
        if id.world_namespace() != self.world_namespace
            || id.branch_namespace() != self.branch_namespace
        {
            return;
        }
        let needed = id.sequence().saturating_add(1);
        if needed > self.next_sequence {
            self.next_sequence = needed;
        }
    }

    /// 在保持既有 ID 不变的前提下切换到新分支命名空间。
    ///
    /// 用于从父快照创建实验分支：继承历史 ID，新 ID 使用新的 branch_namespace。
    pub fn fork_into_branch(&self, branch_namespace: u16) -> Self {
        let mut forked = Self {
            world_namespace: self.world_namespace,
            branch_namespace,
            next_sequence: self.next_sequence,
            allocated_in_branch: 0,
        };
        // 若切回同一命名空间（例如 branch 0 → 0），必须保证不重复。
        if branch_namespace == self.branch_namespace {
            forked.next_sequence = self.next_sequence;
        }
        forked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_monotonic() {
        let mut alloc = OrganismIdAllocator::new(0x1234, 0);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..10_000 {
            let id = alloc.allocate().unwrap();
            assert!(seen.insert(id.raw()), "出现重复 ID: {}", id.display());
        }
        assert_eq!(alloc.next_sequence(), 10_000);
    }

    #[test]
    fn dead_ids_are_not_reused() {
        let mut alloc = OrganismIdAllocator::new(7, 0);
        let first = alloc.allocate().unwrap();
        // 模拟“个体死亡”：分配器不受影响。
        let second = alloc.allocate().unwrap();
        assert_ne!(first, second);
        assert!(second.sequence() > first.sequence());
    }

    #[test]
    fn branches_do_not_collide() {
        let mut main = OrganismIdAllocator::new(0x00AB, 0);
        let main_ids: Vec<_> = (0..100).map(|_| main.allocate().unwrap()).collect();
        let mut branch_a = main.fork_into_branch(1);
        let mut branch_b = main.fork_into_branch(2);
        let a_ids: Vec<_> = (0..100).map(|_| branch_a.allocate().unwrap()).collect();
        let b_ids: Vec<_> = (0..100).map(|_| branch_b.allocate().unwrap()).collect();

        let mut all = std::collections::HashSet::new();
        for id in main_ids.iter().chain(a_ids.iter()).chain(b_ids.iter()) {
            assert!(all.insert(id.raw()), "跨分支冲突: {}", id.display());
        }
        // 分支继承父分支的序号进度（ID 靠 branch_namespace 区分，因此不会重复），
        // 新分配从父分支的 next_sequence 继续，避免“分支内序号回到 0”造成误导。
        assert_eq!(a_ids[0].sequence(), 100);
        assert_eq!(a_ids[0].world_namespace(), main_ids[0].world_namespace());
        assert_ne!(a_ids[0].branch_namespace(), main_ids[0].branch_namespace());
    }

    #[test]
    fn observe_existing_prevents_reuse_after_restore() {
        let mut alloc = OrganismIdAllocator::new(9, 0);
        for _ in 0..5 {
            alloc.allocate().unwrap();
        }
        // 模拟“从只带实体列表、不带分配器状态的旧快照恢复”。
        let mut restored = OrganismIdAllocator::new(9, 0);
        for seq in 0..5u32 {
            restored.observe_existing(OrganismId::compose(9, 0, seq));
        }
        let next = restored.allocate().unwrap();
        assert_eq!(next.sequence(), 5);
    }

    #[test]
    fn allocator_roundtrip() {
        let mut alloc = OrganismIdAllocator::new(0x2222, 3);
        for _ in 0..42 {
            alloc.allocate().unwrap();
        }
        let json = serde_json::to_string(&alloc).unwrap();
        let mut restored: OrganismIdAllocator = serde_json::from_str(&json).unwrap();
        assert_eq!(alloc.allocate().unwrap(), restored.allocate().unwrap());
    }
}
