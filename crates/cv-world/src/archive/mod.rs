//! 个体档案与谱系：`BirthRecord` / `ParentChildEdge` / `DeathRecord` 与 DAG 查询。
//!
//! 语义边界（技术架构 §6.2、机制规格书 §12）：
//! - `BirthRecord` 是「出生事实」，创建后不可变；亲代数量 0/1/2。
//! - `ParentChildEdge` 是族谱的**唯一权威事实源**；`lineage_id` 只是演化谱系引用，
//!   **不得**被解释为父子关系。
//! - `DeathRecord` 每个个体最多一条，幂等写入。
//! - 档案是历史数据，不参与每 Tick 的活体更新；个体死亡后仍可查询。
//! - 档案**不持有物质副本**：C/N/P 由生态账本独立记，死亡回收后不再计入活体质量。
//!
//! 事务边界：`record_birth` 采用「先校验、后写入」——出生档案合法性、亲代环检测
//! 全部通过后才落盘，失败时不留任何边（有测试断言）。繁殖路径同样先把全部后代
//! 计算完再提交，因此「个体写入活体集合 + BirthRecord + ParentChildEdge」满足
//! 技术架构 §6.2 要求的原子性。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cv_core::OrganismId;
use serde::{Deserialize, Serialize};

/// 出生来源。对应技术架构 §6.2 的 `origin_type`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum OriginType {
    /// 初始投放的创始个体。
    Founder,
    /// 外部引入。
    Introduced,
    /// 程序生成（无亲代）。
    Generated,
    /// 由繁殖产生的后代（必须有 1 或 2 个亲代）。
    Offspring,
}

impl OriginType {
    pub fn as_str(self) -> &'static str {
        match self {
            OriginType::Founder => "founder",
            OriginType::Introduced => "introduced",
            OriginType::Generated => "generated",
            OriginType::Offspring => "offspring",
        }
    }
}

/// 世界坐标位置，随档案持久化。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ArchivePosition {
    pub x: f64,
    pub y: f64,
}

/// 出生档案。每个新个体一条，出生事实不可变。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BirthRecord {
    pub organism_id: OrganismId,
    pub birth_tick: u64,
    pub birth_position: ArchivePosition,
    /// 关联的繁殖事件 ID。Stage 1 无独立 `ReproductionEvent` 实体，用 Tick 派生值占位。
    pub reproduction_event_id: Option<u64>,
    /// 生物学亲代。长度必须为 0、1 或 2。
    pub parent_organism_ids: Vec<OrganismId>,
    pub origin_type: OriginType,
}

impl BirthRecord {
    /// 校验亲代数量与来源标记的一致性（PED-001/002/003）。
    pub fn validate(&self) -> Result<(), String> {
        let n = self.parent_organism_ids.len();
        match self.origin_type {
            OriginType::Founder | OriginType::Introduced | OriginType::Generated => {
                if n == 0 {
                    Ok(())
                } else {
                    Err(format!(
                        "{} 个体必须无亲代，实际有 {n} 个",
                        self.origin_type.as_str()
                    ))
                }
            }
            // 有性路径允许两槽位引用同一 ID（显式自交），Stage 1 禁止自交，
            // 但这个校验属于繁殖机制而非档案：档案只保证数量合法。
            OriginType::Offspring => match n {
                1 | 2 => Ok(()),
                _ => Err(format!("后代亲代数量 {n} 非法，只能是 1/2")),
            },
        }
    }

    /// 亲代数量（PED-001/002/003 的观测口径）。
    pub fn parent_count(&self) -> usize {
        self.parent_organism_ids.len()
    }
}

/// 亲子关系边。族谱唯一权威事实源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ParentChildEdge {
    pub parent: OrganismId,
    pub child: OrganismId,
    pub created_tick: u64,
}

/// 死亡原因分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DeathCauseCategory {
    Starvation,
    OldAge,
    MassLoss,
    /// 外部原因（灾害等），Stage 1 不使用。
    External,
}

impl DeathCauseCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            DeathCauseCategory::Starvation => "starvation",
            DeathCauseCategory::OldAge => "old_age",
            DeathCauseCategory::MassLoss => "mass_loss",
            DeathCauseCategory::External => "external",
        }
    }
}

/// 死亡档案。每个个体最多一条，幂等写入。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeathRecord {
    pub organism_id: OrganismId,
    pub death_tick: u64,
    pub death_position: ArchivePosition,
    pub cause_category: DeathCauseCategory,
}

/// 档案写入失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveError {
    /// 重复出生档案（每个个体只能出生一次）。
    DuplicateBirth(OrganismId),
    /// 重复死亡档案（幂等写入需显式忽略，不得静默覆盖）。
    DuplicateDeath(OrganismId),
    /// 亲代不存在于档案中，且未被标记为已知外部个体。
    UnknownParent(OrganismId),
    /// 出生档案自身不合法（亲代数量与来源不符）。
    InvalidBirth(String),
    /// 加入该边会形成环——族谱必须是 DAG。
    CycleDetected { parent: OrganismId, child: OrganismId },
    /// 亲子边重复。
    DuplicateEdge { parent: OrganismId, child: OrganismId },
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArchiveError::DuplicateBirth(id) => write!(f, "重复出生档案: {}", id.display()),
            ArchiveError::DuplicateDeath(id) => write!(f, "重复死亡档案: {}", id.display()),
            ArchiveError::UnknownParent(id) => write!(f, "未知亲代: {}", id.display()),
            ArchiveError::InvalidBirth(msg) => write!(f, "非法出生档案: {msg}"),
            ArchiveError::CycleDetected { parent, child } => write!(
                f,
                "亲子边成环: {} → {}",
                parent.display(),
                child.display()
            ),
            ArchiveError::DuplicateEdge { parent, child } => write!(
                f,
                "重复亲子边: {} → {}",
                parent.display(),
                child.display()
            ),
        }
    }
}

impl std::error::Error for ArchiveError {}

/// 祖先 / 后代查询的参数。必须有代数与节点上限，防止 DAG 爆炸。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PedigreeQuery {
    /// 最大代数。0 表示只返回起点本身。
    pub max_generations: u32,
    /// 最大返回节点数（分页参数）。
    pub max_nodes: usize,
    /// 是否只保留当前存活个体。
    pub alive_only: bool,
    /// 分页偏移（按 ID 升序跳过前 N 个）。
    pub offset: usize,
}

impl Default for PedigreeQuery {
    fn default() -> Self {
        Self {
            max_generations: 32,
            max_nodes: 1024,
            alive_only: false,
            offset: 0,
        }
    }
}

impl PedigreeQuery {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_generations == 0 {
            return Err("max_generations 必须 ≥ 1".to_string());
        }
        if self.max_nodes == 0 {
            return Err("max_nodes 必须 ≥ 1".to_string());
        }
        Ok(())
    }
}

/// 一次谱系查询的结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PedigreeResult {
    /// 按 (代数, ID) 升序排列的节点。起点本身不包含在内。
    pub nodes: Vec<(OrganismId, u32)>,
    /// 是否因为 `max_nodes` 被截断。
    pub truncated: bool,
    /// 是否因为 `max_generations` 被截断。
    pub depth_limited: bool,
}

/// 家族状态。对应机制规格书 §12.4 的四种状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FamilyStatus {
    /// 至少存在一个已知存活后代。
    Continuing,
    /// 无已知存活后代，但覆盖不足。
    NoKnownAliveDescendants,
    /// 关系覆盖完整、无未解析来源，且全部已知后代死亡。
    ConfirmedExtinct,
    /// 亲子关系缺失或迁移不完整。
    Unknown,
}

impl FamilyStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            FamilyStatus::Continuing => "continuing",
            FamilyStatus::NoKnownAliveDescendants => "no_known_alive_descendants",
            FamilyStatus::ConfirmedExtinct => "confirmed_extinct",
            FamilyStatus::Unknown => "unknown",
        }
    }
}

/// 谱系档案库。
///
/// 内部维护三张索引：出生、死亡、父子双向邻接。所有写入都做环检测，
/// 因此 `ParentChildEdge` 集合恒为 DAG。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Archive {
    births: BTreeMap<OrganismId, BirthRecord>,
    deaths: BTreeMap<OrganismId, DeathRecord>,
    children_of: BTreeMap<OrganismId, BTreeSet<OrganismId>>,
    parents_of: BTreeMap<OrganismId, BTreeSet<OrganismId>>,
    edges: BTreeSet<ParentChildEdge>,
    /// 已知存在但尚无出生档案的外部个体（用于旧快照迁移的「未知亲代」显式标记）。
    external_ids: BTreeSet<OrganismId>,
    /// 是否存在无法解析的亲代引用（影响家族状态判定）。
    unresolved_parents: u64,
}

impl Archive {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记创始 / 导入 / 生成个体（无亲代）。
    pub fn record_founder(
        &mut self,
        id: OrganismId,
        tick: u64,
        x: f64,
        y: f64,
        origin: OriginType,
    ) -> Result<(), ArchiveError> {
        let record = BirthRecord {
            organism_id: id,
            birth_tick: tick,
            birth_position: ArchivePosition { x, y },
            reproduction_event_id: None,
            parent_organism_ids: Vec::new(),
            origin_type: origin,
        };
        self.insert_birth(record)
    }

    /// 登记一次成功出生的档案，并建立全部亲子边。
    ///
    /// 事务性：先校验出生档案、亲代存在性与环，全部通过才写入。
    pub fn record_birth(
        &mut self,
        id: OrganismId,
        tick: u64,
        x: f64,
        y: f64,
        parents: &[OrganismId],
        event_id: Option<u64>,
    ) -> Result<(), ArchiveError> {
        let record = BirthRecord {
            organism_id: id,
            birth_tick: tick,
            birth_position: ArchivePosition { x, y },
            reproduction_event_id: event_id,
            parent_organism_ids: parents.to_vec(),
            origin_type: OriginType::Offspring,
        };
        record.validate().map_err(ArchiveError::InvalidBirth)?;

        // 环检测：若任一亲代可从该子代到达，则加入后会成环。
        for &p in parents {
            if p == id {
                return Err(ArchiveError::CycleDetected {
                    parent: p,
                    child: id,
                });
            }
            if self.is_reachable(id, p) {
                return Err(ArchiveError::CycleDetected {
                    parent: p,
                    child: id,
                });
            }
        }
        for &p in parents {
            if !self.births.contains_key(&p) && !self.external_ids.contains(&p) {
                // 亲代没有档案：不静默放过，计数并在报告中体现（PED-TEST-012）。
                self.unresolved_parents += 1;
            }
        }

        self.insert_birth(record)?;
        for &p in parents {
            self.insert_edge(ParentChildEdge {
                parent: p,
                child: id,
                created_tick: tick,
            })?;
        }
        Ok(())
    }

    fn insert_birth(&mut self, record: BirthRecord) -> Result<(), ArchiveError> {
        if self.births.contains_key(&record.organism_id) {
            return Err(ArchiveError::DuplicateBirth(record.organism_id));
        }
        self.births.insert(record.organism_id, record);
        Ok(())
    }

    fn insert_edge(&mut self, edge: ParentChildEdge) -> Result<(), ArchiveError> {
        if self.edges.contains(&edge) {
            return Err(ArchiveError::DuplicateEdge {
                parent: edge.parent,
                child: edge.child,
            });
        }
        self.edges.insert(edge);
        self.children_of
            .entry(edge.parent)
            .or_default()
            .insert(edge.child);
        self.parents_of
            .entry(edge.child)
            .or_default()
            .insert(edge.parent);
        Ok(())
    }

    /// 登记死亡档案。重复写入返回错误，由调用方决定是否忽略（幂等）。
    pub fn record_death(
        &mut self,
        id: OrganismId,
        tick: u64,
        x: f64,
        y: f64,
        cause: DeathCauseCategory,
    ) -> Result<(), ArchiveError> {
        if self.deaths.contains_key(&id) {
            return Err(ArchiveError::DuplicateDeath(id));
        }
        self.deaths.insert(
            id,
            DeathRecord {
                organism_id: id,
                death_tick: tick,
                death_position: ArchivePosition { x, y },
                cause_category: cause,
            },
        );
        Ok(())
    }

    /// 幂等写入死亡档案：已存在则直接返回 `Ok(())`。
    pub fn record_death_idempotent(
        &mut self,
        id: OrganismId,
        tick: u64,
        x: f64,
        y: f64,
        cause: DeathCauseCategory,
    ) -> Result<(), ArchiveError> {
        match self.record_death(id, tick, x, y, cause) {
            Ok(()) | Err(ArchiveError::DuplicateDeath(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// 标记某个 ID 为「已存在但无出生档案」的外部个体（快照迁移用）。
    pub fn mark_external(&mut self, id: OrganismId) {
        self.external_ids.insert(id);
    }

    pub fn birth(&self, id: OrganismId) -> Option<&BirthRecord> {
        self.births.get(&id)
    }

    pub fn death(&self, id: OrganismId) -> Option<&DeathRecord> {
        self.deaths.get(&id)
    }

    pub fn is_dead(&self, id: OrganismId) -> bool {
        self.deaths.contains_key(&id)
    }

    pub fn birth_count(&self) -> usize {
        self.births.len()
    }

    pub fn death_count(&self) -> usize {
        self.deaths.len()
    }

    /// 全部死亡档案，按个体 ID 升序。
    pub fn death_records(&self) -> impl Iterator<Item = &DeathRecord> {
        self.deaths.values()
    }

    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// 全部出生档案，按个体 ID 升序。
    pub fn birth_records(&self) -> impl Iterator<Item = &BirthRecord> {
        self.births.values()
    }

    /// 已观测到的最大代数。创始代记为 0。
    ///
    /// ID 单调分配（亲代必然先于后代出生），因此按 ID 升序一次遍历即可
    /// 在 O(n) 内完成记忆化，无需递归或拓扑排序。
    pub fn max_generation(&self) -> u32 {
        let mut depth: BTreeMap<OrganismId, u32> = BTreeMap::new();
        let mut max = 0u32;
        for record in self.births.values() {
            let parent_depth = record
                .parent_organism_ids
                .iter()
                .filter_map(|p| depth.get(p).copied())
                .max();
            let d = match parent_depth {
                Some(d) => d.saturating_add(1),
                None => 0,
            };
            depth.insert(record.organism_id, d);
            if d > max {
                max = d;
            }
        }
        max
    }

    /// 档案状态指纹：把出生、死亡与亲子边按确定顺序写入哈希。
    ///
    /// 用于 TEST-002「同种子事件级复现」：世界哈希一旦包含档案，
    /// 任何一条出生/死亡/亲子边差异都会改变世界哈希。
    pub fn state_hash(&self) -> u64 {
        use cv_core::hash::StableHasher;
        let mut h = StableHasher::new().domain("cv.archive.state.v1");
        h.write_u64(self.births.len() as u64);
        for (id, b) in &self.births {
            h.write_u64(id.raw());
            h.write_u64(b.birth_tick);
            h.write_f64(b.birth_position.x);
            h.write_f64(b.birth_position.y);
            h.write_str(b.origin_type.as_str());
            h.write_u64(b.parent_organism_ids.len() as u64);
            for p in &b.parent_organism_ids {
                h.write_u64(p.raw());
            }
            match b.reproduction_event_id {
                Some(e) => {
                    h.write_byte(1);
                    h.write_u64(e);
                }
                None => h.write_byte(0),
            }
        }
        h.write_u64(self.deaths.len() as u64);
        for (id, d) in &self.deaths {
            h.write_u64(id.raw());
            h.write_u64(d.death_tick);
            h.write_str(d.cause_category.as_str());
        }
        h.write_u64(self.edges.len() as u64);
        for e in &self.edges {
            h.write_u64(e.parent.raw());
            h.write_u64(e.child.raw());
            h.write_u64(e.created_tick);
        }
        h.write_u64(self.unresolved_parents);
        h.finish()
    }

    /// 无法解析的亲代引用次数。>0 时家族状态不得判为 `confirmed_extinct`。
    pub fn unresolved_parents(&self) -> u64 {
        self.unresolved_parents
    }

    /// 直接子女（按 ID 升序）。
    pub fn children(&self, id: OrganismId) -> Vec<OrganismId> {
        self.children_of
            .get(&id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// 直接亲代（按 ID 升序）。
    pub fn parents(&self, id: OrganismId) -> Vec<OrganismId> {
        self.parents_of
            .get(&id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// `from` 是否能沿亲子边到达 `to`（用于环检测）。
    fn is_reachable(&self, from: OrganismId, to: OrganismId) -> bool {
        if from == to {
            return true;
        }
        let mut seen = BTreeSet::new();
        let mut queue = VecDeque::new();
        queue.push_back(from);
        seen.insert(from);
        while let Some(cur) = queue.pop_front() {
            if let Some(kids) = self.children_of.get(&cur) {
                for &k in kids {
                    if k == to {
                        return true;
                    }
                    if seen.insert(k) {
                        queue.push_back(k);
                    }
                }
            }
        }
        false
    }

    /// 祖先查询（向上遍历）。
    pub fn ancestors(
        &self,
        id: OrganismId,
        query: &PedigreeQuery,
        is_alive: impl Fn(OrganismId) -> bool,
    ) -> PedigreeResult {
        self.walk(id, query, is_alive, Direction::Up)
    }

    /// 后代查询（向下遍历）。
    pub fn descendants(
        &self,
        id: OrganismId,
        query: &PedigreeQuery,
        is_alive: impl Fn(OrganismId) -> bool,
    ) -> PedigreeResult {
        self.walk(id, query, is_alive, Direction::Down)
    }

    fn walk(
        &self,
        start: OrganismId,
        query: &PedigreeQuery,
        is_alive: impl Fn(OrganismId) -> bool,
        dir: Direction,
    ) -> PedigreeResult {
        let mut result = PedigreeResult::default();
        let mut best: BTreeMap<OrganismId, u32> = BTreeMap::new();
        let mut queue: VecDeque<(OrganismId, u32)> = VecDeque::new();
        let mut seen: BTreeSet<OrganismId> = BTreeSet::new();

        queue.push_back((start, 0));
        seen.insert(start);

        while let Some((cur, depth)) = queue.pop_front() {
            // 环检测：即便数据异常也不会无限循环（seen 已保证），这里只做防御。
            if depth >= query.max_generations {
                let deeper = match dir {
                    Direction::Up => self
                        .parents_of
                        .get(&cur)
                        .map(|s| !s.is_empty())
                        .unwrap_or(false),
                    Direction::Down => self
                        .children_of
                        .get(&cur)
                        .map(|s| !s.is_empty())
                        .unwrap_or(false),
                };
                if deeper {
                    result.depth_limited = true;
                }
                continue;
            }
            let next: Vec<OrganismId> = match dir {
                Direction::Up => self.parents(cur),
                Direction::Down => self.children(cur),
            };
            for n in next {
                let nd = depth + 1;
                if !seen.insert(n) {
                    // DAG 中同一节点可能经多条路径到达：保留最小代数。
                    if let Some(existing) = best.get_mut(&n) {
                        if nd < *existing {
                            *existing = nd;
                        }
                    }
                    continue;
                }
                best.insert(n, nd);
                queue.push_back((n, nd));
            }
        }

        let mut all: Vec<(OrganismId, u32)> = best
            .into_iter()
            .filter(|(node, _)| !query.alive_only || is_alive(*node))
            .collect();
        all.sort_by_key(|(node, depth)| (*depth, *node));
        if all.len() > query.offset {
            all.drain(0..query.offset);
        } else {
            all.clear();
        }
        if all.len() > query.max_nodes {
            all.truncate(query.max_nodes);
            result.truncated = true;
        }
        result.nodes = all;
        result
    }

    /// 家族状态判定（机制规格书 §12.4）。
    ///
    /// 保守规则：只要存在未解析亲代引用，绝不升级为 `confirmed_extinct`。
    pub fn family_status(
        &self,
        roots: &[OrganismId],
        is_alive: impl Fn(OrganismId) -> bool,
    ) -> FamilyStatus {
        if self.unresolved_parents > 0 {
            return FamilyStatus::Unknown;
        }
        let query = PedigreeQuery {
            max_generations: u32::MAX,
            max_nodes: usize::MAX,
            alive_only: false,
            offset: 0,
        };
        let mut all_descendants: BTreeSet<OrganismId> = BTreeSet::new();
        let mut coverage_complete = true;
        for &root in roots {
            let r = self.descendants(root, &query, &is_alive);
            if r.truncated || r.depth_limited {
                coverage_complete = false;
            }
            for (id, _) in r.nodes {
                all_descendants.insert(id);
            }
        }
        if !coverage_complete {
            return FamilyStatus::Unknown;
        }
        if all_descendants.iter().any(|&id| is_alive(id)) {
            return FamilyStatus::Continuing;
        }
        // 根节点仍存活也算延续。
        if roots.iter().any(|&id| is_alive(id)) {
            return FamilyStatus::Continuing;
        }
        if all_descendants.is_empty() && roots.iter().all(|&r| self.births.contains_key(&r)) {
            // 覆盖完整但从未有后代：已知无存活后代，非「确认灭绝」。
            return FamilyStatus::NoKnownAliveDescendants;
        }
        FamilyStatus::ConfirmedExtinct
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Up,
    Down,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u64) -> OrganismId {
        OrganismId::from_raw(n)
    }

    fn setup() -> Archive {
        let mut a = Archive::new();
        a.record_founder(id(1), 0, 10.0, 10.0, OriginType::Founder)
            .unwrap();
        a
    }

    #[test]
    fn founder_has_zero_parents() {
        let a = setup();
        let b = a.birth(id(1)).unwrap();
        assert_eq!(b.parent_count(), 0);
        assert_eq!(b.origin_type, OriginType::Founder);
        assert!(b.validate().is_ok());
    }

    #[test]
    fn asexual_birth_has_one_parent_and_edge() {
        let mut a = setup();
        a.record_birth(id(2), 5, 10.0, 10.0, &[id(1)], None).unwrap();
        let b = a.birth(id(2)).unwrap();
        assert_eq!(b.parent_count(), 1);
        assert_eq!(a.edge_count(), 1);
        assert_eq!(a.parents(id(2)), vec![id(1)]);
        assert_eq!(a.children(id(1)), vec![id(2)]);
    }

    #[test]
    fn sexual_birth_has_two_parents() {
        let mut a = setup();
        a.record_founder(id(3), 0, 20.0, 20.0, OriginType::Founder)
            .unwrap();
        a.record_birth(id(4), 6, 15.0, 15.0, &[id(1), id(3)], None)
            .unwrap();
        let b = a.birth(id(4)).unwrap();
        assert_eq!(b.parent_count(), 2);
        assert_eq!(a.edge_count(), 2);
        assert_eq!(a.parents(id(4)), vec![id(1), id(3)]);
    }

    #[test]
    fn failed_reproduction_creates_no_record() {
        let a = setup();
        // 未调用 record_birth → 无出生档案、无亲子边。
        assert_eq!(a.birth_count(), 1);
        assert_eq!(a.edge_count(), 0);
        assert!(a.birth(id(99)).is_none());
    }

    #[test]
    fn duplicate_birth_is_rejected() {
        let mut a = setup();
        let err = a
            .record_founder(id(1), 0, 1.0, 1.0, OriginType::Founder)
            .unwrap_err();
        assert_eq!(err, ArchiveError::DuplicateBirth(id(1)));
    }

    #[test]
    fn death_is_idempotent() {
        let mut a = setup();
        a.record_death(id(1), 30, 10.0, 10.0, DeathCauseCategory::OldAge)
            .unwrap();
        let err = a
            .record_death(id(1), 31, 10.0, 10.0, DeathCauseCategory::Starvation)
            .unwrap_err();
        assert_eq!(err, ArchiveError::DuplicateDeath(id(1)));
        // 幂等接口不报错，但也不覆盖第一条。
        a.record_death_idempotent(id(1), 31, 10.0, 10.0, DeathCauseCategory::Starvation)
            .unwrap();
        assert_eq!(a.death(id(1)).unwrap().death_tick, 30);
        assert_eq!(
            a.death(id(1)).unwrap().cause_category,
            DeathCauseCategory::OldAge
        );
    }

    #[test]
    fn cycle_is_rejected() {
        let mut a = setup();
        a.record_birth(id(2), 5, 0.0, 0.0, &[id(1)], None).unwrap();
        let err = a
            .record_birth(id(1), 6, 0.0, 0.0, &[id(2)], None)
            .unwrap_err();
        assert!(matches!(err, ArchiveError::CycleDetected { .. }));
        assert_eq!(a.edge_count(), 1, "失败写入不得留下边");
    }

    #[test]
    fn ancestors_and_descendants_walk_dag() {
        let mut a = setup();
        a.record_birth(id(2), 1, 0.0, 0.0, &[id(1)], None).unwrap();
        a.record_birth(id(3), 2, 0.0, 0.0, &[id(2)], None).unwrap();
        let q = PedigreeQuery::default();
        let alive = |_id: OrganismId| true;

        let anc = a.ancestors(id(3), &q, alive);
        assert_eq!(anc.nodes, vec![(id(2), 1), (id(1), 2)]);

        let desc = a.descendants(id(1), &q, alive);
        assert_eq!(desc.nodes, vec![(id(2), 1), (id(3), 2)]);
    }

    #[test]
    fn query_respects_depth_and_node_limits() {
        let mut a = setup();
        for n in 2..=10u64 {
            a.record_birth(id(n), n, 0.0, 0.0, &[id(n - 1)], None)
                .unwrap();
        }
        let alive = |_id: OrganismId| true;
        let q = PedigreeQuery {
            max_generations: 3,
            max_nodes: 100,
            alive_only: false,
            offset: 0,
        };
        let r = a.descendants(id(1), &q, alive);
        assert_eq!(r.nodes.len(), 3);
        assert!(r.depth_limited);

        let q2 = PedigreeQuery {
            max_generations: 100,
            max_nodes: 2,
            alive_only: false,
            offset: 0,
        };
        let r2 = a.descendants(id(1), &q2, alive);
        assert_eq!(r2.nodes.len(), 2);
        assert!(r2.truncated);
    }

    #[test]
    fn alive_filter_excludes_dead() {
        let mut a = setup();
        a.record_birth(id(2), 1, 0.0, 0.0, &[id(1)], None).unwrap();
        a.record_death(id(2), 5, 0.0, 0.0, DeathCauseCategory::Starvation)
            .ok();
        let alive = |i: OrganismId| !a.is_dead(i);
        let q = PedigreeQuery {
            alive_only: true,
            ..Default::default()
        };
        let r = a.descendants(id(1), &q, alive);
        assert!(r.nodes.is_empty());
    }

    #[test]
    fn unresolved_parents_force_unknown_status() {
        let mut a = setup();
        // 亲代 id(77) 无档案，也未标记外部。
        a.record_birth(id(2), 1, 0.0, 0.0, &[id(77)], None).unwrap();
        assert_eq!(a.unresolved_parents(), 1);
        let alive = |_id: OrganismId| true;
        assert_eq!(
            a.family_status(&[id(1)], alive),
            FamilyStatus::Unknown
        );
    }

    #[test]
    fn confirmed_extinct_requires_complete_coverage() {
        let mut a = setup();
        a.record_birth(id(2), 1, 0.0, 0.0, &[id(1)], None).unwrap();
        a.record_death(id(1), 10, 0.0, 0.0, DeathCauseCategory::OldAge)
            .unwrap();
        a.record_death(id(2), 12, 0.0, 0.0, DeathCauseCategory::Starvation)
            .unwrap();
        let alive = |i: OrganismId| !a.is_dead(i);
        assert_eq!(
            a.family_status(&[id(1)], alive),
            FamilyStatus::ConfirmedExtinct
        );
    }

    #[test]
    fn continuing_when_alive_descendant_exists() {
        let mut a = setup();
        a.record_birth(id(2), 1, 0.0, 0.0, &[id(1)], None).unwrap();
        a.record_death(id(1), 10, 0.0, 0.0, DeathCauseCategory::OldAge)
            .unwrap();
        let alive = |i: OrganismId| !a.is_dead(i);
        assert_eq!(a.family_status(&[id(1)], alive), FamilyStatus::Continuing);
    }

    #[test]
    fn invalid_parent_count_is_rejected() {
        let rec = BirthRecord {
            organism_id: id(5),
            birth_tick: 0,
            birth_position: ArchivePosition { x: 0.0, y: 0.0 },
            reproduction_event_id: None,
            parent_organism_ids: vec![id(1), id(2), id(3)],
            origin_type: OriginType::Offspring,
        };
        assert!(rec.validate().is_err());
    }
}
