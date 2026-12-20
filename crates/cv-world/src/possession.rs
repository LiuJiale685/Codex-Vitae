//! 只读附身与决策证据缓冲（Stage 4，P1 个体观察）。
//!
//! 边界（ADR-0031/0032）：
//! - 附身是**纯观察元数据**：只记录“正在观察哪个个体”，不写入个体状态、
//!   不参与决策、不消耗 RNG、不进入 `full_state_hash`；
//! - 证据只对附身对象采样，普通个体仍只保留 `BehaviorWindow` 聚合计数；
//! - 证据缓冲区有界（默认 512 条），随快照的独立 `possession` 段持久化；
//! - 个体死亡后保留历史只读并标记死亡，不自动附身后代。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::behavior::DecisionEvidence;
use crate::life::Population;
use cv_core::OrganismId;

/// 默认证据缓冲容量（条）。按 15 Tick 一次的决策间隔约覆盖 5.3 模拟日。
pub const DEFAULT_EVIDENCE_CAPACITY: usize = 512;

/// 最多保留的死亡对象历史缓冲数量。
///
/// 附身对象死亡后保留只读历史（S4-Q4），但长期反复附身致死对象会让缓冲
/// 无限累积；超过上限时按死亡 Tick 淘汰最旧历史。
pub const MAX_DEAD_BUFFERS: usize = 8;

/// 附身参数（`possession` 段）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PossessionParams {
    /// 是否允许只读附身。
    pub enabled: bool,
    /// 每个附身对象的证据缓冲容量（条）。
    pub evidence_capacity: usize,
    /// 同时附身的对象数量上限（UI 一期只暴露 1 个）。
    pub max_observed: usize,
}

impl Default for PossessionParams {
    fn default() -> Self {
        Self {
            enabled: true,
            evidence_capacity: DEFAULT_EVIDENCE_CAPACITY,
            max_observed: 1,
        }
    }
}

impl PossessionParams {
    pub fn validate(&self) -> Result<(), String> {
        if self.evidence_capacity == 0 {
            return Err("possession.evidence_capacity 必须为正".to_string());
        }
        if self.max_observed == 0 {
            return Err("possession.max_observed 必须为正".to_string());
        }
        Ok(())
    }
}

/// 单个附身对象的环形证据缓冲。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvidenceBuffer {
    pub records: VecDeque<DecisionEvidence>,
    pub capacity: usize,
    /// 因容量上限被淘汰的记录数（覆盖度证据，不是失败）。
    #[serde(default)]
    pub dropped: u64,
}

impl EvidenceBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            records: VecDeque::new(),
            capacity: capacity.max(1),
            dropped: 0,
        }
    }

    /// 追加一条证据；超过容量时淘汰最旧记录并累计 `dropped`。
    pub fn push(&mut self, record: DecisionEvidence) {
        if self.records.len() >= self.capacity {
            self.records.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        self.records.push_back(record);
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn latest(&self) -> Option<&DecisionEvidence> {
        self.records.back()
    }

    /// 证据覆盖度：空缓冲为 `insufficient_evidence`，发生过淘汰为 `partial`。
    pub fn coverage_str(&self) -> &'static str {
        if self.records.is_empty() {
            "insufficient_evidence"
        } else if self.dropped > 0 {
            "partial"
        } else {
            "complete"
        }
    }
}

/// 世界级附身注册表（进快照，不入状态哈希）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PossessionState {
    /// 参数在快照中的副本（旧档缺失时用默认值补齐）。
    pub enabled: bool,
    pub capacity: usize,
    pub max_observed: usize,
    /// 当前正在观察的个体（原始 ID）。
    pub observed: BTreeSet<u64>,
    /// 证据缓冲：包含当前观察对象与已死亡但仍可查询历史的对象。
    pub buffers: BTreeMap<u64, EvidenceBuffer>,
    /// 已死亡附身对象的死亡 Tick（只读历史标记）。
    pub dead: BTreeMap<u64, u64>,
}

impl Default for PossessionState {
    fn default() -> Self {
        Self::new(&PossessionParams::default())
    }
}

impl PossessionState {
    pub fn new(params: &PossessionParams) -> Self {
        Self {
            enabled: params.enabled,
            capacity: params.evidence_capacity.max(1),
            max_observed: params.max_observed.max(1),
            observed: BTreeSet::new(),
            buffers: BTreeMap::new(),
            dead: BTreeMap::new(),
        }
    }

    /// 旧档恢复后修正非法容量，避免 0 容量缓冲永远无法记录。
    pub fn repair(&mut self) {
        if self.capacity == 0 {
            self.capacity = DEFAULT_EVIDENCE_CAPACITY;
        }
        if self.max_observed == 0 {
            self.max_observed = 1;
        }
        for buffer in self.buffers.values_mut() {
            if buffer.capacity == 0 {
                buffer.capacity = self.capacity;
            }
        }
        // 已死亡对象不允许继续留在观察集合里（旧档可能带出不一致状态）。
        for id in self.dead.keys().copied().collect::<Vec<_>>() {
            self.observed.remove(&id);
        }
        self.trim_dead_history();
    }

    pub fn is_observed(&self, id: u64) -> bool {
        self.observed.contains(&id)
    }

    pub fn is_dead(&self, id: u64) -> bool {
        self.dead.contains_key(&id)
    }

    pub fn buffer(&self, id: u64) -> Option<&EvidenceBuffer> {
        self.buffers.get(&id)
    }

    /// 附身一个活体个体。只接受当前存活个体；死亡个体请通过个体档案查看历史。
    pub fn attach(&mut self, population: &Population, id: OrganismId) -> Result<(), String> {
        if !self.enabled {
            return Err("只读附身未启用（possession.enabled=false）".to_string());
        }
        let alive = population
            .get(id)
            .map(|o| o.is_alive())
            .unwrap_or(false);
        if !alive {
            return Err(format!(
                "个体 {} 不存在或已死亡；死亡个体请通过个体档案查看历史",
                id.raw()
            ));
        }
        // 一期只保留一个附身对象：切换时清理旧活体缓冲，避免内存随切换累积。
        let previous: Vec<u64> = self.observed.iter().copied().collect();
        for old in previous {
            if old == id.raw() {
                continue;
            }
            self.observed.remove(&old);
            if !self.dead.contains_key(&old) {
                self.buffers.remove(&old);
            }
        }
        if self.observed.len() >= self.max_observed && !self.observed.contains(&id.raw()) {
            let drop = self.observed.iter().next().copied();
            if let Some(drop) = drop {
                self.observed.remove(&drop);
                if !self.dead.contains_key(&drop) {
                    self.buffers.remove(&drop);
                }
            }
        }
        self.observed.insert(id.raw());
        self.buffers
            .entry(id.raw())
            .or_insert_with(|| EvidenceBuffer::new(self.capacity));
        Ok(())
    }

    /// 解除附身。死亡对象的历史缓冲保留为只读证据；活体缓冲立即清理，
    /// 避免解除后仍能查询到“未附身个体”的陈旧证据。
    pub fn detach(&mut self) {
        self.observed.clear();
        self.buffers
            .retain(|id, _| self.dead.contains_key(id));
    }

    /// 标记死亡：保留缓冲与历史，移出观察集合。
    pub fn mark_dead(&mut self, id: u64, tick: u64) {
        if self.buffers.contains_key(&id) {
            self.dead.entry(id).or_insert(tick);
            self.observed.remove(&id);
            self.trim_dead_history();
        }
    }

    /// 死亡历史超过上限时，淘汰死亡 Tick 最旧的缓冲。
    fn trim_dead_history(&mut self) {
        while self.dead.len() > MAX_DEAD_BUFFERS {
            let oldest = self
                .dead
                .iter()
                .min_by_key(|(id, tick)| (**tick, **id))
                .map(|(id, _)| *id);
            let Some(id) = oldest else {
                break;
            };
            self.dead.remove(&id);
            self.buffers.remove(&id);
        }
    }

    /// 每 Tick 兜底：观察对象已不在活体集合时标记死亡。
    ///
    /// 遍历量等于附身上限（默认 1），不随种群规模增长。
    pub fn prune_dead(&mut self, population: &Population, tick: u64) {
        let stale: Vec<u64> = self
            .observed
            .iter()
            .copied()
            .filter(|raw| {
                population
                    .get(OrganismId::from_raw(*raw))
                    .map(|o| !o.is_alive())
                    .unwrap_or(true)
            })
            .collect();
        for raw in stale {
            self.mark_dead(raw, tick);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(tick: u64) -> DecisionEvidence {
        DecisionEvidence {
            tick,
            ..DecisionEvidence::default()
        }
    }

    #[test]
    fn buffer_is_bounded_and_counts_dropped() {
        let mut buffer = EvidenceBuffer::new(2);
        buffer.push(record(1));
        buffer.push(record(2));
        buffer.push(record(3));
        assert_eq!(buffer.len(), 2);
        assert_eq!(buffer.dropped, 1);
        assert_eq!(buffer.latest().map(|r| r.tick), Some(3));
    }

    #[test]
    fn params_validate_rejects_zero() {
        let mut params = PossessionParams::default();
        params.evidence_capacity = 0;
        assert!(params.validate().is_err());
        params.evidence_capacity = 512;
        params.max_observed = 0;
        assert!(params.validate().is_err());
    }

    #[test]
    fn repair_fixes_legacy_zero_capacity() {
        let mut state = PossessionState {
            enabled: true,
            capacity: 0,
            max_observed: 0,
            observed: BTreeSet::new(),
            buffers: BTreeMap::new(),
            dead: BTreeMap::new(),
        };
        state.repair();
        assert_eq!(state.capacity, DEFAULT_EVIDENCE_CAPACITY);
        assert_eq!(state.max_observed, 1);
    }

    #[test]
    fn detach_clears_live_buffer_and_keeps_dead_history() {
        let mut state = PossessionState::default();
        state.observed.insert(1);
        state.buffers.insert(1, EvidenceBuffer::new(4));
        state.dead.insert(2, 10);
        state.buffers.insert(2, EvidenceBuffer::new(4));

        state.detach();
        assert!(state.observed.is_empty());
        assert!(!state.buffers.contains_key(&1), "活体缓冲应被清理");
        assert!(state.buffers.contains_key(&2), "死亡历史应保留");
    }

    #[test]
    fn dead_history_is_bounded() {
        let mut state = PossessionState::default();
        for id in 1u64..=(MAX_DEAD_BUFFERS as u64 + 3) {
            state.buffers.insert(id, EvidenceBuffer::new(2));
            state.mark_dead(id, id);
        }
        assert_eq!(state.dead.len(), MAX_DEAD_BUFFERS);
        assert_eq!(state.buffers.len(), MAX_DEAD_BUFFERS);
        assert!(!state.dead.contains_key(&1), "最旧死亡历史应被淘汰");
        assert!(state.dead.contains_key(&(MAX_DEAD_BUFFERS as u64 + 3)));
    }
}
