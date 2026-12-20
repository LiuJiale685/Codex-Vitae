//! 族谱 DAG 视图（PED-P1-03 / PED-TEST-010，PRD §5.7.6）。
//!
//! 硬约束：
//! - 亲属关系**只**沿 `ParentChildEdge` 计算；功能群、谱系标签、相近基因型
//!   都不得被解释为亲属（DTO 里带 `relation_source` 说明）。
//! - 有性繁殖形成 DAG，同一祖先可经多条路径到达，节点按最小代数归组。
//! - 必须支持代数上限 + 分页（`offset` / `next_offset`），不得一次拉全图。
//! - 查询是纯只读计算，不修改世界；调用方（runtime）负责实测耗时与阻塞。

use cv_core::OrganismId;
use cv_world::archive::PedigreeQuery;
use cv_world::world::World;
use serde::{Deserialize, Serialize};

use crate::types::IdName;

/// 单个族谱节点。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PedigreeNode {
    pub id: String,
    pub name: String,
    pub alive: bool,
    pub trophic_mode: String,
    pub birth_tick: u64,
    pub death_tick: Option<u64>,
    /// 距根个体的最小代数（根 = 0）。
    pub generation: u32,
}

/// 按代数分组。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationGroup {
    pub generation: u32,
    pub nodes: Vec<PedigreeNode>,
}

/// 一个方向（祖先或后代）的查询结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PedigreeSection {
    pub direction: String,
    pub max_generations: u32,
    pub groups: Vec<GenerationGroup>,
    pub returned: usize,
    /// 是否被节点上限截断。
    pub truncated: bool,
    /// 是否被代数上限截断（还有更深一代存在）。
    pub depth_limited: bool,
    /// 下一页偏移；`None` 表示已到末尾。
    pub next_offset: Option<usize>,
}

/// 族谱查询请求。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PedigreeRequest {
    /// `ancestors` / `descendants` / `both`。
    pub direction: String,
    /// 最大代数；`None` 用配置默认值。
    pub generations: Option<u32>,
    /// 分页偏移（按 (代数, ID) 升序）。
    pub offset: usize,
    /// 祖先方向的分页偏移；`None` 时沿用 `offset`。
    #[serde(default)]
    pub ancestors_offset: Option<usize>,
    /// 后代方向的分页偏移；`None` 时沿用 `offset`。
    #[serde(default)]
    pub descendants_offset: Option<usize>,
    /// 单页最大节点数；`None` 用配置 `pedigree.page_size`。
    pub page_size: Option<usize>,
    pub alive_only: bool,
}

impl Default for PedigreeRequest {
    fn default() -> Self {
        Self {
            direction: "both".to_string(),
            generations: None,
            offset: 0,
            ancestors_offset: None,
            descendants_offset: None,
            page_size: None,
            alive_only: false,
        }
    }
}

/// 族谱视图。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PedigreeView {
    pub focus: IdName,
    pub direct_parents: Vec<IdName>,
    pub direct_children: Vec<IdName>,
    pub direct_children_total: usize,
    pub max_generation: u32,
    pub ancestors: Option<PedigreeSection>,
    pub descendants: Option<PedigreeSection>,
    /// 关系来源与边界说明（防止把同功能群当亲属）。
    pub relation_source: String,
    /// 家族状态（continuing / no_known_alive_descendants / confirmed_extinct / unknown）。
    pub family_status: String,
}

/// 构建族谱视图。
pub fn pedigree_view(
    world: &World,
    id: OrganismId,
    req: &PedigreeRequest,
    default_generations: u32,
    page_size: usize,
    max_nodes: usize,
) -> Option<PedigreeView> {
    let focus = crate::individual::id_name(world, id)?;
    let generations = req.generations.unwrap_or(default_generations).max(1);
    let limit = req.page_size.unwrap_or(page_size).clamp(1, max_nodes.max(1));
    let ancestors_offset = req.ancestors_offset.unwrap_or(req.offset);
    let descendants_offset = req.descendants_offset.unwrap_or(req.offset);
    let query = |offset: usize| PedigreeQuery {
        max_generations: generations,
        max_nodes: limit,
        alive_only: req.alive_only,
        offset,
    };

    let want_ancestors = req.direction == "ancestors" || req.direction == "both";
    let want_descendants = req.direction == "descendants" || req.direction == "both";

    let ancestors = want_ancestors.then(|| {
        let result = world
            .archive()
            .ancestors(id, &query(ancestors_offset), |probe| {
                world.organisms().get(probe).is_some()
            });
        build_section(world, "ancestors", generations, limit, ancestors_offset, &result)
    });
    let descendants = want_descendants.then(|| {
        let result = world
            .archive()
            .descendants(id, &query(descendants_offset), |probe| {
                world.organisms().get(probe).is_some()
            });
        build_section(
            world,
            "descendants",
            generations,
            limit,
            descendants_offset,
            &result,
        )
    });

    let direct_parents: Vec<IdName> = world
        .archive()
        .parents(id)
        .into_iter()
        .filter_map(|p| crate::individual::id_name(world, p))
        .collect();
    let children_all = world.archive().children(id);
    let direct_children: Vec<IdName> = children_all
        .iter()
        .take(32)
        .filter_map(|c| crate::individual::id_name(world, *c))
        .collect();

    let family_status = world
        .archive()
        .family_status(&[id], |probe| world.organisms().get(probe).is_some());

    Some(PedigreeView {
        focus,
        direct_parents,
        direct_children,
        direct_children_total: children_all.len(),
        max_generation: world.archive().max_generation(),
        ancestors,
        descendants,
        relation_source: "ParentChildEdge（parent→child）唯一事实源；\
                          未使用功能群、lineage_id 或基因相似度推断亲属"
            .to_string(),
        family_status: family_status.as_str().to_string(),
    })
}

fn build_section(
    world: &World,
    direction: &str,
    max_generations: u32,
    limit: usize,
    offset: usize,
    result: &cv_world::archive::PedigreeResult,
) -> PedigreeSection {
    let mut groups: Vec<GenerationGroup> = Vec::new();
    for (node_id, depth) in &result.nodes {
        let node = match crate::individual::id_name(world, *node_id) {
            Some(n) => PedigreeNode {
                id: n.id,
                name: n.name,
                alive: n.alive,
                trophic_mode: n.trophic_mode,
                birth_tick: n.birth_tick,
                death_tick: n.death_tick,
                generation: *depth,
            },
            None => continue,
        };
        match groups.last_mut() {
            Some(group) if group.generation == *depth => group.nodes.push(node),
            _ => groups.push(GenerationGroup {
                generation: *depth,
                nodes: vec![node],
            }),
        }
    }
    let returned = result.nodes.len();
    PedigreeSection {
        direction: direction.to_string(),
        max_generations,
        groups,
        returned,
        truncated: result.truncated,
        depth_limited: result.depth_limited,
        next_offset: if result.truncated {
            Some(offset + limit)
        } else {
            None
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cv_core::WorldConfig;
    use cv_world::world::WorldBuildOptions;

    fn grown_world(ticks: u64) -> World {
        let mut w = World::build(
            WorldBuildOptions::new(WorldConfig::new(20261216)).with_initial_population(120),
        )
        .unwrap();
        w.advance(ticks);
        w
    }

    /// 找一个有后代的存活个体。
    fn find_parent(world: &World) -> OrganismId {
        for o in world.organisms().iter() {
            if !world.archive().children(o.id).is_empty() {
                return o.id;
            }
        }
        panic!("推进后应存在有后代的个体");
    }

    #[test]
    fn descendants_only_follow_parent_child_edges() {
        let world = grown_world(6000);
        let parent = find_parent(&world);
        let view = pedigree_view(&world, parent, &PedigreeRequest::default(), 3, 64, 256).unwrap();
        let section = view.descendants.unwrap();
        assert!(!section.groups.is_empty());
        // 每个后代都必须能在权威边表里找到路径（直接子代集合是子集）。
        let direct = world.archive().children(parent);
        for group in &section.groups {
            if group.generation == 1 {
                for node in &group.nodes {
                    let id = crate::types::parse_id(&node.id).unwrap();
                    assert!(direct.contains(&id), "第 1 代必须是直接子代");
                }
            }
        }
        assert!(view.relation_source.contains("ParentChildEdge"));
    }

    #[test]
    fn paging_returns_next_offset_and_is_stable() {
        let world = grown_world(8000);
        let parent = find_parent(&world);
        let first = pedigree_view(
            &world,
            parent,
            &PedigreeRequest {
                direction: "descendants".to_string(),
                page_size: Some(2),
                ..Default::default()
            },
            6,
            2,
            256,
        )
        .unwrap()
        .descendants
        .unwrap();
        assert!(first.returned <= 2);
        assert_eq!(first.next_offset, Some(2));
        let second = pedigree_view(
            &world,
            parent,
            &PedigreeRequest {
                direction: "descendants".to_string(),
                page_size: Some(2),
                offset: 2,
                ..Default::default()
            },
            6,
            2,
            256,
        )
        .unwrap()
        .descendants
        .unwrap();
        // 两页不重叠。
        let a: Vec<String> = first
            .groups
            .iter()
            .flat_map(|g| g.nodes.iter().map(|n| n.id.clone()))
            .collect();
        let b: Vec<String> = second
            .groups
            .iter()
            .flat_map(|g| g.nodes.iter().map(|n| n.id.clone()))
            .collect();
        assert!(a.iter().all(|id| !b.contains(id)));
    }

    #[test]
    fn per_direction_offsets_are_independent() {
        // 双向查询时，后代的分页偏移不能把祖先也推进一页。
        let world = grown_world(8000);
        let parent = find_parent(&world);
        let second = pedigree_view(
            &world,
            parent,
            &PedigreeRequest {
                direction: "both".to_string(),
                page_size: Some(2),
                ancestors_offset: Some(0),
                descendants_offset: Some(2),
                ..Default::default()
            },
            6,
            2,
            256,
        )
        .unwrap();
        let descendants = second.descendants.unwrap();
        let expected = pedigree_view(
            &world,
            parent,
            &PedigreeRequest {
                direction: "descendants".to_string(),
                page_size: Some(2),
                offset: 2,
                ..Default::default()
            },
            6,
            2,
            256,
        )
        .unwrap()
        .descendants
        .unwrap();
        let actual_ids: Vec<String> = descendants
            .groups
            .iter()
            .flat_map(|g| g.nodes.iter().map(|n| n.id.clone()))
            .collect();
        let expected_ids: Vec<String> = expected
            .groups
            .iter()
            .flat_map(|g| g.nodes.iter().map(|n| n.id.clone()))
            .collect();
        assert_eq!(actual_ids, expected_ids);
        // 祖先方向仍从 offset 0 开始（不受后代 offset 影响）。
        let ancestors_expected = pedigree_view(
            &world,
            parent,
            &PedigreeRequest {
                direction: "ancestors".to_string(),
                page_size: Some(2),
                ..Default::default()
            },
            6,
            2,
            256,
        )
        .unwrap()
        .ancestors
        .unwrap();
        let ancestor_ids: Vec<String> = second
            .ancestors
            .unwrap()
            .groups
            .iter()
            .flat_map(|g| g.nodes.iter().map(|n| n.id.clone()))
            .collect();
        let ancestor_expected_ids: Vec<String> = ancestors_expected
            .groups
            .iter()
            .flat_map(|g| g.nodes.iter().map(|n| n.id.clone()))
            .collect();
        assert_eq!(ancestor_ids, ancestor_expected_ids);
    }

    #[test]
    fn generation_limit_is_reported() {
        let world = grown_world(12000);
        let parent = find_parent(&world);
        let view = pedigree_view(
            &world,
            parent,
            &PedigreeRequest {
                direction: "descendants".to_string(),
                generations: Some(1),
                ..Default::default()
            },
            1,
            64,
            256,
        )
        .unwrap();
        let section = view.descendants.unwrap();
        assert!(section.groups.iter().all(|g| g.generation <= 1));
        if section.depth_limited {
            assert!(section.groups.iter().all(|g| g.generation <= 1));
        }
    }
}
