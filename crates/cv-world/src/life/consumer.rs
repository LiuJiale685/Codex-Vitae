//! 消费者摄食与移动过程。
//!
//! ## 摄食的可支付上限
//!
//! 消费者一次摄入的碳量同时受三个上限约束：
//!
//! 1. 自身需求（按维持代谢的倍数折算）；
//! 2. 猎物当前碳量 × `max_prey_mass_fraction_per_tick`；
//! 3. 猎物剩余质量不得低于其可存活下限（否则视为捕食致死，
//!    由死亡阶段统一处理，不在摄食阶段直接删除实体）。
//!
//! ## 能量守恒
//!
//! 猎物组织能（按活体能量密度计）被拆成三份：
//!
//! ```text
//! ingested_energy = ingested_c × living_biomass
//! assimilated     = ingested_c × assimilation_efficiency
//! faecal          = ingested_c − assimilated
//! 进入消费者结构能 = assimilated × living_biomass
//! 进入碎屑能量池   = faecal × detritus_energy_density
//! 耗散             = ingested_energy − 上两者
//! ```
//!
//! 三份之和严格等于 `ingested_energy`，残差为 0 是构造性结果。

use cv_core::{AllometryCoefficients, OrganismId, TrophicMode};

use crate::env::EnvironmentField;
use crate::ledger::Ledger;
use crate::spatial::SpatialHash;

use super::{EcologyParams, Population};

/// 消费者阶段统计。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ConsumerStats {
    pub processed: u32,
    /// 本 Tick 成功摄食的个体数。
    pub fed: u32,
    /// 本 Tick 摄入的碳合计。
    pub ingested_carbon: f64,
    /// 本 Tick 用于移动的能量合计（计入耗散）。
    pub movement_energy: f64,
    /// 本 Tick 因呼吸消耗的能量合计。
    pub respired_energy: f64,
    pub starved: u32,
    /// 本 Tick 移动距离合计，用于报告。
    pub travelled: f64,
}

/// 是否是可被摄食的对象（不含「非自身」判定，供每 Tick 的猎物集合使用）。
fn is_prey_id(candidate: &super::Organism) -> bool {
    candidate.is_alive()
        && matches!(
            candidate.trophic_mode(),
            TrophicMode::Producer | TrophicMode::Decomposer
        )
}

/// 执行消费者阶段。
///
/// 顺序：先按 ID 升序移动（更新空间索引），再按 ID 升序摄食。
/// 两段分离避免「同一 Tick 内位置变更影响他人查询顺序」的隐蔽耦合。
pub fn process_consumers(
    population: &mut Population,
    spatial: &mut SpatialHash,
    env: &mut EnvironmentField,
    ledger: &mut Ledger,
    params: &EcologyParams,
    allometry: &AllometryCoefficients,
) -> ConsumerStats {
    process_consumers_with_behavior(
        population, spatial, env, ledger, params, allometry, None,
    )
}

/// 带效用行为目标的消费者阶段：锁定 `Feed` 目标时优先朝该实体移动。
pub fn process_consumers_with_behavior(
    population: &mut Population,
    spatial: &mut SpatialHash,
    env: &mut EnvironmentField,
    ledger: &mut Ledger,
    params: &EcologyParams,
    allometry: &AllometryCoefficients,
    behavior: Option<&crate::behavior::BehaviorParams>,
) -> ConsumerStats {
    let use_behavior = behavior.map(|b| b.enabled).unwrap_or(false);
    let mut stats = ConsumerStats::default();

    // 猎物集合：每 Tick 只构建一次，避免每次候选判定都回查种群表。
    // 死亡阶段在生命阶段之后执行，因此本 Tick 内该集合始终有效。
    // 只做成员判定、不迭代，因此不引入任何顺序不确定性。
    let prey_ids: std::collections::HashSet<u64> = population
        .iter()
        .filter(|o| is_prey_id(o))
        .map(|o| o.id.raw())
        .collect();

    // ---- 第一段：移动 ----
    let movers: Vec<OrganismId> = population
        .iter()
        .filter(|o| {
            o.is_alive()
                && o.trophic_mode() == TrophicMode::Consumer
                && o.genome.modules.motile
        })
        .map(|o| o.id)
        .collect();

    for id in movers {
        let Some(organism) = population.get(id) else {
            continue;
        };
        let perception = organism.genome.core_traits.perception_range.max(0.0);
        if perception <= 0.0 {
            continue;
        }
        // 找到感知半径内最近的猎物（不分配结果集，直接取最近满足者）。
        // 效用行为启用且锁定 Feed 目标时，优先朝锁定目标移动；目标失效再回退最近猎物。
        let locked = if use_behavior
            && organism.behavior.intent == crate::behavior::Intent::Feed
        {
            match organism.behavior.target {
                crate::behavior::TargetRef::Entity(raw) => population
                    .get(OrganismId::from_raw(raw))
                    .filter(|t| is_prey_id(t))
                    .map(|t| (t.x, t.y)),
                _ => None,
            }
        } else {
            None
        };
        let target = locked.or_else(|| {
            spatial
                .nearest_where(organism.x, organism.y, perception, |prey_id| {
                    prey_ids.contains(&prey_id.raw())
                })
                .map(|t| (t.x, t.y))
        });
        let Some((tx, ty)) = target else {
            continue;
        };

        let dx = tx - organism.x;
        let dy = ty - organism.y;
        let distance = (dx * dx + dy * dy).sqrt();
        if distance <= f64::EPSILON {
            continue;
        }

        // 单 Tick 最大步长：按体长两倍，避免瞬移。
        let max_step = organism.body_length.max(1e-6) * 2.0;
        let mut step = distance.min(max_step);
        if step <= 0.0 {
            continue;
        }

        // 能量上限：付不起就按比例缩短步长。
        let traits = &organism.genome.core_traits;
        let unit_cost = organism
            .phenotype
            .movement_cost_e(1.0, traits, allometry)
            * traits.activity_power.max(0.0);
        let affordable = if unit_cost > 0.0 {
            organism.energy_reserve / unit_cost
        } else {
            f64::INFINITY
        };
        if affordable <= 0.0 {
            continue;
        }
        if step > affordable {
            step = affordable;
        }
        if step <= 1e-9 {
            continue;
        }

        let cost = unit_cost * step;
        let (max_x, max_y) = spatial.world_max();
        let Some(organism) = population.get_mut(id) else {
            continue;
        };
        let nx = (organism.x + dx / distance * step).clamp(0.0, max_x);
        let ny = (organism.y + dy / distance * step).clamp(0.0, max_y);
        // 扣能量（可支付上限已保证）。
        organism.energy_reserve = (organism.energy_reserve - cost).max(0.0);
        ledger.energy.record_dissipation(cost);
        stats.movement_energy += cost;
        stats.travelled += step;
        organism.x = nx;
        organism.y = ny;
        if let Err(e) = spatial.update(id, nx, ny) {
            debug_assert!(false, "消费者移动后更新空间索引失败: {e}");
        }
    }

    // ---- 第二段：摄食 ----
    let feeders: Vec<OrganismId> = population
        .iter()
        .filter(|o| o.is_alive() && o.trophic_mode() == TrophicMode::Consumer)
        .map(|o| o.id)
        .collect();

    let stoich = &params.stoichiometry;
    let density = &params.energy_density;
    let consumer = &params.consumer;

    for id in feeders {
        stats.processed += 1;
        let (px, py, perception) = {
            let Some(o) = population.get(id) else {
                continue;
            };
            (
                o.x,
                o.y,
                o.genome.core_traits.perception_range.max(0.0),
            )
        };

        let prey_id = spatial
            .nearest_where(px, py, perception, |candidate_id| {
                prey_ids.contains(&candidate_id.raw())
            })
            .map(|e| e.id);

        let Some(prey_id) = prey_id else {
            // 未进食：只付维持代谢。
            respire_without_food(
                population,
                ledger,
                params,
                id,
                &mut stats,
            );
            continue;
        };

        // 计算可摄入碳量。猎物保护下限与死亡判据共用 `viable_mass_floor`，
        // 否则幼体猎物的可食量恒为 0，整条捕食链断开。
        let (prey_c, prey_min) = {
            let Some(prey) = population.get(prey_id) else {
                continue;
            };
            let min_mass = super::mortality::viable_mass_floor(prey, params);
            let min_c = stoich.carbon_of_total_mass(min_mass);
            (prey.element_c, min_c)
        };

        // ---- 摄食需求由代谢驱动 ----
        //
        // `max_prey_mass_fraction_per_tick` 的语义是「单次摄食最多带走**猎物**
        // 碳量的比例」，属于猎物侧的保护上限，不是捕食者侧的需求。曾把它直接
        // 当作需求（每 Tick 吃下自身体重的 25%，折合每模拟日 360 倍自重），
        // 而生产者每 Tick 只能净固碳约 1%，捕食者必然先啃光猎物再集体饿死：
        // 实测 150 个消费者在 600 Tick 内全灭，同期生产者反增 4 倍。
        //
        // 正确口径：目标摄取能量 = 维持代谢 + 至多再用一份维持量补储备；
        // 再按同化效率与活体能量密度折算成需要的碳量，最后才受猎物保护上限夹逼。
        // 正确口径：摄取目标按**成体**维持代谢定标（幼体要为生长额外摄食），
        // 再按同化效率与活体能量密度折算成需要的碳量，最后受猎物保护上限夹逼。
        //
        // 注意不能把摄取目标绑在当前 `mass_scale` 上：那样幼体需求小 → 只够
        // 维持与补储备 → 没有余量生长 → `mass_scale` 永远上不去，形成死锁
        // （实测消费者幼体 `mass_scale` 恒为 0.098，永不成熟、永不繁殖）。
        let (demand, mature_intake) = {
            let Some(predator) = population.get(id) else {
                continue;
            };
            let (temperature, moisture) = match env.cell_of_world(predator.x, predator.y) {
                Some(c) => (env.ambient_temperature_at(c), env.ambient_moisture_at(c)),
                None => (1.0, 0.5),
            };
            let env_factor = super::environment_factor(&predator.genome, temperature, moisture);
            let mature_demand = predator.phenotype.maintenance_e * env_factor.max(0.0);
            let demand = mature_demand * predator.mass_scale().max(0.0);
            (demand, mature_demand * 2.0)
        };

        let need_c = if density.living_biomass > 0.0 {
            mature_intake / density.living_biomass / consumer.assimilation_efficiency.max(1e-9)
        } else {
            0.0
        };

        let edible = (prey_c - prey_min).max(0.0);
        let bite_cap = prey_c * consumer.max_prey_mass_fraction_per_tick;
        let ingest_c = need_c.min(bite_cap).min(edible).max(0.0);
        // `min_prey_mass` 是「猎物还剩多少才值得吃」的门槛（猎物侧），
        // 不是「本次要吃多少」的门槛（捕食者侧）。按维持代谢折算的实际
        // 需求只有 1e-3 量级，若拿它和 0.01 比，所有捕食者会永远判定
        // 「不值得吃」并在 100 Tick 内饿死。
        if edible < consumer.min_prey_mass || ingest_c <= 0.0 {
            respire_without_food(population, ledger, params, id, &mut stats);
            continue;
        }

        // 从猎物按比例扣减三元素。
        {
            let Some(prey) = population.get_mut(prey_id) else {
                continue;
            };
            let share = ingest_c / prey.element_c;
            prey.element_c -= ingest_c;
            prey.element_n -= prey.element_n * share;
            prey.element_p -= prey.element_p * share;
            prey.sync_derived(stoich, allometry);
        }

        let assimilated = ingest_c * consumer.assimilation_efficiency;
        let faecal = ingest_c - assimilated;

        // ---- 消化损失分账（`config/stage1_baseline.md` §5.5）----
        //
        // 未同化部分按 `reserve_share_of_digestive_loss` 拆成两部分：
        // - 储备份额：其碳随呼吸离体（储备不计入 `total_elements`），
        //   能量按活体能量密度转入 `energy_reserve`；
        // - 碎屑份额：三元素与能量（按碎屑能量密度）进入同格碎屑池。
        // 两种能量密度之差（活体 50 vs 碎屑 35）是真实耗散，必须记账，
        // 否则能量账会出现正残差。
        let reserve_share = consumer.reserve_share_of_digestive_loss.clamp(0.0, 1.0);
        let faecal_reserve_c = faecal * reserve_share;
        let faecal_detritus_c = faecal - faecal_reserve_c;
        let faecal_reserve_energy = faecal_reserve_c * density.living_biomass;
        let faecal_detritus_energy = faecal_detritus_c * density.detritus;
        let digestive_dissipation =
            (faecal_detritus_c * (density.living_biomass - density.detritus)).max(0.0);
        ledger.energy.record_dissipation(digestive_dissipation);

        // 粪便（碎屑份额）回到所在格的碎屑池。
        if let Some(cell) = env.cell_of_world(px, py) {
            let faeces = stoich.elements_of_carbon(faecal_detritus_c);
            env.add_detritus(cell, faeces.c, faeces.n, faeces.p, faecal_detritus_energy);
        } else {
            // 理论上不会发生：坐标来自已验证的空间索引条目。
            debug_assert!(false, "摄食位置无法映射到环境格");
        }

        // ---- 同化后的能量 / 碳联合结算 ----
        //
        // 消费者必须能把同化能量存进储备，否则储备只出不进，几十 Tick 内
        // 被移动与维持代谢耗尽（5,000 个体压测中消费者 1,500 → 0）。
        //
        // 但储备能量**不计入**活体组织量（`total_elements` 只统计
        // `element_c/n/p`），因此每把 1 单位能量转进储备，其对应碳必须按
        // 呼吸离开生物体组织（退回大气与可利用池），否则碳账会凭空少算。
        // 能量账则因「转出碳 × 活体能量密度 = 转入储备能量」而自动闭合。
        //
        // 分配顺序：
        //   1. 维持代谢（环境因子缩放）由同化能量支付，不足部分由储备补；
        //   2. 余量先补储备；
        //   3. 储备已满后**剩余的同化能量全部转为结构生长**。
        //
        // 早期实现把「超出储备上限」的部分直接记耗散，导致储备一满就把所有
        // 能量倒掉：实测消费者 `mass_scale` 长期恒为 1.0，永远长不到成熟质量、
        // 永远不繁殖。溢出应当用于生长，只有真正无法利用的能量才是耗散。
        let assimilated_energy = assimilated * density.living_biomass;

        let Some(predator) = population.get_mut(id) else {
            continue;
        };
        // 1) 维持代谢：优先由同化能量支付，不足部分由储备补。
        let from_food = demand.min(assimilated_energy).max(0.0);
        let shortfall = (demand - from_food).max(0.0);
        let from_reserve = shortfall.min(predator.energy_reserve).max(0.0);
        predator.energy_reserve -= from_reserve;
        ledger.energy.record_dissipation(from_food + from_reserve);
        stats.respired_energy += from_food + from_reserve;
        if from_reserve + 1e-15 < shortfall {
            predator.health =
                (predator.health - params.mortality.starvation_health_loss_per_tick).max(0.0);
            stats.starved += 1;
        } else {
            predator.health =
                (predator.health + params.mortality.health_recovery_per_tick).min(1.0);
        }

        // 2) 余量补储备：先放消化损失转化的储备，再放同化余量。
        let rest_assimilated = (assimilated_energy - from_food).max(0.0);
        let overflow_faecal = predator.add_energy_reserve(
            faecal_reserve_energy,
            params.reserve.max_fraction_of_maintenance,
        );
        // 消化损失份额放不进储备时只能耗散：其碳已随呼吸离体，不能再参与结构生长。
        ledger.energy.record_dissipation(overflow_faecal);
        let overflow_assimilated = predator.add_energy_reserve(
            rest_assimilated,
            params.reserve.max_fraction_of_maintenance,
        );
        let to_reserve_assimilated = rest_assimilated - overflow_assimilated;

        // 3) 呼吸离体碳 = 维持用同化能量 + 转入储备的同化余量 + 消化损失储备份额。
        //    放不进储备的同化 `overflow_assimilated` 不耗散，而是留在体内转为结构生长。
        let respired_assimilated_c = if density.living_biomass > 0.0 {
            ((from_food + to_reserve_assimilated) / density.living_biomass).min(assimilated)
        } else {
            0.0
        };
        let respired_c = respired_assimilated_c + faecal_reserve_c;
        if respired_c > 0.0 {
            if let Some(c) = env.cell_of_world(px, py) {
                env.release_atmosphere_c(respired_c);
                env.add_available_n(c, respired_c * stoich.n_per_c);
                env.add_available_p(c, respired_c * stoich.p_per_c);
            }
        }

        // 4) 剩余同化碳转为结构生长（结构能与这部分能量等值）。
        let growth_c = (assimilated - respired_assimilated_c).max(0.0);
        let gained = stoich.elements_of_carbon(growth_c);
        predator.element_c += gained.c;
        predator.element_n += gained.n;
        predator.element_p += gained.p;
        predator.sync_derived(stoich, allometry);
        stats.ingested_carbon += ingest_c;
        stats.fed += 1;
    }

    stats
}

/// 未获得食物时只结算维持代谢与健康度。
fn respire_without_food(
    population: &mut Population,
    ledger: &mut Ledger,
    params: &EcologyParams,
    id: OrganismId,
    stats: &mut ConsumerStats,
) {
    let Some(organism) = population.get_mut(id) else {
        return;
    };
    let demand = organism.phenotype.maintenance_e * organism.mass_scale().max(0.0);
    let respired = demand.min(organism.energy_reserve).max(0.0);
    organism.energy_reserve -= respired;
    ledger.energy.record_dissipation(respired);
    stats.respired_energy += respired;
    if respired + 1e-15 < demand {
        organism.health =
            (organism.health - params.mortality.starvation_health_loss_per_tick).max(0.0);
        stats.starved += 1;
    } else {
        organism.health =
            (organism.health + params.mortality.health_recovery_per_tick).min(1.0);
    }
}

#[cfg(test)]
mod tests {    use super::*;
    use crate::env::{EnvironmentField, EnvironmentFieldParams, InitialPools};
    use crate::ledger::{ElementTotals, Ledger};
    use crate::life::{EnergyDensity, Organism};
    use cv_core::{Archetype, GenomeDefaults, LifeHistoryParams, TimeProfile};

    fn land_center(geo: &crate::geo::Geography) -> (f64, f64) {
        let land = (0..geo.elevation.len())
            .find(|i| geo.land_mask[*i])
            .expect("需要陆地格");
        let (cx, cy) = geo.coords(land);
        ((cx as f64 + 0.5) * 10.0, (cy as f64 + 0.5) * 10.0)
    }

    fn make(archetype: Archetype, seq: u32, x: f64, y: f64, reserve: f64) -> Organism {
        let allometry = AllometryCoefficients::default();
        let params = EcologyParams::default();
        let genome = archetype.genome(&GenomeDefaults::default());
        let phenotype = allometry.derive(&genome.core_traits, 1.0);
        Organism::new(
            OrganismId::compose(1, 0, seq),
            OrganismId::compose(1, 0, seq),
            0,
            x,
            y,
            phenotype.body_mass,
            genome,
            phenotype,
            LifeHistoryParams::default(),
            &TimeProfile::default(),
            &params.stoichiometry,
            reserve,
            1.0,
        )
    }

    #[test]
    fn consumer_eats_prey_and_ledger_balanced() {
        let cfg = cv_core::WorldGenerationConfig::default().with_seed(4242);
        let geo = crate::geo::generate(&cfg, 64, 64, 4242).geography;
        let mut env = EnvironmentField::build(
            &geo,
            &EnvironmentFieldParams::default(),
            &InitialPools::default(),
            100_000.0,
            10.0,
        )
        .unwrap();
        let (x, y) = land_center(&geo);
        let mut pop = Population::new();
        let prey = make(Archetype::FastProducer, 1, x, y, 10.0);
        let predator = make(Archetype::SmallConsumer, 2, x + 5.0, y + 5.0, 500.0);
        let prey_id = prey.id;
        let predator_id = predator.id;
        let prey_c_before = prey.element_c;
        pop.insert(prey);
        pop.insert(predator.clone());

        let mut spatial = SpatialHash::new(10.0, 640.0, 640.0);
        spatial.insert(prey_id, predator.x - 5.0, predator.y - 5.0).unwrap();
        spatial.insert(predator_id, predator.x, predator.y).unwrap();

        let params = EcologyParams::default();
        let allometry = AllometryCoefficients::default();
        let elements = ElementTotals::new(
            env.atmosphere_co2_c() + pop.element_totals().c + env.total_detritus_c(),
            env.total_available_n() + pop.element_totals().n + env.total_detritus_n(),
            env.total_available_p() + pop.element_totals().p + env.total_detritus_p(),
        );
        let energy = pop.structural_energy_total(&params.energy_density)
            + pop.energy_reserve_total()
            + env.total_detritus_energy();
        let mut ledger = Ledger::new(elements, energy);

        let stats = process_consumers(
            &mut pop,
            &mut spatial,
            &mut env,
            &mut ledger,
            &params,
            &allometry,
        );
        assert!(stats.ingested_carbon > 0.0, "应有摄食");
        assert!(pop.get(prey_id).unwrap().element_c < prey_c_before);

        // 元素账：C/N/P 总量不变（摄食是内部转移）。
        let after_c = env.atmosphere_co2_c() + pop.element_totals().c + env.total_detritus_c();
        assert!((after_c - ledger.elements.initial.c).abs() < 1e-6);
        let after_n =
            env.total_available_n() + pop.element_totals().n + env.total_detritus_n();
        assert!((after_n - ledger.elements.initial.n).abs() < 1e-6);
        let after_p =
            env.total_available_p() + pop.element_totals().p + env.total_detritus_p();
        assert!((after_p - ledger.elements.initial.p).abs() < 1e-6);

        // 能量账：结构能重估差额必须全部进耗散。
        ledger.energy.update_current(
            pop.structural_energy_total(&params.energy_density)
                + pop.energy_reserve_total()
                + env.total_detritus_energy(),
        );
        let balance = ledger.energy.settle(1e-12);
        assert!(
            balance.relative_residual <= 1e-9,
            "能量残差 {} 超限",
            balance.relative_residual
        );
        assert_eq!(env.negative_pool_count(), 0);
    }

    #[test]
    fn consumer_does_not_eat_below_viable_mass() {
        let cfg = cv_core::WorldGenerationConfig::default().with_seed(4242);
        let geo = crate::geo::generate(&cfg, 64, 64, 4242).geography;
        let mut env = EnvironmentField::build(
            &geo,
            &EnvironmentFieldParams::default(),
            &InitialPools::default(),
            100_000.0,
            10.0,
        )
        .unwrap();
        let (x, y) = land_center(&geo);
        let mut pop = Population::new();
        let mut prey = make(Archetype::FastProducer, 1, x, y, 10.0);
        // 把猎物设为已成熟，再压到成体可存活下限以下。
        // 未成熟个体的下限按当前质量取（见 `viable_mass_floor`），
        // 对幼体用成体下限会让所有幼体猎物恒不可食。
        prey.age_ticks = prey.maturity_ticks;
        let floor = 0.1 * prey.phenotype.body_mass;
        let share = floor / prey.body_mass;
        prey.element_c *= share;
        prey.element_n *= share;
        prey.element_p *= share;
        prey.sync_derived(&EcologyParams::default().stoichiometry, &AllometryCoefficients::default());
        let prey_id = prey.id;
        let before = prey.element_c;
        let predator = make(Archetype::SmallConsumer, 2, x + 2.0, y + 2.0, 500.0);
        // 关闭移动，确保只有摄食路径起作用。
        let predator_id = predator.id;
        pop.insert(prey);
        pop.insert(predator);
        {
            let p = pop.get_mut(predator_id).unwrap();
            p.genome.modules.motile = false;
        }

        let mut spatial = SpatialHash::new(10.0, 640.0, 640.0);
        spatial.insert(prey_id, x, y).unwrap();
        spatial.insert(predator_id, x + 2.0, y + 2.0).unwrap();

        let params = EcologyParams::default();
        let allometry = AllometryCoefficients::default();
        let mut ledger = Ledger::new(ElementTotals::default(), 0.0);
        process_consumers(
            &mut pop,
            &mut spatial,
            &mut env,
            &mut ledger,
            &params,
            &allometry,
        );
        let after = pop.get(prey_id).unwrap().element_c;
        assert!((after - before).abs() < 1e-12, "低于可存活质量时不得摄食");
    }

    #[test]
    fn energy_density_rejects_negative() {
        let bad = EnergyDensity {
            living_biomass: -1.0,
            detritus: 1.0,
        };
        assert!(bad.validate().is_err());
    }
}
