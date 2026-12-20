//! 社会关系 ID 分配器（Stage 5A）。
//!
//! 与 `OrganismIdAllocator` 同口径：单调递增、随快照持久化、恢复不得回退；
//! 分支继承计数器，分支内新 ID 不与已有 ID 冲突。
//! 分配顺序由单线程社会阶段的固定仲裁顺序决定，不依赖 `HashMap` 迭代。

use serde::{Deserialize, Serialize};

use cv_core::hash::StableHasher;

/// 六类社会实体各自的计数器。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocialIdAllocator {
    pub next_bond_id: u64,
    pub next_care_id: u64,
    pub next_unit_id: u64,
    pub next_membership_id: u64,
    pub next_reproduction_event_id: u64,
    pub next_aggregation_id: u64,
}

impl Default for SocialIdAllocator {
    fn default() -> Self {
        Self::new()
    }
}

impl SocialIdAllocator {
    pub fn new() -> Self {
        Self {
            next_bond_id: 1,
            next_care_id: 1,
            next_unit_id: 1,
            next_membership_id: 1,
            next_reproduction_event_id: 1,
            next_aggregation_id: 1,
        }
    }

    pub fn allocate_bond(&mut self) -> u64 {
        take(&mut self.next_bond_id)
    }

    pub fn allocate_care(&mut self) -> u64 {
        take(&mut self.next_care_id)
    }

    pub fn allocate_unit(&mut self) -> u64 {
        take(&mut self.next_unit_id)
    }

    pub fn allocate_membership(&mut self) -> u64 {
        take(&mut self.next_membership_id)
    }

    pub fn allocate_reproduction_event(&mut self) -> u64 {
        take(&mut self.next_reproduction_event_id)
    }

    pub fn allocate_aggregation(&mut self) -> u64 {
        take(&mut self.next_aggregation_id)
    }

    /// 旧档/异常值修复：计数器至少为 1。
    pub fn repair(&mut self) {
        for c in [
            &mut self.next_bond_id,
            &mut self.next_care_id,
            &mut self.next_unit_id,
            &mut self.next_membership_id,
            &mut self.next_reproduction_event_id,
            &mut self.next_aggregation_id,
        ] {
            if *c == 0 {
                *c = 1;
            }
        }
    }

    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u64(self.next_bond_id);
        h.write_u64(self.next_care_id);
        h.write_u64(self.next_unit_id);
        h.write_u64(self.next_membership_id);
        h.write_u64(self.next_reproduction_event_id);
        h.write_u64(self.next_aggregation_id);
    }
}

fn take(counter: &mut u64) -> u64 {
    let value = *counter;
    *counter = counter.saturating_add(1);
    value
}
