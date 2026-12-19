//! 死亡判定与遗体分解。
//!
//! ## 死亡判据（Stage 1 只有三条，全部可观测）
//!
//! 1. **饥饿**：`health <= 0`；
//! 2. **寿终**：`age_ticks >= lifespan_ticks`；
//! 3. **质量过低**：`body_mass < min_viable_mass_fraction × 目标质量`。
//!
//! 不做随机死亡——随机死亡会让「同种子复现」变成必须核对死亡序列，
//! 而 Stage 1 的死亡完全由可观测状态决定，更利于 TEST-002。
//!
//! ## 遗体去向
//!
//! 死亡个体的三元素与能量全部进入所在格碎屑池：
//!
//! ```text
//! detritus_c += element_c
//! detritus_n += element_n
//! detritus_p += element_p
//! detritus_energy += element_c × detritus_energy_density
//! 耗散 += 结构能 − 碎屑能量
//! ```
//!
//! 差额 `element_c × (living_biomass − detritus_density)` 记入 `energy.dissipation`，
//! 因此 `current + dissipation` 恒定，残差为 0 是构造性结果。
//!
//! `energy_reserve` 在死亡时**全额**记入耗散（ADR-0011 硬约束）。

use cv_core::OrganismId;

use crate::env::EnvironmentField;
use crate::ledger::Ledger;

use super::{EcologyParams, Organism, OrganismState, Population};

/// 死亡原因分类（与 `DeathRecord.cause_category` 对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeathCause {
    Starvation,
    OldAge,
    MassLoss,
}

impl DeathCause {
    pub fn as_str(self) -> &'static str {
        match self {
            DeathCause::Starvation => "starvation",
            DeathCause::OldAge => "old_age",
            DeathCause::MassLoss => "mass_loss",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            DeathCause::Starvation => 0,
            DeathCause::OldAge => 1,
            DeathCause::MassLoss => 2,
        }
    }
}

/// 单个死亡事件。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeathEvent {
    pub organism_id: OrganismId,
    pub cause: DeathCause,
    pub tick: u64,
    pub x: f64,
    pub y: f64,
}

/// 死亡阶段统计。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MortalityStats {
    pub checked: u32,
    pub died: u32,
    pub starvation: u32,
    pub old_age: u32,
    pub mass_loss: u32,
    /// 转入碎屑的碳合计。
    pub detritus_carbon: f64,
    /// 因死亡耗散的能量合计（含能量储备的清零）。
    pub dissipated_energy: f64,
}

/// 可存活质量下限（干物质总质量）。
///
/// ## 为什么下限必须按发育阶段区分
///
/// `phenotype.body_mass` 是基因组在满质量下的**成体目标质量**，而
/// `min_viable_mass_fraction`（默认 0.25）是按成体目标定义的存活下限。
/// 后代的初始质量只占成体目标的 7%–18%（亲代投入比例除以后代数），
/// 因此若对幼体也套用成体下限，会出现两个连锁缺陷：
///
/// 1. **判死**：每一个新生儿都会在出生当 Tick 被判「质量过低」而死
///    ——实测 24,000 Tick 内 5,187 例 MassLoss 死亡即由此产生；
/// 2. **断链**：消费者用同一公式算「猎物还剩多少可吃」，于是所有幼体
///    猎物的可食量恒为 0，捕食关系被彻底切断（实测消费者从 89 衰减到 0，
///    而生产者涨到 1,558）。
///
/// LIFE-001 已定义成熟年龄，说明幼体阶段是模型内生的。因此：
/// - **已成熟**：下限 = `fraction × 成体目标质量`，达不到即发育失败；
/// - **未成熟**：下限 = `fraction × 当前质量`，语义是「不得被一口气吃到零」，
///   而不是「必须已经是成体」。幼体本来就小，这不是质量流失。
///
/// 死亡判据与捕食保护共用本函数，避免两处口径漂移。
pub fn viable_mass_floor(organism: &Organism, params: &EcologyParams) -> f64 {
    let fraction = params.mortality.min_viable_mass_fraction;
    if organism.age_ticks >= organism.maturity_ticks {
        fraction * organism.phenotype.body_mass
    } else {
        fraction * organism.body_mass
    }
}

/// 判定某个体是否应死亡。
///
/// 质量判据只对已成熟个体生效，理由见 [`viable_mass_floor`]。
fn death_cause(organism: &Organism, params: &EcologyParams) -> Option<DeathCause> {
    if organism.health <= 0.0 {
        return Some(DeathCause::Starvation);
    }
    if organism.age_ticks >= organism.lifespan_ticks {
        return Some(DeathCause::OldAge);
    }
    if organism.age_ticks >= organism.maturity_ticks
        && organism.body_mass < viable_mass_floor(organism, params)
    {
        return Some(DeathCause::MassLoss);
    }
    None
}

/// 执行死亡阶段。
///
/// `tick` 为当前世界 Tick，会写入每个 `DeathEvent` 与个体的 `death_tick`。
/// 返回本 Tick 的死亡事件列表（按 ID 升序）。
pub fn process_mortality(
    population: &mut Population,
    env: &mut EnvironmentField,
    ledger: &mut Ledger,
    params: &EcologyParams,
    tick: u64,
) -> (MortalityStats, Vec<DeathEvent>) {
    let mut stats = MortalityStats::default();
    let mut events = Vec::new();

    let ids: Vec<OrganismId> = population.iter().filter(|o| o.is_alive()).map(|o| o.id).collect();
    let density = &params.energy_density;

    for id in ids {
        stats.checked += 1;
        let Some(organism) = population.get(id) else {
            continue;
        };
        let Some(cause) = death_cause(organism, params) else {
            continue;
        };

        let (x, y, element_c, element_n, element_p, reserve) = (
            organism.x,
            organism.y,
            organism.element_c,
            organism.element_n,
            organism.element_p,
            organism.energy_reserve,
        );

        // 遗体进入所在格碎屑池。
        if let Some(cell) = env.cell_of_world(x, y) {
            let detritus_energy = element_c * density.detritus;
            env.add_detritus(cell, element_c, element_n, element_p, detritus_energy);
            let structural = element_c * density.living_biomass;
            // 结构能重估差额 + 全部能量储备 → 耗散。
            let dissipated = (structural - detritus_energy).max(0.0) + reserve;
            ledger.energy.record_dissipation(dissipated);
            stats.dissipated_energy += dissipated;
            stats.detritus_carbon += element_c;
        } else {
            debug_assert!(false, "死亡位置无法映射到环境格");
        }

        let Some(organism) = population.get_mut(id) else {
            continue;
        };
        organism.state = OrganismState::Dead;
        organism.death_tick = Some(tick);
        organism.element_c = 0.0;
        organism.element_n = 0.0;
        organism.element_p = 0.0;
        organism.energy_reserve = 0.0;
        organism.body_mass = 0.0;
        organism.body_length = 0.0;

        stats.died += 1;
        match cause {
            DeathCause::Starvation => stats.starvation += 1,
            DeathCause::OldAge => stats.old_age += 1,
            DeathCause::MassLoss => stats.mass_loss += 1,
        }
        events.push(DeathEvent {
            organism_id: id,
            cause,
            tick,
            x,
            y,
        });
    }

    (stats, events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::{EnvironmentField, EnvironmentFieldParams, InitialPools};
    use crate::ledger::ElementTotals;
    use crate::life::Organism;
    use cv_core::{AllometryCoefficients, Archetype, GenomeDefaults, LifeHistoryParams};

    fn setup() -> (Population, EnvironmentField, Ledger) {
        let cfg = cv_core::WorldGenerationConfig::default().with_seed(31337);
        let geo = crate::geo::generate(&cfg, 64, 64, 31337).geography;
        let env = EnvironmentField::build(
            &geo,
            &EnvironmentFieldParams::default(),
            &InitialPools::default(),
            100_000.0,
            10.0,
        )
        .unwrap();
        let land = (0..geo.elevation.len()).find(|i| geo.land_mask[*i]).unwrap();
        let (cx, cy) = geo.coords(land);
        let x = (cx as f64 + 0.5) * 10.0;
        let y = (cy as f64 + 0.5) * 10.0;
        let allometry = AllometryCoefficients::default();
        let params = EcologyParams::default();
        let genome = Archetype::HardyProducer.genome(&GenomeDefaults::default());
        let phenotype = allometry.derive(&genome.core_traits, 1.0);
        let o = Organism::new(
            OrganismId::compose(1, 0, 1),
            OrganismId::compose(1, 0, 1),
            0,
            x,
            y,
            phenotype.body_mass,
            genome,
            phenotype,
            LifeHistoryParams::default(),
            &cv_core::TimeProfile::default(),
            &params.stoichiometry,
            42.0,
            1.0,
        );
        let mut pop = Population::new();
        pop.insert(o);
        let elements = ElementTotals::new(
            env.atmosphere_co2_c() + pop.element_totals().c + env.total_detritus_c(),
            env.total_available_n() + pop.element_totals().n + env.total_detritus_n(),
            env.total_available_p() + pop.element_totals().p + env.total_detritus_p(),
        );
        let energy = pop.structural_energy_total(&params.energy_density)
            + pop.energy_reserve_total()
            + env.total_detritus_energy();
        (pop, env, Ledger::new(elements, energy))
    }

    #[test]
    fn starvation_kills_and_recycles() {
        let (mut pop, mut env, mut ledger) = setup();
        let params = EcologyParams::default();
        let id = OrganismId::compose(1, 0, 1);
        {
            let o = pop.get_mut(id).unwrap();
            o.health = 0.0;
        }
        let (stats, events) = process_mortality(&mut pop, &mut env, &mut ledger, &params, 0);
        assert_eq!(stats.died, 1);
        assert_eq!(stats.starvation, 1);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].cause, DeathCause::Starvation);

        let o = pop.get(id).unwrap();
        assert_eq!(o.state, OrganismState::Dead);
        assert_eq!(o.element_c, 0.0);
        assert_eq!(o.energy_reserve, 0.0);
        assert!(env.total_detritus_c() > 0.0);

        // 元素账守恒。
        let after_c = env.atmosphere_co2_c() + pop.element_totals().c + env.total_detritus_c();
        assert!((after_c - ledger.elements.initial.c).abs() < 1e-6);

        // 能量账守恒。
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
        assert!(stats.dissipated_energy > 0.0, "死亡必然有能量耗散");
    }

    #[test]
    fn old_age_kills() {
        let (mut pop, mut env, mut ledger) = setup();
        let params = EcologyParams::default();
        let id = OrganismId::compose(1, 0, 1);
        let lifespan = pop.get(id).unwrap().lifespan_ticks;
        pop.get_mut(id).unwrap().age_ticks = lifespan;
        let (stats, events) = process_mortality(&mut pop, &mut env, &mut ledger, &params, 0);
        assert_eq!(stats.old_age, 1);
        assert_eq!(events[0].cause, DeathCause::OldAge);
    }

    #[test]
    fn mass_loss_kills() {
        let (mut pop, mut env, mut ledger) = setup();
        let params = EcologyParams::default();
        let id = OrganismId::compose(1, 0, 1);
        {
            let o = pop.get_mut(id).unwrap();
            // 质量判据只对已成熟个体生效（未成熟个体的下限按当前质量算），
            // 因此这里把个体推进到成熟期之后再压到成体下限以下。
            o.age_ticks = o.maturity_ticks;
            let shrink = o.body_mass * 0.1;
            let share = shrink / o.body_mass;
            o.element_c *= share;
            o.element_n *= share;
            o.element_p *= share;
            o.body_mass = o.element_c + o.element_n + o.element_p;
        }
        let (stats, _events) = process_mortality(&mut pop, &mut env, &mut ledger, &params, 0);
        assert_eq!(stats.mass_loss, 1);
    }

    #[test]
    fn juvenile_below_adult_floor_is_not_mass_loss() {
        // 幼体质量只占成体目标的 10%，低于 `min_viable_mass_fraction`，
        // 但幼体本来就小，不应判「质量过低」死亡；否则每个新生儿出生即死。
        let (mut pop, mut env, mut ledger) = setup();
        let params = EcologyParams::default();
        let id = OrganismId::compose(1, 0, 1);
        {
            let o = pop.get_mut(id).unwrap();
            o.age_ticks = 0;
            let share = 0.10;
            o.element_c *= share;
            o.element_n *= share;
            o.element_p *= share;
            o.body_mass = o.element_c + o.element_n + o.element_p;
        }
        let (stats, _events) = process_mortality(&mut pop, &mut env, &mut ledger, &params, 0);
        assert_eq!(stats.mass_loss, 0, "幼体不应因体型小被判质量过低");
    }

    #[test]
    fn healthy_organism_survives() {
        let (mut pop, mut env, mut ledger) = setup();
        let params = EcologyParams::default();
        let (stats, events) = process_mortality(&mut pop, &mut env, &mut ledger, &params, 0);
        assert_eq!(stats.died, 0);
        assert!(events.is_empty());
    }
}
