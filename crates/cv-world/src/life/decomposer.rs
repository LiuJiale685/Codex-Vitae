//! 分解者矿化过程。
//!
//! ## 守恒路径
//!
//! 分解者从所在格碎屑池按比例取走一份 `(C, N, P, 能量)`：
//!
//! ```text
//! 摄入 C：一部分同化为自身组织，其余矿化
//! 矿化 C → atmosphere_co2_c（内部转移）
//! 矿化 N → available_n[cell]（内部转移，重新可被生产者利用）
//! 矿化 P → available_p[cell]
//! ```
//!
//! 能量：碎屑能量被拆成「维持代谢耗散」与「同化组织的结构能」，
//! 差额一律记为耗散，保证 `current + dissipation` 恒定。
//!
//! 关键约束：**同化与矿化按同一比例拆分三元素**，
//! 否则 N/P 会在分解者体内累积或被凭空创造。

use cv_core::{AllometryCoefficients, OrganismId, TrophicMode};

use crate::env::EnvironmentField;
use crate::ledger::Ledger;

use super::{EcologyParams, Population};

/// 分解者阶段统计。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DecomposerStats {
    pub processed: u32,
    pub fed: u32,
    /// 本 Tick 从碎屑池取走的碳合计。
    pub ingested_carbon: f64,
    /// 同化为自身组织的碳合计。
    pub assimilated_carbon: f64,
    /// 矿化回大气与可利用池的碳合计。
    pub mineralized_carbon: f64,
    /// 因碎屑不足而受限的个体数。
    pub detritus_limited: u32,
    pub starved: u32,
    pub respired_energy: f64,
}

/// 执行分解者阶段。
pub fn process_decomposers(
    population: &mut Population,
    env: &mut EnvironmentField,
    ledger: &mut Ledger,
    params: &EcologyParams,
    allometry: &AllometryCoefficients,
) -> DecomposerStats {
    let mut stats = DecomposerStats::default();
    let ids: Vec<OrganismId> = population
        .iter()
        .filter(|o| {
            o.is_alive()
                && o.trophic_mode() == TrophicMode::Decomposer
                && o.genome.modules.detritus_processing
        })
        .map(|o| o.id)
        .collect();

    let stoich = &params.stoichiometry;
    let density = &params.energy_density;
    let dec = &params.decomposer;

    for id in ids {
        stats.processed += 1;
        let (x, y, own_c, maintenance_e, mass_scale, genome) = {
            let Some(o) = population.get(id) else {
                continue;
            };
            (
                o.x,
                o.y,
                o.element_c,
                o.phenotype.maintenance_e,
                o.mass_scale().max(0.0),
                o.genome.clone(),
            )
        };
        let Some(cell) = env.cell_of_world(x, y) else {
            continue;
        };

        let demand_c = own_c * dec.max_detritus_fraction_per_tick;
        let available_c = env.detritus_c_at(cell);
        let fraction = if available_c > 0.0 {
            (demand_c / available_c).min(1.0)
        } else {
            0.0
        };
        let (take_c, take_n, take_p, take_energy) =
            env.take_detritus(cell, fraction, dec.min_detritus_mass);

        let assimilated;
        let take_energy_used;
        if take_c > 0.0 {
            // 同化受能量约束：碎屑能量密度低于活体，若按碳量全额同化，
            // 就会用 35 单位能量造出 50 单位结构能，凭空多出 15 单位（能量账会立刻失衡）。
            // 因此同化碳量必须再被 `take_energy / living_biomass` 夹住，
            // 超出部分与未同化部分一起矿化回大气。
            let by_carbon = take_c * dec.assimilation_efficiency;
            let by_energy = if density.living_biomass > 0.0 {
                take_energy / density.living_biomass
            } else {
                0.0
            };
            assimilated = by_carbon.min(by_energy).max(0.0);
            take_energy_used = assimilated * density.living_biomass;
            let mineralized = take_c - assimilated;
            stats.ingested_carbon += take_c;
            stats.assimilated_carbon += assimilated;
            stats.mineralized_carbon += mineralized;

            // 同化部分进入自身组织，按同一比例分三元素。
            let gained = stoich.elements_of_carbon(assimilated);
            {
                let Some(organism) = population.get_mut(id) else {
                    continue;
                };
                organism.element_c += gained.c;
                organism.element_n += gained.n;
                organism.element_p += gained.p;
                organism.sync_derived(stoich, allometry);
            }
            // 矿化 N/P 回到可利用池（内部转移）。
            env.add_available_n(cell, take_n - gained.n);
            env.add_available_p(cell, take_p - gained.p);
            // 矿化碳回到大气。
            env.release_atmosphere_c(mineralized);
            stats.fed += 1;

            // 能量结算：同化出去的结构能已离体，余量为可用能量。
            //
            // 与消费者同样必须「先维持、再补储备、最后耗散」，否则储备只出不进：
            // 分解者的初始储备会在数百 Tick 内被维持代谢耗光，随后全体饿死，
            // 碎屑无人矿化，可利用 N/P 只减不增，整个食物网随之崩溃。
            let available_energy = (take_energy - take_energy_used).max(0.0);
            let demand = maintenance_e * mass_scale;
            let from_food = available_energy.min(demand);
            let shortfall = (demand - from_food).max(0.0);
            let reserve = population.get(id).map(|o| o.energy_reserve).unwrap_or(0.0);
            let from_reserve = shortfall.min(reserve).max(0.0);
            // 维持代谢实耗必须计为耗散（其余部分才允许转储备）。
            let respired = from_food + from_reserve;
            ledger.energy.record_dissipation(respired);
            stats.respired_energy += respired;

            let starved = from_reserve + 1e-15 < shortfall;
            let surplus = (available_energy - from_food).max(0.0);
            if let Some(organism) = population.get_mut(id) {
                organism.energy_reserve -= from_reserve;
                // 余量补储备，溢出部分化为热真实耗散。
                let overflow = organism
                    .add_energy_reserve(surplus, params.reserve.max_fraction_of_maintenance);
                ledger.energy.record_dissipation(overflow);
                if starved {
                    organism.health = (organism.health
                        - params.mortality.starvation_health_loss_per_tick)
                        .max(0.0);
                    stats.starved += 1;
                } else {
                    organism.health = (organism.health
                        + params.mortality.health_recovery_per_tick)
                        .min(1.0);
                }
            }
        } else {
            stats.detritus_limited += 1;
            // 无碎屑可吃：只付维持代谢。
            let demand = maintenance_e * mass_scale;
            let reserve = population.get(id).map(|o| o.energy_reserve).unwrap_or(0.0);
            let respired = demand.min(reserve).max(0.0);
            ledger.energy.record_dissipation(respired);
            stats.respired_energy += respired;
            if let Some(organism) = population.get_mut(id) {
                organism.energy_reserve -= respired;
                if respired + 1e-15 < demand {
                    organism.health = (organism.health
                        - params.mortality.starvation_health_loss_per_tick)
                        .max(0.0);
                    stats.starved += 1;
                } else {
                    organism.health = (organism.health
                        + params.mortality.health_recovery_per_tick)
                        .min(1.0);
                }
            }
        }
        let _ = genome;
    }

    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::{EnvironmentField, EnvironmentFieldParams, InitialPools};
    use crate::ledger::ElementTotals;
    use crate::life::Organism;
    use cv_core::{Archetype, GenomeDefaults, LifeHistoryParams, TimeProfile};

    fn setup() -> (Population, EnvironmentField, Ledger, usize) {
        let cfg = cv_core::WorldGenerationConfig::default().with_seed(9090);
        let geo = crate::geo::generate(&cfg, 64, 64, 9090).geography;
        let mut env = EnvironmentField::build(
            &geo,
            &EnvironmentFieldParams::default(),
            &InitialPools::default(),
            100_000.0,
            10.0,
        )
        .unwrap();
        let land = (0..geo.elevation.len())
            .find(|i| geo.land_mask[*i])
            .expect("需要陆地格");
        let (cx, cy) = geo.coords(land);
        let x = (cx as f64 + 0.5) * 10.0;
        let y = (cy as f64 + 0.5) * 10.0;
        let cell = env.cell_of_world(x, y).unwrap();
        env.add_detritus(cell, 1000.0, 150.0, 20.0, 35_000.0);

        let allometry = AllometryCoefficients::default();
        let params = EcologyParams::default();
        let genome = Archetype::Detritivore.genome(&GenomeDefaults::default());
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
            &TimeProfile::default(),
            &params.stoichiometry,
            0.0,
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
        (pop, env, Ledger::new(elements, energy), cell)
    }

    #[test]
    fn decomposer_mineralizes_and_conserves() {
        let (mut pop, mut env, mut ledger, _cell) = setup();
        let params = EcologyParams::default();
        let allometry = AllometryCoefficients::default();
        let before_a_n = env.total_available_n();

        for _ in 0..100 {
            process_decomposers(&mut pop, &mut env, &mut ledger, &params, &allometry);
        }

        // 矿化应让可利用 N 增加（碎屑 N 被释放）。
        assert!(
            env.total_available_n() > before_a_n - 1e-9,
            "矿化应释放可利用氮"
        );
        assert_eq!(env.negative_pool_count(), 0);

        let after_c = env.atmosphere_co2_c() + pop.element_totals().c + env.total_detritus_c();
        assert!((after_c - ledger.elements.initial.c).abs() < 1e-6);
        let after_n = env.total_available_n() + pop.element_totals().n + env.total_detritus_n();
        assert!((after_n - ledger.elements.initial.n).abs() < 1e-6);
        let after_p = env.total_available_p() + pop.element_totals().p + env.total_detritus_p();
        assert!((after_p - ledger.elements.initial.p).abs() < 1e-6);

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
    }

    #[test]
    fn decomposer_starves_without_detritus() {
        let (mut pop, mut env, mut ledger, cell) = setup();
        let params = EcologyParams::default();
        let allometry = AllometryCoefficients::default();
        let (c, n, p, e) = env.take_detritus(cell, 1.0, 0.0);
        let _ = (c, n, p, e);
        let before = pop.get(OrganismId::compose(1, 0, 1)).unwrap().health;
        for _ in 0..50 {
            process_decomposers(&mut pop, &mut env, &mut ledger, &params, &allometry);
        }
        let after = pop.get(OrganismId::compose(1, 0, 1)).unwrap().health;
        assert!(after < before, "无碎屑时应饥饿: {before} → {after}");
        assert_eq!(env.negative_pool_count(), 0);
    }
}
