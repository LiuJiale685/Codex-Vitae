//! 世界播报：从事件日志幂等派生只读播报条目（Stage 3）。
//!
//! 幂等键 `(event_id, phase)`；事件被环形淘汰时对应播报一并移除。
//! 文案只承载「观测事实 / 关联因素 / 待验证假设」三段，不生成因果句。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{EventKind, EventLog, Fact, EventRecord};

/// 一条播报。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BroadcastItem {
    pub broadcast_id: u64,
    pub event_id: u64,
    pub phase: String,
    pub kind: String,
    pub tick: u64,
    pub cell: Option<(u32, u32)>,
    /// 严重度：原型口径，阶段越靠后越高。
    pub severity: f64,
    pub observed: Vec<Fact>,
    pub hypotheses: Vec<String>,
}

/// 播报日志（索引可重建）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BroadcastLog {
    items: Vec<BroadcastItem>,
    next_id: u64,
    /// 索引可由 `items` 重建，不进入 JSON（元组键不能作为 JSON 对象键）。
    #[serde(skip)]
    keys: BTreeMap<(u64, String), u64>,
}

impl BroadcastLog {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
            keys: BTreeMap::new(),
        }
    }

    pub fn items(&self) -> &[BroadcastItem] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// 从 `items` 重建幂等索引（快照恢复后调用）。
    pub fn rebuild_indexes(&mut self) {
        self.keys.clear();
        for item in &self.items {
            self.keys
                .insert((item.event_id, item.phase.clone()), item.broadcast_id);
        }
    }

    /// 与事件日志同步：先淘汰已不在事件环中的播报，再按幂等键补充新条目。
    pub fn sync(&mut self, events: &EventLog) {
        let live: std::collections::BTreeSet<u64> =
            events.records().iter().map(|r| r.event_id).collect();
        self.items.retain(|i| live.contains(&i.event_id));
        self.keys.retain(|(event_id, _), _| live.contains(event_id));

        for record in events.records() {
            match record.kind {
                EventKind::DisasterPhase => {
                    let phase = fact_value(record, "phase")
                        .unwrap_or_else(|| "unknown".to_string());
                    let kind = fact_value(record, "disaster")
                        .unwrap_or_else(|| "disaster".to_string());
                    let key = (record.event_id, phase.clone());
                    if self.keys.contains_key(&key) {
                        continue;
                    }
                    let id = self.next_id.max(1);
                    self.next_id = id + 1;
                    self.keys.insert(key, id);
                    self.items.push(BroadcastItem {
                        broadcast_id: id,
                        event_id: record.event_id,
                        phase: phase.clone(),
                        kind: kind.clone(),
                        tick: record.tick,
                        cell: record.cell,
                        severity: match phase.as_str() {
                            "precursor" => 0.25,
                            "active" => 1.0,
                            "receding" => 0.6,
                            "recovering" => 0.3,
                            _ => 0.1,
                        },
                        observed: record.observed.clone(),
                        hypotheses: record
                            .hypotheses
                            .iter()
                            .map(|h| h.statement.clone())
                            .collect(),
                    });
                }
                EventKind::FamilyExtinction | EventKind::PopulationCrash => {
                    let key = (record.event_id, "event".to_string());
                    if self.keys.contains_key(&key) {
                        continue;
                    }
                    let id = self.next_id.max(1);
                    self.next_id = id + 1;
                    self.keys.insert(key, id);
                    self.items.push(BroadcastItem {
                        broadcast_id: id,
                        event_id: record.event_id,
                        phase: "event".to_string(),
                        kind: record.kind.as_str().to_string(),
                        tick: record.tick,
                        cell: record.cell,
                        severity: 1.0,
                        observed: record.observed.clone(),
                        hypotheses: record
                            .hypotheses
                            .iter()
                            .map(|h| h.statement.clone())
                            .collect(),
                    });
                }
                _ => {}
            }
        }
        // 播报条目同样有界，避免 UI 查询成本随长跑增长。
        const MAX_ITEMS: usize = 512;
        if self.items.len() > MAX_ITEMS {
            let drop_n = self.items.len() - MAX_ITEMS;
            let evicted: Vec<(u64, String)> = self
                .items
                .drain(0..drop_n)
                .map(|i| (i.event_id, i.phase))
                .collect();
            for key in evicted {
                self.keys.remove(&key);
            }
        }
    }

    pub fn state_hash(&self) -> u64 {
        let mut h = cv_core::hash::StableHasher::new().domain("cv.broadcast.v1");
        h.write_u64(self.next_id);
        h.write_u64(self.items.len() as u64);
        for i in &self.items {
            h.write_u64(i.broadcast_id);
            h.write_u64(i.event_id);
            h.write_str(&i.phase);
        }
        h.finish()
    }
}

fn fact_value(record: &EventRecord, label: &str) -> Option<String> {
    record.observed.iter().find_map(|f| match f {
        Fact::Category(l, v) if l == label => Some(v.clone()),
        _ => None,
    })
}
