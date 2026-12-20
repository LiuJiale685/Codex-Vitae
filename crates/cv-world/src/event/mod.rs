//! 事件日志：观测事实 / 关联因素 / 待验证假设三层的强类型事件记录。
//!
//! 语义边界（机制规格书 §10、技术架构 §6、PRD §5.7.7、§10.1 P0-11）：
//! - **观测事实**：系统统计或实体状态中实际发生的变化，由引擎直接写入。
//! - **关联因素**：事件窗口内同期变化、可能相关的环境/生态指标；**不是因果**。
//! - **待验证假设**：需要对照实验才能判断的解释；**不得与事实混在同一列表**，
//!   也不得据此生成「因为…所以…」的确定因果文案。
//!
//! 写入策略（PRD §5.5、机制规格书 §4.2、§10）：
//! - 只记录**改变种群/世界状态**的事件（出生、死亡、账本违规、负池）；
//!   普通行为失败与失败交配只进繁殖漏斗计数器，**不逐条写事件**。
//! - 事件日志有界：默认保留最近 `DEFAULT_MAX_EVENTS` 条，同时维护
//!   累计条数与分类计数，避免 100k Tick 下无限增长（PRD §12）。
//! - `event_id` 单调递增且分配顺序确定，同 Tick 内按写入顺序编号，
//!   因此同种子必然得到同一事件序列（TEST-002）。
//!
//! 幂等：`(tick, kind, 主要实体)` 相同的事件重复写入会被忽略，
//! 对应「相同事件阶段幂等去重」的下沉实现。

use std::collections::BTreeMap;

use cv_core::hash::StableHasher;
use cv_core::OrganismId;
use serde::{Deserialize, Serialize};

pub mod broadcast;

pub use broadcast::{BroadcastItem, BroadcastLog};

/// 事件默认保留上限。文档未给出该数值（见 `docs/stage-1-open-issues.md`），
/// Stage 1 取与 `MAX_RECENT_BIRTHS` 同量级的保守值。
pub const DEFAULT_MAX_EVENTS: usize = 4096;

/// 事件类型。
///
/// Stage 1 只覆盖**改变世界状态**的四类；播报、灾害、分类与家族事件属后续阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum EventKind {
    /// 一次成功出生（个体创建 + 出生档案 + 亲子边已提交）。
    Birth,
    /// 一次个体死亡（活体集合移除 + 死亡档案已写入）。
    Death,
    /// 账本相对残差超阈值。正常运行不应出现。
    LedgerViolation,
    /// 出现负资源池。这是硬性不变量破坏，正常运行不应出现。
    NegativePool,
    /// 灾害阶段切换（Stage 3）。
    DisasterPhase,
    /// 发育事件：卵批孵化/失败、分娩、妊娠终止（Stage 3）。
    Development,
    /// 重大种群崩溃（Stage 3，按配置阈值）。
    PopulationCrash,
    /// 区域恢复（Stage 3）。
    RegionRecovery,
    /// 家族灭绝（Stage 3，仅在 `confirmed_extinct` 时播报）。
    FamilyExtinction,
    /// 一次实际繁殖（Stage 5A）：只记录成功产出，失败仍留在 R1 漏斗。
    Reproduction,
    /// 社会关系状态变化（Stage 5A）：纽带/照料/群体/成员的建立或解除。
    ///
    /// 只是播报；关系历史的事实源是 `social` 事实表（环形事件日志可被淘汰）。
    SocialTransition,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Birth => "birth",
            EventKind::Death => "death",
            EventKind::LedgerViolation => "ledger_violation",
            EventKind::NegativePool => "negative_pool",
            EventKind::DisasterPhase => "disaster_phase",
            EventKind::Development => "development",
            EventKind::PopulationCrash => "population_crash",
            EventKind::RegionRecovery => "region_recovery",
            EventKind::FamilyExtinction => "family_extinction",
            EventKind::Reproduction => "reproduction",
            EventKind::SocialTransition => "social_transition",
        }
    }

    pub fn all() -> [EventKind; 11] {
        [
            EventKind::Birth,
            EventKind::Death,
            EventKind::LedgerViolation,
            EventKind::NegativePool,
            EventKind::DisasterPhase,
            EventKind::Development,
            EventKind::PopulationCrash,
            EventKind::RegionRecovery,
            EventKind::FamilyExtinction,
            EventKind::Reproduction,
            EventKind::SocialTransition,
        ]
    }
}

/// 一条观测事实。只允许承载引擎真实观测到的状态，不允许承载推测。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Fact {
    /// 质量类数值（单位见参数手册）。
    Mass(String, f64),
    /// 计数量。
    Count(String, u64),
    /// 与某个个体 ID 关联的事实。
    Entity(String, OrganismId),
    /// 分类/枚举事实，如死亡原因。
    Category(String, String),
}

impl Fact {
    pub fn mass(label: impl Into<String>, value: f64) -> Self {
        Fact::Mass(label.into(), value)
    }

    pub fn count(label: impl Into<String>, value: u64) -> Self {
        Fact::Count(label.into(), value)
    }

    pub fn entity(label: impl Into<String>, id: OrganismId) -> Self {
        Fact::Entity(label.into(), id)
    }

    pub fn category(label: impl Into<String>, value: impl Into<String>) -> Self {
        Fact::Category(label.into(), value.into())
    }

    pub fn label(&self) -> &str {
        match self {
            Fact::Mass(l, _) | Fact::Count(l, _) | Fact::Entity(l, _) | Fact::Category(l, _) => l,
        }
    }

    pub fn as_text(&self) -> String {
        match self {
            Fact::Mass(l, v) => format!("{l}={v:.6}"),
            Fact::Count(l, v) => format!("{l}={v}"),
            Fact::Entity(l, id) => format!("{l}={}", id.display()),
            Fact::Category(l, v) => format!("{l}={v}"),
        }
    }
}

/// 待验证假设。必须显式声明「需要什么对照实验才能判断」。
///
/// Stage 1 不生成任何假设（引擎还没有对照组实验），保留类型是为了让
/// 事实与假设在类型层面**不可能混淆**。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hypothesis {
    /// 假设陈述，措辞必须是不确定语气。
    pub statement: String,
    /// 判定该假设所需的最小对照实验。
    pub required_experiment: String,
}

/// 一条事件记录。字段与技术架构 §6 `EventRecord` 对齐。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventRecord {
    /// 全局单调递增事件 ID，从 1 开始。
    pub event_id: u64,
    pub tick: u64,
    pub kind: EventKind,
    /// 事件发生的环境格坐标；无法定位时为 `None`。
    pub cell: Option<(u32, u32)>,
    /// 关联实体（个体 ID）。按写入顺序，去重后保存。
    pub entity_refs: Vec<OrganismId>,
    /// 观测事实。
    pub observed: Vec<Fact>,
    /// 关联因素：同期变化，不构成因果。
    pub associated: Vec<Fact>,
    /// 待验证假设：需要对照实验。
    pub hypotheses: Vec<Hypothesis>,
}

impl EventRecord {
    /// 渲染一行可读摘要（用于 Headless 报告）。
    pub fn summary(&self) -> String {
        let facts: Vec<String> = self.observed.iter().map(|f| f.as_text()).collect();
        format!(
            "#{} t{} {} {}",
            self.event_id,
            self.tick,
            self.kind.as_str(),
            facts.join(" ")
        )
    }
}

/// 事件日志。
///
/// 内存有界：只保留最近 `max_events` 条；累计条数与分类计数单独维护，
/// 因此「事件总数」与「可查询明细」是两件事，前者不会因为截断而丢失。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventLog {
    records: Vec<EventRecord>,
    max_events: usize,
    next_event_id: u64,
    /// 累计写入条数（不受缓冲截断影响）。
    total_recorded: u64,
    /// 分类累计计数。
    counts: BTreeMap<String, u64>,
    /// 幂等去重键：`(tick, kind, 主要实体)`。
    ///
    /// 不进入序列化：恢复时由 `rebuild_indexes()` 从 `records` 重建，
    /// 避免 JSON 不支持的元组键，也避免存档里出现可推导的冗余。
    /// **容量与 `records` 同步**：环形淘汰一条事件就移除它的键，
    /// 因此索引大小恒 ≤ `max_events`，不会随长跑增长。
    #[serde(skip)]
    seen_keys: BTreeMap<(u64, EventKind, u64), u64>,
}

impl Default for EventLog {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_EVENTS)
    }
}

impl EventLog {
    pub fn new(max_events: usize) -> Self {
        Self {
            records: Vec::new(),
            max_events: max_events.max(1),
            next_event_id: 1,
            total_recorded: 0,
            counts: BTreeMap::new(),
            seen_keys: BTreeMap::new(),
        }
    }

    /// 追加一条事件，返回其 `event_id`。
    ///
    /// 幂等：若 `(tick, kind, 主要实体)` 已记录过，返回既有 ID 且不重复写入。
    pub fn push(
        &mut self,
        tick: u64,
        kind: EventKind,
        cell: Option<(u32, u32)>,
        entity_refs: Vec<OrganismId>,
        observed: Vec<Fact>,
        associated: Vec<Fact>,
        hypotheses: Vec<Hypothesis>,
    ) -> u64 {
        let primary = entity_refs.first().map(|id| id.raw()).unwrap_or(0);
        let key = (tick, kind, primary);
        if let Some(existing) = self.seen_keys.get(&key) {
            return *existing;
        }

        let event_id = self.next_event_id;
        self.next_event_id += 1;
        self.seen_keys.insert(key, event_id);
        self.total_recorded += 1;
        *self
            .counts
            .entry(kind.as_str().to_string())
            .or_insert(0) += 1;

        self.records.push(EventRecord {
            event_id,
            tick,
            kind,
            cell,
            entity_refs,
            observed,
            associated,
            hypotheses,
        });
        if self.records.len() > self.max_events {
            // 去重索引必须与环形缓冲同步淘汰：否则 100k Tick 长跑时
            // `seen_keys` 会按累计事件数无界增长（Stage 2 复检缺陷 #2）。
            // 被淘汰的事件已不可能被重放（Tick 只增不减），移除其键是安全的。
            let evicted = self.records.remove(0);
            let primary = evicted.entity_refs.first().map(|id| id.raw()).unwrap_or(0);
            self.seen_keys.remove(&(evicted.tick, evicted.kind, primary));
        }
        event_id
    }

    /// 保留的事件明细（按 `event_id` 升序）。
    pub fn records(&self) -> &[EventRecord] {
        &self.records
    }

    /// 累计写入条数（含已被缓冲淘汰的）。
    pub fn total_recorded(&self) -> u64 {
        self.total_recorded
    }

    /// 某类事件的累计次数。
    pub fn count_of(&self, kind: EventKind) -> u64 {
        self.counts.get(kind.as_str()).copied().unwrap_or(0)
    }

    /// 各类型累计计数。
    pub fn counts(&self) -> &BTreeMap<String, u64> {
        &self.counts
    }

    /// 恢复/加载后重建去重索引。
    ///
    /// `seen_keys` 不进快照（元组键无法 JSON 序列化），因此从保留的明细重建：
    /// 缓冲被淘汰的早期事件不再具备幂等保护，但它们已不可能被重放
    /// （世界 Tick 只增不减）。
    pub fn rebuild_indexes(&mut self) {
        self.seen_keys.clear();
        for r in &self.records {
            let primary = r.entity_refs.first().map(|id| id.raw()).unwrap_or(0);
            self.seen_keys
                .insert((r.tick, r.kind, primary), r.event_id);
        }
    }

    /// 从外部覆盖整个日志（仅供快照恢复使用）。
    pub fn restore(&mut self, loaded: EventLog) {
        *self = loaded;
        self.rebuild_indexes();
    }

    pub fn is_empty(&self) -> bool {
        self.total_recorded == 0
    }

    /// 按类型筛选明细。
    pub fn records_of(&self, kind: EventKind) -> Vec<&EventRecord> {
        self.records.iter().filter(|r| r.kind == kind).collect()
    }

    /// 事件序列指纹：`(event_id, tick, kind)` 三元组按时间顺序拼接。
    ///
    /// 用于 TEST-002：同种子必须得到完全一致的事件序列。
    pub fn sequence_hash(&self) -> u64 {
        let mut h = StableHasher::new().domain("cv.event.sequence.v1");
        for r in &self.records {
            h.write_u64(r.event_id);
            h.write_u64(r.tick);
            h.write_str(r.kind.as_str());
            h.write_u64(r.entity_refs.len() as u64);
            for id in &r.entity_refs {
                h.write_u64(id.raw());
            }
        }
        h.finish()
    }

    /// 事件日志状态指纹：包含累计计数，因此即便缓冲被截断也能反映差异。
    pub fn state_hash(&self) -> u64 {
        let mut h = StableHasher::new().domain("cv.event.log.v1");
        h.write_u64(self.next_event_id);
        h.write_u64(self.total_recorded);
        for kind in EventKind::all() {
            h.write_str(kind.as_str());
            h.write_u64(self.count_of(kind));
        }
        h.write_u64(self.sequence_hash());
        h.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oid(n: u64) -> OrganismId {
        OrganismId::from_raw(n)
    }

    #[test]
    fn event_ids_are_monotonic_from_one() {
        let mut log = EventLog::new(16);
        let a = log.push(
            0,
            EventKind::Birth,
            Some((1, 2)),
            vec![oid(10)],
            vec![Fact::count("offspring", 1)],
            vec![],
            vec![],
        );
        let b = log.push(
            0,
            EventKind::Death,
            Some((1, 2)),
            vec![oid(11)],
            vec![Fact::category("cause", "starvation")],
            vec![],
            vec![],
        );
        assert_eq!((a, b), (1, 2));
        assert_eq!(log.total_recorded(), 2);
    }

    #[test]
    fn duplicate_event_is_deduplicated() {
        let mut log = EventLog::new(16);
        let a = log.push(5, EventKind::Birth, None, vec![oid(3)], vec![], vec![], vec![]);
        let b = log.push(5, EventKind::Birth, None, vec![oid(3)], vec![], vec![], vec![]);
        assert_eq!(a, b);
        assert_eq!(log.total_recorded(), 1);
        assert_eq!(log.records().len(), 1);
    }

    #[test]
    fn buffer_is_bounded_but_totals_are_not() {
        let mut log = EventLog::new(4);
        for i in 0..20u64 {
            log.push(
                i,
                EventKind::Death,
                None,
                vec![oid(i + 1)],
                vec![],
                vec![],
                vec![],
            );
        }
        assert_eq!(log.records().len(), 4);
        assert_eq!(log.total_recorded(), 20);
        assert_eq!(log.count_of(EventKind::Death), 20);
        // 保留的是最近 4 条。
        assert_eq!(log.records()[3].tick, 19);
        // 去重索引与环形缓冲同步淘汰，不得随累计事件数增长。
        assert_eq!(log.seen_keys.len(), 4);
    }

    #[test]
    fn same_input_gives_same_sequence_hash() {
        let build = || {
            let mut log = EventLog::new(64);
            for i in 0..10u64 {
                log.push(
                    i,
                    EventKind::Birth,
                    Some((1, 1)),
                    vec![oid(i + 1)],
                    vec![Fact::count("n", i)],
                    vec![],
                    vec![],
                );
            }
            log
        };
        assert_eq!(build().sequence_hash(), build().sequence_hash());
        assert_eq!(build().state_hash(), build().state_hash());
    }

    #[test]
    fn different_tick_produces_different_sequence() {
        let mut a = EventLog::new(64);
        let mut b = EventLog::new(64);
        a.push(1, EventKind::Birth, None, vec![oid(1)], vec![], vec![], vec![]);
        b.push(2, EventKind::Birth, None, vec![oid(1)], vec![], vec![], vec![]);
        assert_ne!(a.sequence_hash(), b.sequence_hash());
    }

    #[test]
    fn facts_and_hypotheses_are_never_mixed() {
        let mut log = EventLog::new(8);
        log.push(
            0,
            EventKind::Death,
            Some((3, 4)),
            vec![oid(7)],
            vec![Fact::category("cause", "starvation")],
            vec![Fact::mass("detritus_c", 0.5)],
            vec![Hypothesis {
                statement: "饥饿可能与局部资源下降同期相关".to_string(),
                required_experiment: "同地形、不同初始资源密度的对照运行".to_string(),
            }],
        );
        let r = &log.records()[0];
        // 事实里只能出现 Fact，假设只能是 Hypothesis：类型层面不可混淆。
        assert_eq!(r.observed.len(), 1);
        assert_eq!(r.associated.len(), 1);
        assert_eq!(r.hypotheses.len(), 1);
        assert!(r
            .observed
            .iter()
            .all(|f| !f.as_text().contains("可能")));
    }

    #[test]
    fn records_of_filters_by_kind() {
        let mut log = EventLog::new(16);
        log.push(0, EventKind::Birth, None, vec![oid(1)], vec![], vec![], vec![]);
        log.push(0, EventKind::Death, None, vec![oid(2)], vec![], vec![], vec![]);
        log.push(1, EventKind::Birth, None, vec![oid(3)], vec![], vec![], vec![]);
        assert_eq!(log.records_of(EventKind::Birth).len(), 2);
        assert_eq!(log.records_of(EventKind::Death).len(), 1);
        assert_eq!(log.count_of(EventKind::NegativePool), 0);
    }
}
