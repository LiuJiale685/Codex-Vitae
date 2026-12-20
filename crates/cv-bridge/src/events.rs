//! 事件面板数据通道（PRD §6.2、§5.7.7）。
//!
//! 观测事实 / 关联因素 / 待验证假设三层结构原样转出，绝不合并成一句结论。
//! 事件日志是有界环（Stage 1 为 4096 条），UI 只能看到最近事件；
//! 累计条数单独给出，UI 必须同时显示「已缓冲 N 条 / 累计 M 条」，
//! 不得让玩家误以为事件总量就只有 N。

use cv_world::event::{EventKind, EventRecord};
use cv_world::world::World;
use serde::{Deserialize, Serialize};

use crate::types::{id_text, IdName};

/// 事实（观测事实与关联因素共用，由 `kind` 层区分）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactDto {
    pub label: String,
    pub value: String,
}

/// 待验证假设。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HypothesisDto {
    pub statement: String,
    pub required_experiment: String,
}

/// 事件 DTO。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventDto {
    pub event_id: u64,
    pub tick: u64,
    pub kind: String,
    pub cell: Option<[u32; 2]>,
    pub entities: Vec<String>,
    /// 观测事实。
    pub observed: Vec<FactDto>,
    /// 关联因素（同期变化，不构成因果）。
    pub associated: Vec<FactDto>,
    /// 待验证假设。
    pub hypotheses: Vec<HypothesisDto>,
    /// 是否为“世界播报”类事件（Stage 2 只做去重展示，不产生新播报）。
    pub broadcast: bool,
}

/// 事件过滤条件。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EventFilter {
    /// 只看 event_id > since_event_id 的事件（增量拉取）。
    #[serde(default)]
    pub since_event_id: u64,
    pub tick_from: Option<u64>,
    pub tick_to: Option<u64>,
    pub cell: Option<[u32; 2]>,
    /// 实体 ID（十进制字符串）。
    pub entity: Option<String>,
    pub kind: Option<String>,
    #[serde(default)]
    pub limit: usize,
}

/// 事件查询结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventPage {
    pub events: Vec<EventDto>,
    /// 累计写入条数（不受环形缓冲截断影响）。
    pub total_recorded: u64,
    /// 当前缓冲区内的条数。
    pub buffered: usize,
    pub buffer_capacity: usize,
    /// 是否因为缓冲截断而可能缺少更早事件。
    pub history_truncated: bool,
}

/// 按过滤条件查询事件。只读、确定性：同一世界同一过滤条件结果一致。
pub fn query_events(world: &World, filter: &EventFilter) -> EventPage {
    let limit = if filter.limit == 0 { 200 } else { filter.limit };
    let entity = filter
        .entity
        .as_ref()
        .and_then(|text| crate::types::parse_id(text).ok());
    let mut events: Vec<EventDto> = Vec::new();
    let records = world.events().records();
    // 从最旧的未读事件开始扫描：超过 limit 时也必须返回「最旧的一段」，
    // 否则调用方推进游标后会永久漏掉中间事件。
    for record in records.iter() {
        if record.event_id <= filter.since_event_id {
            continue;
        }
        if let Some(from) = filter.tick_from {
            if record.tick < from {
                continue;
            }
        }
        if let Some(to) = filter.tick_to {
            if record.tick > to {
                continue;
            }
        }
        if let Some(cell) = filter.cell {
            if record.cell != Some((cell[0], cell[1])) {
                continue;
            }
        }
        if let Some(e) = entity {
            if !record.entity_refs.contains(&e) {
                continue;
            }
        }
        if let Some(kind) = &filter.kind {
            if record.kind.as_str() != kind {
                continue;
            }
        }
        events.push(to_dto(world, record));
        if events.len() >= limit {
            break;
        }
    }
    let total = world.events().total_recorded();
    let buffered = records.len();
    EventPage {
        events,
        total_recorded: total,
        buffered,
        buffer_capacity: cv_world::event::DEFAULT_MAX_EVENTS,
        history_truncated: total > buffered as u64,
    }
}

fn to_dto(_world: &World, record: &EventRecord) -> EventDto {
    EventDto {
        event_id: record.event_id,
        tick: record.tick,
        kind: record.kind.as_str().to_string(),
        cell: record.cell.map(|(x, y)| [x, y]),
        entities: record.entity_refs.iter().map(|id| id_text(*id)).collect(),
        observed: record
            .observed
            .iter()
            .map(|f| FactDto {
                label: f.label().to_string(),
                value: f.as_text(),
            })
            .collect(),
        associated: record
            .associated
            .iter()
            .map(|f| FactDto {
                label: f.label().to_string(),
                value: f.as_text(),
            })
            .collect(),
        hypotheses: record
            .hypotheses
            .iter()
            .map(|h| HypothesisDto {
                statement: h.statement.clone(),
                required_experiment: h.required_experiment.clone(),
            })
            .collect(),
        // Stage 2 不产生独立播报：只有灭绝/灾害等 P1/P2 事件才算播报。
        broadcast: false,
    }
}

/// 事件标记图层：按格聚合事件数量（点击网格后可再查明细）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventMarker {
    pub cell: [u32; 2],
    pub count: u32,
    pub kinds: Vec<String>,
}

/// 聚合最近 `max_events` 条事件为格级标记。
pub fn event_markers(world: &World, max_events: usize) -> Vec<EventMarker> {
    use std::collections::BTreeMap;
    let mut map: BTreeMap<(u32, u32), (u32, std::collections::BTreeSet<String>)> = BTreeMap::new();
    for record in world.events().records().iter().rev().take(max_events) {
        if let Some((x, y)) = record.cell {
            let entry = map.entry((x, y)).or_default();
            entry.0 += 1;
            entry.1.insert(record.kind.as_str().to_string());
        }
    }
    map.into_iter()
        .map(|((x, y), (count, kinds))| EventMarker {
            cell: [x, y],
            count,
            kinds: kinds.into_iter().collect(),
        })
        .collect()
}

/// 某事件的可读摘要（事件面板折叠态用）。
pub fn summary(dto: &EventDto) -> String {
    let facts: Vec<String> = dto
        .observed
        .iter()
        .map(|f| format!("{}={}", f.label, f.value))
        .collect();
    format!(
        "#{} t{} {} {}",
        dto.event_id,
        dto.tick,
        dto.kind,
        facts.join(" ")
    )
}

/// 供 UI 显示的实体引用（档案/事件联动）。
pub fn entity_refs(world: &World, dto: &EventDto) -> Vec<IdName> {
    dto.entities
        .iter()
        .filter_map(|text| crate::types::parse_id(text).ok())
        .filter_map(|id| crate::individual::id_name(world, id))
        .collect()
}

/// 允许的事件类型（过滤下拉框）。
pub fn event_kinds() -> Vec<&'static str> {
    EventKind::all().iter().map(|k| k.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cv_core::WorldConfig;
    use cv_world::world::WorldBuildOptions;

    fn world(births: bool) -> World {
        let mut w = World::build(
            WorldBuildOptions::new(WorldConfig::new(12345)).with_initial_population(40),
        )
        .unwrap();
        if births {
            w.advance(3000);
        }
        w
    }

    #[test]
    fn filter_by_tick_and_kind_is_stable() {
        let w = world(true);
        let all = query_events(&w, &EventFilter::default());
        assert!(!all.events.is_empty(), "推进后应至少有出生/死亡事件");
        assert!(!all.history_truncated, "3000 Tick 的事件不应超过环容量");

        let kind = all.events[0].kind.clone();
        let filtered = query_events(
            &w,
            &EventFilter {
                kind: Some(kind.clone()),
                ..Default::default()
            },
        );
        assert!(filtered.events.iter().all(|e| e.kind == kind));
        assert_eq!(
            filtered.events.len(),
            all.events.iter().filter(|e| e.kind == kind).count()
        );
    }

    #[test]
    fn since_event_id_is_incremental() {
        let w = world(true);
        let first = query_events(&w, &EventFilter::default());
        let last_id = first.events.last().unwrap().event_id;
        let next = query_events(
            &w,
            &EventFilter {
                since_event_id: last_id,
                ..Default::default()
            },
        );
        assert!(next.events.iter().all(|e| e.event_id > last_id));
    }

    #[test]
    fn limit_returns_oldest_unread_segment() {
        // 新增事件数超过单次 limit 时，必须返回最旧未读的一段，游标推进后不漏读。
        let w = world(true);
        let all = query_events(
            &w,
            &EventFilter {
                limit: 100_000,
                ..Default::default()
            },
        );
        assert!(all.events.len() > 10, "需要足够事件验证增量分段");
        let page_size = 5;
        let mut cursor = 0u64;
        let mut collected = Vec::new();
        loop {
            let page = query_events(
                &w,
                &EventFilter {
                    since_event_id: cursor,
                    limit: page_size,
                    ..Default::default()
                },
            );
            if page.events.is_empty() {
                break;
            }
            cursor = page.events.last().unwrap().event_id;
            collected.extend(page.events.iter().map(|e| e.event_id));
            if page.events.len() < page_size {
                break;
            }
        }
        let expected: Vec<u64> = all.events.iter().map(|e| e.event_id).collect();
        assert_eq!(collected, expected, "分页读取必须完整且有序，不能跳过任何事件");
    }

    #[test]
    fn markers_are_cell_aggregated() {
        let w = world(true);
        let markers = event_markers(&w, 500);
        assert!(!markers.is_empty());
        for m in &markers {
            assert!(m.count >= 1);
            assert!(!m.kinds.is_empty());
        }
    }

    #[test]
    fn event_kinds_are_listed() {
        // Stage 3 扩展为 9 类；Stage 5A 追加繁殖与社会关系播报，共 11 类。
        assert_eq!(event_kinds().len(), 11);
    }
}
