//! 社会阶段（Stage 5A）：照料结算、纽带生命周期、聚集采样、繁殖事件、
//! 死亡终止与窗口统计。
//!
//! 设计约束（ADR-0033/0034）：
//! - 关系变更全部走「收集候选 → 固定排序 → 单线程提交」，不在遍历中直接改共享状态；
//! - 所有集合按 `BTreeMap`/`BTreeSet` 稳定遍历，不使用 `HashMap` 迭代顺序；
//! - 低频窗口 + 按 `id % interval` 交错采样，禁止每 Tick 全量扫描关系/事件历史；
//! - 只有照料成本会改变能量流（内部转移 + 耗散），其余社会关系不产生资源。

use std::collections::{BTreeMap, BTreeSet};

use cv_core::OrganismId;

use crate::archive::Archive;
use crate::behavior::Intent;
use crate::env::EnvironmentField;
use crate::event::{EventKind, EventLog, Fact};
use crate::ledger::Ledger;
use crate::life::{Organism, Population};
use crate::reproduction::BirthRecord;
use crate::spatial::SpatialHash;

use super::*;

/// 单 Tick 社会阶段统计（只用于报告/证据，不进入世界哈希）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SocialTickStats {
    pub candidates: u64,
    pub courtships: u64,
    pub bonds_formed: u64,
    pub bonds_dissolved: u64,
    pub bonds_ended_by_death: u64,
    pub care_started: u64,
    pub care_ended: u64,
    pub care_settled: u64,
    pub units_created: u64,
    pub units_dissolved: u64,
    pub memberships_joined: u64,
    pub memberships_left: u64,
    pub aggregations: u64,
    pub promotions: u64,
    pub reproduction_events: u64,
}

/// 个体只读快照：把需要的字段复制出来，避免长借 `Population` 与后续可变写入冲突。
#[derive(Debug, Clone, Copy)]
struct Snap {
    x: f64,
    y: f64,
    age_ticks: u64,
    maturity_ticks: u64,
    health: f64,
    energy_reserve: f64,
    social: SocialTraitProfile,
    intent: Intent,
}

impl Snap {
    fn of(o: &Organism) -> Self {
        Self {
            x: o.x,
            y: o.y,
            age_ticks: o.age_ticks,
            maturity_ticks: o.maturity_ticks,
            health: o.health,
            energy_reserve: o.energy_reserve,
            social: o.social,
            intent: o.behavior.intent,
        }
    }

    fn expressed(&self) -> ExpressedTraits {
        self.social
            .expressed(self.age_ticks, self.maturity_ticks, self.health)
    }

    fn mature(&self) -> bool {
        self.age_ticks >= self.maturity_ticks
    }
}

/// 社会阶段上下文。
pub struct SocialPhase<'a> {
    pub params: &'a SocialParams,
    pub state: &'a mut SocialState,
    pub population: &'a mut Population,
    pub spatial: &'a SpatialHash,
    pub environment: &'a EnvironmentField,
    pub archive: &'a Archive,
    pub events: &'a mut EventLog,
    pub ledger: &'a mut Ledger,
    pub tick: u64,
    pub ticks_per_day: u64,
    pub reserve_cap_fraction: f64,
}

impl<'a> SocialPhase<'a> {
    fn snap(&self, id: OrganismId) -> Option<Snap> {
        self.population
            .get(id)
            .filter(|o| o.is_alive())
            .map(Snap::of)
    }

    /// 照料成本每 Tick 结算（唯一改变能量流的社会行为）。
    pub fn settle_care(&mut self, stats: &mut SocialTickStats) {
        let params = self.params;
        // 只遍历活跃照料关系（索引维护），不扫描历史。
        let care_ids: Vec<u64> = self.state.active_care_index.iter().copied().collect();
        for care_id in care_ids {
            let Some(care) = self.state.cares.get(&care_id).cloned() else {
                continue;
            };
            let caregiver_id = care.caregiver_id;
            let recipient_id = care.recipient_id;
            let Some(caregiver) = self.snap(caregiver_id) else {
                end_care(self.state, care_id, self.tick, CareEndReason::CaregiverDeath, self.events);
                stats.care_ended += 1;
                continue;
            };
            let Some(recipient) = self.snap(recipient_id) else {
                end_care(self.state, care_id, self.tick, CareEndReason::RecipientDeath, self.events);
                stats.care_ended += 1;
                continue;
            };
            if recipient.age_ticks >= recipient.maturity_ticks {
                end_care(self.state, care_id, self.tick, CareEndReason::RecipientMatured, self.events);
                stats.care_ended += 1;
                continue;
            }
            let distance = (caregiver.x - recipient.x).hypot(caregiver.y - recipient.y);
            if distance > params.aggregation_radius_sbl {
                end_care(self.state, care_id, self.tick, CareEndReason::DistanceExceeded, self.events);
                stats.care_ended += 1;
                continue;
            }
            let expression = caregiver.expressed();
            let budget = params.care_energy_cost_per_tick * (0.5 + expression.parental_investment);
            let available = (caregiver.energy_reserve - params.care_energy_floor).max(0.0);
            let paid = budget.min(available);
            if paid <= 0.0 {
                end_care(self.state, care_id, self.tick, CareEndReason::EnergyExhausted, self.events);
                stats.care_ended += 1;
                continue;
            }
            let transferred = paid * params.care_transfer_efficiency;
            let care_time = params.care_time_cost_ticks;
            if let Some(c) = self.population.get_mut(caregiver_id) {
                c.energy_reserve = (c.energy_reserve - paid).max(0.0);
                if care_time > 0 {
                    let until = self.tick.saturating_add(care_time);
                    if c.behavior.cooldown_until_tick < until {
                        c.behavior.cooldown_until_tick = until;
                    }
                }
            }
            let overflow = match self.population.get_mut(recipient_id) {
                Some(r) => r.add_energy_reserve(transferred, self.reserve_cap_fraction),
                None => 0.0,
            };
            let dissipated = (paid - transferred + overflow).max(0.0);
            if dissipated > 0.0 {
                self.ledger.energy.record_dissipation(dissipated);
            }
            if let Some(c) = self.state.cares.get_mut(&care_id) {
                c.cost_summary.energy_transferred += transferred;
                c.cost_summary.energy_dissipated += dissipated;
                c.cost_summary.ticks += 1;
                c.cost_summary.time_ticks += care_time;
                c.cost_summary.food_opportunity_lost_ticks += care_time;
                c.cost_summary.risk_supported = false;
            }
            self.state.window.care_ticks += 1;
            self.state.window.care_time_ticks += care_time;
            self.state.window.care_food_opportunity_lost_ticks += care_time;
            self.state.window.care_energy_transferred += transferred;
            self.state.window.care_energy_dissipated += dissipated;
            stats.care_settled += 1;
        }
    }

    /// 纽带维持/弱化/解除（低频窗口；状态变化才写事件）。
    pub fn maintain_bonds(&mut self, stats: &mut SocialTickStats) {
        let params = self.params;
        if self.tick % params.bond_eval_interval_ticks != 0 {
            return;
        }
        let bond_ids: Vec<u64> = {
            let mut ids: BTreeSet<u64> = BTreeSet::new();
            for set in self.state.active_bond_index.values() {
                ids.extend(set.iter().copied());
            }
            ids.into_iter().collect()
        };
        for bond_id in bond_ids {
            let Some(bond) = self.state.bonds.get(&bond_id).cloned() else {
                continue;
            };
            let a = bond.member_a_id;
            let b = bond.member_b_id;
            let snap_a = self.snap(a);
            let snap_b = self.snap(b);
            let distance = match (&snap_a, &snap_b) {
                (Some(x), Some(y)) => Some((x.x - y.x).hypot(x.y - y.y)),
                _ => None,
            };
            match bond.state {
                PairBondState::Courting => match distance {
                    Some(d) if d <= params.partner_search_radius_sbl => {
                        if let Some(record) = self.state.bonds.get_mut(&bond_id) {
                            record.state = PairBondState::Bonded;
                            record.bonded_tick = Some(self.tick);
                            record.strength = record.strength.max(0.6);
                        }
                        self.state.window.bonds_formed += 1;
                        stats.bonds_formed += 1;
                        push_transition(
                            self.events,
                            self.tick,
                            a,
                            "bond_formed",
                            &format!("bond={bond_id}"),
                        );
                    }
                    _ => {
                        dissolve_bond(
                            self.state,
                            bond_id,
                            self.tick,
                            BondEndReason::DistanceExceeded,
                            self.events,
                        );
                        self.state.window.bonds_dissolved += 1;
                        stats.bonds_dissolved += 1;
                    }
                },
                PairBondState::Bonded | PairBondState::Weakened => {
                    let (Some(snap_a), Some(snap_b)) = (&snap_a, &snap_b) else {
                        dissolve_bond(
                            self.state,
                            bond_id,
                            self.tick,
                            BondEndReason::PartnerDeath,
                            self.events,
                        );
                        self.state.window.bonds_dissolved += 1;
                        self.state.window.bonds_ended_by_death += 1;
                        stats.bonds_ended_by_death += 1;
                        continue;
                    };
                    if bond.expires_at_tick.map(|t| t <= self.tick).unwrap_or(false) {
                        dissolve_bond(
                            self.state,
                            bond_id,
                            self.tick,
                            BondEndReason::TypeExpired,
                            self.events,
                        );
                        self.state.window.bonds_dissolved += 1;
                        stats.bonds_dissolved += 1;
                        continue;
                    }
                    let maintenance = 0.5
                        * (snap_a.expressed().bond_maintenance_tendency
                            + snap_b.expressed().bond_maintenance_tendency);
                    let too_far = distance
                        .map(|d| d > params.partner_search_radius_sbl)
                        .unwrap_or(true);
                    let mut strength = bond.strength;
                    if too_far {
                        strength -= params.bond_distance_decay_per_window;
                    } else {
                        strength += params.bond_strength_gain_per_window * (0.5 + maintenance);
                    }
                    strength = strength.clamp(0.0, 1.0);
                    let duration = self.tick.saturating_sub(bond.start_tick);
                    let mut next_state = bond.state;
                    let mut end_reason = None;
                    if strength < params.bond_dissolve_threshold
                        && duration >= params.bond_min_duration_ticks
                    {
                        end_reason = Some(BondEndReason::StrengthBelowThreshold);
                    } else if strength < params.bond_weaken_threshold {
                        next_state = PairBondState::Weakened;
                    } else if strength >= params.bond_recover_threshold {
                        next_state = PairBondState::Bonded;
                    }
                    if let Some(reason) = end_reason {
                        dissolve_bond(self.state, bond_id, self.tick, reason, self.events);
                        self.state.window.bonds_dissolved += 1;
                        stats.bonds_dissolved += 1;
                    } else if let Some(record) = self.state.bonds.get_mut(&bond_id) {
                        record.strength = strength;
                        record.state = next_state;
                    }
                }
                PairBondState::Dissolved => {}
            }
        }
    }

    /// 纽带形成/求偶（按 `relationship_eval_interval_ticks` 交错采样）。
    pub fn form_bonds(&mut self, stats: &mut SocialTickStats) {
        let params = self.params;
        let interval = params.relationship_eval_interval_ticks.max(1);
        let slot = self.tick % interval;
        let ids: Vec<OrganismId> = self
            .population
            .iter()
            .filter(|o| {
                o.is_alive()
                    && o.age_ticks >= o.maturity_ticks
                    && o.id.raw() % interval == slot
            })
            .map(|o| o.id)
            .collect();
        let mut candidates: Vec<(f64, u64, u64)> = Vec::new();
        self.state.window.samples += ids.len() as u64;
        for id in &ids {
            self.state.window.sampled_ids.insert(id.raw());
        }
        for id in ids {
            let Some(organism) = self.snap(id) else {
                continue;
            };
            if self.state.bond_cooldown.get(&id.raw()).copied().unwrap_or(0) > self.tick {
                continue;
            }
            let expression = organism.expressed();
            if expression.pair_bond_tendency < params.bond_formation_threshold {
                continue;
            }
            // 一次收集当前活跃伴侣，避免对每个邻居重复分配。
            let active_partners: BTreeSet<u64> = self
                .state
                .active_bonds_of(id)
                .iter()
                .filter_map(|bond| bond.partner_of(id))
                .map(|p| p.raw())
                .collect();
            if active_partners.len() as u8 >= max_concurrent_bonds(params, &organism) {
                continue;
            }
            let nearby = self.spatial.query_radius(
                organism.x,
                organism.y,
                params.partner_search_radius_sbl,
            );
            let mut best: Option<(f64, OrganismId)> = None;
            for entry in nearby {
                if entry.id == id {
                    continue;
                }
                let Some(other) = self.snap(entry.id) else {
                    continue;
                };
                if !other.mature() {
                    continue;
                }
                let other_expression = other.expressed();
                if other_expression.pair_bond_tendency < params.bond_formation_threshold {
                    continue;
                }
                if self
                    .state
                    .bond_cooldown
                    .get(&entry.id.raw())
                    .copied()
                    .unwrap_or(0)
                    > self.tick
                {
                    continue;
                }
                if self
                    .state
                    .active_bond_ids_of(entry.id)
                    .map(|ids| ids.len())
                    .unwrap_or(0) as u8
                    >= max_concurrent_bonds(params, &other)
                {
                    continue;
                }
                if active_partners.contains(&entry.id.raw()) {
                    continue;
                }
                // 择偶门槛：选择性越高，要求对方健康越好（原型线性门槛，待校准）。
                let required_health = 0.4 + 0.3 * (1.0 - expression.mate_selectivity.min(1.0));
                if other.health < required_health {
                    continue;
                }
                let distance = (organism.x - other.x).hypot(organism.y - other.y);
                let score = 0.5
                    * (expression.pair_bond_tendency + other_expression.pair_bond_tendency)
                    * (1.0 - 0.2 * (distance / params.partner_search_radius_sbl).min(1.0));
                match best {
                    Some((best_score, best_id))
                        if best_score > score
                            || (best_score == score && best_id.raw() < entry.id.raw()) => {}
                    _ => best = Some((score, entry.id)),
                }
            }
            if let Some((score, partner)) = best {
                let (a, b) = if id.raw() < partner.raw() {
                    (id, partner)
                } else {
                    (partner, id)
                };
                candidates.push((score, a.raw(), b.raw()));
            }
        }
        stats.candidates += candidates.len() as u64;
        self.state.window.candidates_evaluated += candidates.len() as u64;
        candidates.sort_by(|x, y| {
            y.0.partial_cmp(&x.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(x.1.cmp(&y.1))
                .then(x.2.cmp(&y.2))
        });
        let mut committed: BTreeSet<(u64, u64)> = BTreeSet::new();
        for (_, a_raw, b_raw) in candidates {
            if !committed.insert((a_raw, b_raw)) {
                continue;
            }
            let a = OrganismId::from_raw(a_raw);
            let b = OrganismId::from_raw(b_raw);
            let (Some(snap_a), Some(snap_b)) = (self.snap(a), self.snap(b)) else {
                continue;
            };
            if !snap_a.mature() || !snap_b.mature() {
                continue;
            }
            if self
                .state
                .active_bonds_of(a)
                .iter()
                .any(|bond| bond.involves(b))
            {
                continue;
            }
            // 提交前重新校验容量：同一评估窗口内两个候选不得突破个体并发上限。
            if self.state.active_bonds_of(a).len() as u8 >= max_concurrent_bonds(params, &snap_a)
                || self.state.active_bonds_of(b).len() as u8
                    >= max_concurrent_bonds(params, &snap_b)
            {
                continue;
            }
            let exclusivity = 0.5
                * (snap_a.expressed().mate_exclusivity + snap_b.expressed().mate_exclusivity);
            let capacity =
                max_concurrent_bonds(params, &snap_a).min(max_concurrent_bonds(params, &snap_b));
            let (bond_type, expires_at_tick) = if exclusivity >= 0.7 {
                (PairBondType::LongTerm, None)
            } else if params.seasonal_bond_days > 0 && exclusivity >= 0.35 {
                (
                    PairBondType::Seasonal,
                    Some(
                        self.tick
                            .saturating_add(params.seasonal_bond_days as u64 * self.ticks_per_day.max(1)),
                    ),
                )
            } else {
                (PairBondType::ShortTerm, None)
            };
            let bond_id = self.state.ids.allocate_bond();
            self.state.bonds.insert(
                bond_id,
                PairBond {
                    bond_id,
                    member_a_id: a,
                    member_b_id: b,
                    bond_type,
                    state: PairBondState::Courting,
                    start_tick: self.tick,
                    bonded_tick: None,
                    end_tick: None,
                    strength: 0.5,
                    exclusivity_summary: ExclusivitySummary {
                        social_exclusive: exclusivity >= 0.7,
                        max_concurrent_bonds: capacity,
                        genetic_exclusivity_modeled: false,
                    },
                    end_reason: None,
                    season_index: None,
                    expires_at_tick,
                },
            );
            self.state.bond_index.entry(a_raw).or_default().insert(bond_id);
            self.state.bond_index.entry(b_raw).or_default().insert(bond_id);
            self.state
                .active_bond_index
                .entry(a_raw)
                .or_default()
                .insert(bond_id);
            self.state
                .active_bond_index
                .entry(b_raw)
                .or_default()
                .insert(bond_id);
            self.state.window.courtships_started += 1;
            stats.courtships += 1;
            push_transition(
                self.events,
                self.tick,
                a,
                "courtship_started",
                &format!("bond={bond_id};type={}", bond_type.as_str()),
            );
        }
    }

    /// 照料关系形成（亲代或非亲代；成本在 `settle_care` 里逐 Tick 结算）。
    pub fn form_care(&mut self, stats: &mut SocialTickStats) {
        let params = self.params;
        let interval = params.relationship_eval_interval_ticks.max(1);
        let slot = self.tick % interval;
        let ids: Vec<OrganismId> = self
            .population
            .iter()
            .filter(|o| {
                o.is_alive()
                    && o.age_ticks >= o.maturity_ticks
                    && o.id.raw() % interval == slot
            })
            .map(|o| o.id)
            .collect();
        if ids.is_empty() {
            return;
        }
        // 预取活跃照料集合，避免在每个候选上扫描历史。
        let mut active_caregivers: BTreeSet<u64> = BTreeSet::new();
        let mut active_recipients: BTreeSet<u64> = BTreeSet::new();
        for care_id in &self.state.active_care_index {
            if let Some(care) = self.state.cares.get(care_id) {
                active_caregivers.insert(care.caregiver_id.raw());
                active_recipients.insert(care.recipient_id.raw());
            }
        }
        for id in ids {
            if active_caregivers.contains(&id.raw()) {
                continue;
            }
            let Some(caregiver) = self.snap(id) else {
                continue;
            };
            let expression = caregiver.expressed();
            let nearby =
                self.spatial
                    .query_radius(caregiver.x, caregiver.y, params.aggregation_radius_sbl);
            let juvenile_limit = ((caregiver.maturity_ticks as f64
                * params.care_max_recipient_age_fraction)
                .max(1.0)) as u64;
            let mut best: Option<(f64, OrganismId, bool)> = None;
            for entry in nearby {
                if entry.id == id {
                    continue;
                }
                let Some(recipient) = self.snap(entry.id) else {
                    continue;
                };
                if recipient.age_ticks >= juvenile_limit.min(recipient.maturity_ticks) {
                    continue;
                }
                if active_recipients.contains(&entry.id.raw()) {
                    continue;
                }
                let is_parent = self.archive.parents(entry.id).contains(&id);
                let accepted = if is_parent {
                    expression.parental_investment >= params.parental_care_threshold
                } else {
                    let affinity = expression.kin_preference.max(expression.group_affinity);
                    affinity >= params.alloparental_care_threshold
                        && in_same_unit(self.state, id, entry.id)
                };
                if !accepted {
                    continue;
                }
                let distance = (caregiver.x - recipient.x).hypot(caregiver.y - recipient.y);
                let score = (1.0 - distance / params.aggregation_radius_sbl).max(0.0)
                    + if is_parent { 0.5 } else { 0.0 };
                match best {
                    Some((best_score, _, _)) if best_score >= score => {}
                    _ => best = Some((score, entry.id, is_parent)),
                }
            }
            if let Some((_, recipient_id, is_parent)) = best {
                let care_id = self.state.ids.allocate_care();
                let care_type = if is_parent {
                    CareType::ParentalFeeding
                } else {
                    CareType::AlloparentalFeeding
                };
                self.state.cares.insert(
                    care_id,
                    CareRelationship {
                        care_id,
                        caregiver_id: id,
                        recipient_id,
                        care_type,
                        start_tick: self.tick,
                        end_tick: None,
                        end_reason: None,
                        cost_summary: CareCostSummary {
                            risk_supported: false,
                            ..CareCostSummary::default()
                        },
                    },
                );
                self.state
                    .care_index
                    .entry(id.raw())
                    .or_default()
                    .insert(care_id);
                self.state
                    .care_index
                    .entry(recipient_id.raw())
                    .or_default()
                    .insert(care_id);
                self.state.active_care_index.insert(care_id);
                active_caregivers.insert(id.raw());
                active_recipients.insert(recipient_id.raw());
                self.state.window.care_started += 1;
                stats.care_started += 1;
                push_transition(
                    self.events,
                    self.tick,
                    id,
                    "care_started",
                    &format!("care={care_id};type={}", care_type.as_str()),
                );
            }
        }
    }

    /// 聚集采样与家域窗口（单次靠近只算 Aggregation，不建立家庭）。
    pub fn sample_aggregations(&mut self, stats: &mut SocialTickStats) {
        let params = self.params;
        let interval = params.aggregation_eval_interval_ticks.max(1);
        let slot = self.tick % interval;
        let ids: Vec<OrganismId> = self
            .population
            .iter()
            .filter(|o| o.is_alive() && o.id.raw() % interval == slot)
            .map(|o| o.id)
            .collect();
        for id in ids {
            let Some(organism) = self.snap(id) else {
                continue;
            };
            let cell = self.environment.cell_of_world(organism.x, organism.y);
            let tick = self.tick;
            let range = self
                .state
                .home_ranges
                .entry(id.raw())
                .or_insert_with(|| HomeRangeWindow::new(id, tick));
            if tick.saturating_sub(range.window_start) >= params.co_residence_window_ticks {
                range.reset(tick);
            }
            if let Some(cell) = cell {
                range.record(cell as u32, params.home_range_max_cells as usize);
            }
            let nearby =
                self.spatial
                    .query_radius(organism.x, organism.y, params.aggregation_radius_sbl);
            let mut members: Vec<OrganismId> = nearby
                .iter()
                .map(|e| e.id)
                .filter(|member| self.snap(*member).is_some())
                .collect();
            members.sort_by_key(|m| m.raw());
            members.dedup();
            if members.len() < params.aggregation_min_members as usize {
                continue;
            }
            if members.first().copied() != Some(id) {
                continue; // 每个聚集只由最小 ID 成员记录一次，避免重复
            }
            let aggregation_id = self.state.ids.allocate_aggregation();
            let kind = match organism.intent {
                Intent::Rest => AggregationKind::Resting,
                Intent::Flee => AggregationKind::Transit,
                _ => AggregationKind::Foraging,
            };
            self.state.aggregations.insert(
                aggregation_id,
                Aggregation {
                    aggregation_id,
                    members: members.clone(),
                    start_tick: tick,
                    end_tick: None,
                    kind,
                    cell: cell.unwrap_or(0) as u32,
                    sample_size: members.len() as u64,
                },
            );
            self.state.window.aggregations_observed += 1;
            stats.aggregations += 1;
        }
        // 只保留共居证据窗口内的聚集，并按条数上限修剪（防止无界增长）。
        let keep_from = self.tick.saturating_sub(
            params
                .co_residence_window_ticks
                .saturating_mul(params.co_residence_min_windows as u64),
        );
        self.state.prune_aggregations(keep_from);
    }

    /// 死亡终止：纽带/照料/成员关系必须写终止原因并保留历史。
    pub fn terminate_deaths(&mut self, deaths: &[OrganismId], stats: &mut SocialTickStats) {
        let dead: BTreeSet<u64> = deaths.iter().map(|d| d.raw()).collect();
        for id in deaths {
            let bond_ids: Vec<u64> = self
                .state
                .bond_index
                .get(&id.raw())
                .map(|ids| ids.iter().copied().collect())
                .unwrap_or_default();
            for bond_id in bond_ids {
                let active = self
                    .state
                    .bonds
                    .get(&bond_id)
                    .map(|b| b.state.is_active())
                    .unwrap_or(false);
                if active {
                    dissolve_bond(
                        self.state,
                        bond_id,
                        self.tick,
                        BondEndReason::PartnerDeath,
                        self.events,
                    );
                    self.state.window.bonds_dissolved += 1;
                    self.state.window.bonds_ended_by_death += 1;
                    stats.bonds_ended_by_death += 1;
                }
            }
            let care_ids: Vec<u64> = self
                .state
                .care_index
                .get(&id.raw())
                .map(|ids| ids.iter().copied().collect())
                .unwrap_or_default();
            for care_id in care_ids {
                let reason = self.state.cares.get(&care_id).and_then(|c| {
                    if !c.is_active() {
                        None
                    } else if c.caregiver_id == *id {
                        Some(CareEndReason::CaregiverDeath)
                    } else {
                        Some(CareEndReason::RecipientDeath)
                    }
                });
                if let Some(reason) = reason {
                    end_care(self.state, care_id, self.tick, reason, self.events);
                    self.state.window.care_ended += 1;
                    stats.care_ended += 1;
                }
            }
            let membership_ids: Vec<u64> = self
                .state
                .membership_index
                .get(&id.raw())
                .map(|ids| ids.iter().copied().collect())
                .unwrap_or_default();
            for membership_id in membership_ids {
                let active = self
                    .state
                    .memberships
                    .get(&membership_id)
                    .map(|m| m.is_active())
                    .unwrap_or(false);
                if active {
                    end_membership(
                        self.state,
                        membership_id,
                        self.tick,
                        LeaveReason::MemberDeath,
                        self.events,
                    );
                    self.state.window.memberships_left += 1;
                    stats.memberships_left += 1;
                }
            }
            // 家域窗口随个体移除，避免无界增长。
            self.state.home_ranges.remove(&id.raw());
        }
        // 一次遍历关闭包含任一死亡个体的开放聚集（避免按死亡数重复扫描）。
        for aggregation in self.state.aggregations.values_mut() {
            if aggregation.end_tick.is_none()
                && aggregation
                    .members
                    .iter()
                    .any(|m| dead.contains(&m.raw()))
            {
                aggregation.end_tick = Some(self.tick);
            }
        }
    }

    /// 窗口提交：共居晋升、成员离群、单元解散、窗口轮换。
    pub fn close_window(&mut self, stats: &mut SocialTickStats) {
        let params = self.params;
        if self.tick < self.state.window.end_tick {
            return;
        }
        let span = params
            .co_residence_window_ticks
            .saturating_mul(params.co_residence_min_windows as u64);
        // 稳定共居：仅在证据跨度达到最短持续时长时才允许晋升。
        if span >= params.co_residence_min_ticks {
            self.promote_co_residence(stats);
        }
        self.maintain_memberships(stats);
        // 清理过期冷却项（有界）。
        let now = self.tick;
        self.state.bond_cooldown.retain(|_, until| *until > now);

        let live_count = self.population.alive_count() as u64;
        let mut finished =
            std::mem::replace(&mut self.state.window, SocialWindow::new(self.tick, params));
        finished.finish(params, self.state, live_count);
        self.state.last_window = Some(finished);
        self.state.last_eval_tick = self.tick;
    }

    fn promote_co_residence(&mut self, stats: &mut SocialTickStats) {
        let params = self.params;
        let span = params
            .co_residence_window_ticks
            .saturating_mul(params.co_residence_min_windows as u64);
        let keep_from = self.tick.saturating_sub(span);
        let mut counts: BTreeMap<(u64, u64), u32> = BTreeMap::new();
        for aggregation in self.state.aggregations.values() {
            if aggregation.start_tick < keep_from {
                continue;
            }
            let members = &aggregation.members;
            for i in 0..members.len() {
                for j in (i + 1)..members.len() {
                    let key = (members[i].raw(), members[j].raw());
                    *counts.entry(key).or_insert(0) += 1;
                }
            }
        }
        let candidates: Vec<(u64, u64)> = counts
            .into_iter()
            .filter(|(_, count)| *count >= params.co_residence_min_windows)
            .map(|(pair, _)| pair)
            .collect();
        for (a_raw, b_raw) in candidates {
            let a = OrganismId::from_raw(a_raw);
            let b = OrganismId::from_raw(b_raw);
            let (Some(snap_a), Some(snap_b)) = (self.snap(a), self.snap(b)) else {
                continue;
            };
            if !snap_a.mature() || !snap_b.mature() {
                continue;
            }
            if !self.state.active_memberships_of(a).is_empty()
                || !self.state.active_memberships_of(b).is_empty()
            {
                continue;
            }
            let overlap = match (
                self.state.home_ranges.get(&a_raw),
                self.state.home_ranges.get(&b_raw),
            ) {
                (Some(x), Some(y)) => x.overlap_ratio(y),
                _ => 0.0,
            };
            if overlap < params.home_range_overlap_threshold {
                continue;
            }
            let unit_type = unit_type_for(self.archive, &snap_a, &snap_b, a, b);
            let unit_id = self.state.ids.allocate_unit();
            self.state.units.insert(
                unit_id,
                SocialUnit {
                    social_unit_id: unit_id,
                    unit_type,
                    created_tick: self.tick,
                    dissolved_tick: None,
                    home_range_ref: None,
                    state: SocialUnitState::Active,
                    founder_ids: vec![a, b],
                },
            );
            self.state.window.units_created += 1;
            stats.units_created += 1;
            push_transition(
                self.events,
                self.tick,
                a,
                "unit_created",
                &format!("unit={unit_id};type={}", unit_type.as_str()),
            );
            for (member, partner) in [(a, b), (b, a)] {
                let membership_id = self.state.ids.allocate_membership();
                let join_reason = if self
                    .state
                    .active_bonds_of(member)
                    .iter()
                    .any(|bond| bond.involves(partner))
                {
                    JoinReason::MateOfMember
                } else {
                    JoinReason::CoResidence
                };
                self.state.memberships.insert(
                    membership_id,
                    SocialMembership {
                        membership_id,
                        social_unit_id: unit_id,
                        organism_id: member,
                        valid_from_tick: self.tick,
                        valid_to_tick: None,
                        join_reason,
                        leave_reason: None,
                    },
                );
                self.state
                    .membership_index
                    .entry(member.raw())
                    .or_default()
                    .insert(membership_id);
                self.state.window.memberships_joined += 1;
                stats.memberships_joined += 1;
            }
            self.state.window.residence_promotions += 1;
            stats.promotions += 1;
        }
    }

    fn maintain_memberships(&mut self, stats: &mut SocialTickStats) {
        let params = self.params;
        let membership_ids: Vec<u64> = self
            .state
            .memberships
            .values()
            .filter(|m| m.is_active())
            .map(|m| m.membership_id)
            .collect();
        for membership_id in membership_ids {
            let Some(membership) = self.state.memberships.get(&membership_id).cloned() else {
                continue;
            };
            let Some(organism) = self.snap(membership.organism_id) else {
                end_membership(
                    self.state,
                    membership_id,
                    self.tick,
                    LeaveReason::MemberDeath,
                    self.events,
                );
                self.state.window.memberships_left += 1;
                stats.memberships_left += 1;
                continue;
            };
            let duration = self.tick.saturating_sub(membership.valid_from_tick);
            let expression = organism.expressed();
            if organism.mature()
                && expression.dispersal_tendency >= 0.6
                && duration >= params.co_residence_min_ticks
            {
                end_membership(
                    self.state,
                    membership_id,
                    self.tick,
                    LeaveReason::Dispersal,
                    self.events,
                );
                self.state.window.memberships_left += 1;
                stats.memberships_left += 1;
            }
        }
        // 无活跃成员的单元解散（保留历史成员关系）。
        let unit_ids: Vec<u64> = self
            .state
            .units
            .values()
            .filter(|u| u.is_active())
            .map(|u| u.social_unit_id)
            .collect();
        for unit_id in unit_ids {
            let has_member = self
                .state
                .memberships
                .values()
                .any(|m| m.social_unit_id == unit_id && m.is_active());
            if !has_member {
                if let Some(unit) = self.state.units.get_mut(&unit_id) {
                    unit.state = SocialUnitState::Dissolved;
                    unit.dissolved_tick = Some(self.tick);
                }
                self.state.window.units_dissolved += 1;
                stats.units_dissolved += 1;
                push_transition(
                    self.events,
                    self.tick,
                    OrganismId::from_raw(0),
                    "unit_dissolved",
                    &format!("unit={unit_id}"),
                );
            }
        }
    }
}

/// 从出生列表登记 `ReproductionEvent`（每繁殖批一条，S5A-Q2）。
///
/// 只记录成功产出；失败仍在 R1 漏斗。出生档案与亲子边不变。
pub fn record_reproduction_events(
    state: &mut SocialState,
    births: &[BirthRecord],
    source: ReproductionSource,
    tick: u64,
    events: &mut EventLog,
) -> u64 {
    if births.is_empty() {
        return 0;
    }
    let mut groups: BTreeMap<(u64, u64), Vec<OrganismId>> = BTreeMap::new();
    for birth in births {
        let key = (
            birth.parent_a.raw(),
            birth.parent_b.map(|p| p.raw()).unwrap_or(u64::MAX),
        );
        groups.entry(key).or_default().push(birth.child_id);
    }
    let mut created = 0u64;
    for ((a_raw, b_raw), offspring) in groups {
        let mut participants = vec![OrganismId::from_raw(a_raw)];
        if b_raw != u64::MAX {
            participants.push(OrganismId::from_raw(b_raw));
        }
        let bond_id = state
            .bonds
            .values()
            .find(|bond| {
                bond.state.is_active()
                    && bond.member_a_id.raw() == a_raw
                    && bond.member_b_id.raw() == b_raw
            })
            .map(|bond| bond.bond_id);
        let event_id = state.ids.allocate_reproduction_event();
        state.repro_events.insert(
            event_id,
            ReproductionEvent {
                event_id,
                participants: participants.clone(),
                actual_parent_ids: participants.clone(),
                tick,
                outcome: ReproductionOutcome::Offspring,
                source,
                offspring_ids: offspring.clone(),
                bond_id,
            },
        );
        for member in participants.iter().chain(offspring.iter()) {
            state
                .repro_index
                .entry(member.raw())
                .or_default()
                .insert(event_id);
        }
        state.window.reproduction_events += 1;
        state.window.offspring_recorded += offspring.len() as u64;
        created += 1;
        let mut refs = participants.clone();
        refs.extend(offspring.iter().copied());
        events.push(
            tick,
            EventKind::Reproduction,
            None,
            refs,
            vec![
                Fact::count("reproduction_event", event_id),
                Fact::count("offspring", offspring.len() as u64),
                Fact::category("source", source.as_str()),
                Fact::category("count_basis", "per_batch"),
            ],
            Vec::new(),
            Vec::new(),
        );
    }
    created
}

fn max_concurrent_bonds(params: &SocialParams, organism: &Snap) -> u8 {
    // 社会排他上限由 **base** 性状决定；表达层只影响形成/维持倾向，
    // 避免同个体因体况波动在不同 Tick 得到不同的并发上限（抖动）。
    let exclusivity = organism.social.mate_exclusivity.clamp(0.0, 1.0);
    let capacity = params.bond_capacity_max.max(1) as f64;
    let value = 1.0 + (1.0 - exclusivity) * (capacity - 1.0);
    value.round().clamp(1.0, capacity) as u8
}

fn in_same_unit(state: &SocialState, a: OrganismId, b: OrganismId) -> bool {
    let units_a: BTreeSet<u64> = state
        .active_memberships_of(a)
        .iter()
        .map(|m| m.social_unit_id)
        .collect();
    if units_a.is_empty() {
        return false;
    }
    state
        .active_memberships_of(b)
        .iter()
        .any(|m| units_a.contains(&m.social_unit_id))
}

fn unit_type_for(
    archive: &Archive,
    _a: &Snap,
    _b: &Snap,
    a: OrganismId,
    b: OrganismId,
) -> SocialUnitType {
    let parents_a = archive.parents(a);
    let parents_b = archive.parents(b);
    if parents_a.contains(&b) || parents_b.contains(&a) {
        return SocialUnitType::CoreFamily;
    }
    if parents_a.iter().any(|p| parents_b.contains(p)) {
        return SocialUnitType::KinGroup;
    }
    SocialUnitType::NonKinAggregation
}

fn push_transition(
    events: &mut EventLog,
    tick: u64,
    subject: OrganismId,
    change: &str,
    detail: &str,
) {
    events.push(
        tick,
        EventKind::SocialTransition,
        None,
        vec![subject],
        vec![
            Fact::category("change", change.to_string()),
            Fact::category("detail", detail.to_string()),
        ],
        Vec::new(),
        Vec::new(),
    );
}

fn dissolve_bond(
    state: &mut SocialState,
    bond_id: u64,
    tick: u64,
    reason: BondEndReason,
    events: &mut EventLog,
) {
    let mut members = None;
    if let Some(bond) = state.bonds.get_mut(&bond_id) {
        if bond.state.is_active() {
            bond.state = PairBondState::Dissolved;
            bond.end_tick = Some(tick);
            bond.end_reason = Some(reason);
            members = Some((bond.member_a_id, bond.member_b_id));
        }
    }
    if let Some((a, b)) = members {
        for member in [a.raw(), b.raw()] {
            if let Some(set) = state.active_bond_index.get_mut(&member) {
                set.remove(&bond_id);
                if set.is_empty() {
                    state.active_bond_index.remove(&member);
                }
            }
        }
        let until = tick.saturating_add(state.params.bond_cooldown_ticks);
        state.bond_cooldown.insert(a.raw(), until);
        state.bond_cooldown.insert(b.raw(), until);
        push_transition(
            events,
            tick,
            a,
            "bond_dissolved",
            &format!("bond={bond_id};reason={}", reason.as_str()),
        );
    }
}

fn end_care(
    state: &mut SocialState,
    care_id: u64,
    tick: u64,
    reason: CareEndReason,
    events: &mut EventLog,
) {
    let mut ids = None;
    if let Some(care) = state.cares.get_mut(&care_id) {
        if care.is_active() {
            care.end_tick = Some(tick);
            care.end_reason = Some(reason);
            ids = Some((care.caregiver_id, care.recipient_id));
        }
    }
    if let Some((caregiver, _recipient)) = ids {
        state.active_care_index.remove(&care_id);
        push_transition(
            events,
            tick,
            caregiver,
            "care_ended",
            &format!("care={care_id};reason={}", reason.as_str()),
        );
    }
}

fn end_membership(
    state: &mut SocialState,
    membership_id: u64,
    tick: u64,
    reason: LeaveReason,
    events: &mut EventLog,
) {
    let mut subject = None;
    if let Some(membership) = state.memberships.get_mut(&membership_id) {
        if membership.is_active() {
            membership.valid_to_tick = Some(tick);
            membership.leave_reason = Some(reason);
            subject = Some((membership.organism_id, membership.social_unit_id));
        }
    }
    if let Some((organism, unit)) = subject {
        push_transition(
            events,
            tick,
            organism,
            "member_left",
            &format!("unit={unit};reason={}", reason.as_str()),
        );
    }
}
