//! 生产者固碳过程（`Life` 阶段的一部分）。
//!
//! 每个生产者按 ID 升序依次处理，保证同种子下结果完全一致。
//!
//! ## 碳与养分的守恒路径
//!
//! - 碳来自大气池 `atmosphere_co2_c`（内部转移，C 总量不变）；
//! - 氮、磷来自所在格的可利用池（内部转移）；
//! - 固碳量同时受三者可支付上限约束，绝不超支。
//!
//! ## 能量路径
//!
//! 太阳能是本模型唯一合法的能量外部输入：
//!
//! ```text
//! captured = fixed_c × energy_density.living_biomass × solar_energy_multiplier
//! structural = fixed_c × energy_density.living_biomass          （随碳一起进入活体）
//! to_reserve  = (captured − structural) × storage_efficiency
//! dissipated  = (captured − structural) × (1 − storage_efficiency)
//! ```
//!
//! 因此 `energy.initial` 之外的增加全部登记在 `external_input`，残差为 0 是构造性结果。

use cv_core::{AllometryCoefficients, OrganismId, TrophicMode};

use crate::env::EnvironmentField;
use crate::ledger::Ledger;

use super::{environment_factor, EcologyParams, Population, Stoichiometry};

/// 生产者阶段的统计。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProducerStats {
    pub processed: u32,
    /// 本 Tick 固定进活体的碳合计。
    pub fixed_carbon: f64,
    /// 本 Tick 登记的太阳能外部输入合计。
    pub captured_energy: f64,
    /// 因呼吸消耗掉的能量合计。
    pub respired_energy: f64,
    /// 因养分不足而受限的个体数。
    pub nutrient_limited: u32,
    /// 饥饿个体数（储备不足以支付维持代谢）。
    pub starved: u32,
}

/// 生长受养分限制时实际可固定的碳量。
///
/// 三种上限取最小：请求量、N 可支付量、P 可支付量。
fn nutrient_limited_carbon(
    requested: f64,
    available_n: f64,
    available_p: f64,
    stoich: &Stoichiometry,
) -> f64 {
    let n_limit = if stoich.n_per_c > 0.0 {
        available_n / stoich.n_per_c
    } else {
        f64::INFINITY
    };
    let p_limit = if stoich.p_per_c > 0.0 {
        available_p / stoich.p_per_c
    } else {
        f64::INFINITY
    };
    requested.min(n_limit).min(p_limit).max(0.0)
}

/// 执行生产者阶段。
pub fn process_producers(
    population: &mut Population,
    env: &mut EnvironmentField,
    ledger: &mut Ledger,
    params: &EcologyParams,
    allometry: &AllometryCoefficients,
) -> ProducerStats {
    let mut stats = ProducerStats::default();
    let ids: Vec<OrganismId> = population
        .iter()
        .filter(|o| o.is_alive() && o.trophic_mode() == TrophicMode::Producer)
        .map(|o| o.id)
        .collect();

    let stoich = &params.stoichiometry;
    let density = &params.energy_density;
    let producer = &params.producer;
    let reserve_params = &params.reserve;

    for id in ids {
        stats.processed += 1;
        let Some(organism) = population.get_mut(id) else {
            continue;
        };
        let Some(cell) = env.cell_of_world(organism.x, organism.y) else {
            continue;
        };

        // ---- 固碳 ----
        let temperature = env.ambient_temperature_at(cell);
        let moisture = env.ambient_moisture_at(cell);
        let light = env.ambient_light_at(cell);
        let env_factor = environment_factor(&organism.genome, temperature, moisture);
        let light_factor = light / (light + producer.light_half_saturation);
        let water_factor = moisture.max(producer.min_water_factor);

        let requested = producer.specific_fixation_per_tick
            * organism.element_c
            * env_factor
            * light_factor
            * water_factor;

        let cell_n = env.available_n_at(cell);
        let cell_p = env.available_p_at(cell);
        let fixable = nutrient_limited_carbon(requested, cell_n, cell_p, stoich)
            .min(env.atmosphere_co2_c())
            .max(0.0);
        if fixable + 1e-15 < requested {
            stats.nutrient_limited += 1;
        }

        if fixable > 0.0 {
            let taken_c = env.take_atmosphere_c(fixable);
            let need_n = taken_c * stoich.n_per_c;
            let need_p = taken_c * stoich.p_per_c;
            let taken_n = env.take_available_n(cell, need_n);
            let taken_p = env.take_available_p(cell, need_p);
            // 浮点误差可能让 N/P 略少于按碳量所需。此时按最小比例折算碳，
            // 把多取的碳退回大气，保证 C:N:P 比例严格一致。
            let mut ratio = 1.0f64;
            if need_n > 0.0 {
                ratio = ratio.min(taken_n / need_n);
            }
            if need_p > 0.0 {
                ratio = ratio.min(taken_p / need_p);
            }
            let ratio = ratio.clamp(0.0, 1.0);
            let fixed = taken_c * ratio;
            if ratio < 1.0 {
                env.release_atmosphere_c(taken_c - fixed);
                env.add_available_n(cell, taken_n - fixed * stoich.n_per_c);
                env.add_available_p(cell, taken_p - fixed * stoich.p_per_c);
            }

            if fixed > 0.0 {
                let elements = stoich.elements_of_carbon(fixed);
                organism.element_c += elements.c;
                organism.element_n += elements.n;
                organism.element_p += elements.p;
                organism.sync_derived(stoich, allometry);
                stats.fixed_carbon += fixed;

                // ---- 太阳能 ----
                let structural = fixed * density.living_biomass;
                let captured = structural * producer.solar_energy_multiplier;
                let surplus = (captured - structural).max(0.0);
                let to_reserve = surplus * reserve_params.storage_efficiency;
                let overflow = organism.add_energy_reserve(
                    to_reserve,
                    reserve_params.max_fraction_of_maintenance,
                );
                let dissipated = (surplus - to_reserve + overflow).max(0.0);

                ledger.energy.record_external_input(captured);
                ledger.energy.record_dissipation(dissipated);
                stats.captured_energy += captured;
            }
        }

        // ---- 维持代谢 ----
        let scale = organism.mass_scale().max(0.0);
        let demand = organism.phenotype.maintenance_e * scale * env_factor;
        let respired = demand.min(organism.energy_reserve).max(0.0);
        organism.energy_reserve -= respired;
        ledger.energy.record_dissipation(respired);
        stats.respired_energy += respired;
        if respired + 1e-15 < demand {
            organism.health =
                (organism.health - params.mortality.starvation_health_loss_per_tick).max(0.0);
            stats.starved += 1;
        } else {
            organism.health = (organism.health + params.mortality.health_recovery_per_tick).min(1.0);
        }
    }

    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::{EnvironmentField, EnvironmentFieldParams, InitialPools};
    use crate::ledger::{ElementTotals, Ledger};
    use crate::life::{EnergyDensity, Organism};
    use cv_core::{Archetype, GenomeDefaults, LifeHistoryParams, TimeProfile};

    fn setup() -> (Population, EnvironmentField, Ledger) {
        let cfg = cv_core::WorldGenerationConfig::default().with_seed(777);
        let geo = crate::geo::generate(&cfg, 64, 64, 777).geography;
        let env = EnvironmentField::build(
            &geo,
            &EnvironmentFieldParams::default(),
            &InitialPools::default(),
            100_000.0,
            10.0,
        )
        .unwrap();
        let mut pop = Population::new();
        let allometry = AllometryCoefficients::default();
        let params = EcologyParams::default();
        // 找一个陆地格中心。
        let land = (0..geo.elevation.len())
            .find(|i| geo.land_mask[*i])
            .expect("需要至少一个陆地格");
        let (cx, cy) = geo.coords(land);
        let x = (cx as f64 + 0.5) * 10.0;
        let y = (cy as f64 + 0.5) * 10.0;
        let genome = Archetype::FastProducer.genome(&GenomeDefaults::default());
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
            50.0,
            1.0,
        );
        pop.insert(o);
        let elements = ElementTotals::new(
            env.total_detritus_c() + pop.element_totals().c + env.atmosphere_co2_c(),
            env.total_available_n() + env.total_detritus_n() + pop.element_totals().n,
            env.total_available_p() + env.total_detritus_p() + pop.element_totals().p,
        );
        let energy = pop.structural_energy_total(&EnergyDensity::default())
            + pop.energy_reserve_total()
            + env.total_detritus_energy();
        let ledger = Ledger::new(elements, energy);
        (pop, env, ledger)
    }

    fn recount(pop: &Population, env: &EnvironmentField) -> (f64, f64, f64, f64) {
        let e = pop.element_totals();
        (
            env.atmosphere_co2_c() + env.total_detritus_c() + e.c,
            env.total_available_n() + env.total_detritus_n() + e.n,
            env.total_available_p() + env.total_detritus_p() + e.p,
            pop.structural_energy_total(&EnergyDensity::default())
                + pop.energy_reserve_total()
                + env.total_detritus_energy(),
        )
    }

    #[test]
    fn producer_grows_and_conserves_matter() {
        let (mut pop, mut env, mut ledger) = setup();
        let params = EcologyParams::default();
        let allometry = AllometryCoefficients::default();
        let before_c = pop.get(OrganismId::compose(1, 0, 1)).unwrap().element_c;

        for _ in 0..200 {
            process_producers(&mut pop, &mut env, &mut ledger, &params, &allometry);
        }

        let after_c = pop.get(OrganismId::compose(1, 0, 1)).unwrap().element_c;
        assert!(after_c > before_c, "生产者应增长: {before_c} → {after_c}");
        assert_eq!(env.negative_pool_count(), 0);

        let (c, n, p, _energy) = recount(&pop, &env);
        assert!((c - ledger.elements.initial.c).abs() < 1e-6 * ledger.elements.initial.c.abs().max(1.0));
        assert!((n - ledger.elements.initial.n).abs() < 1e-6 * ledger.elements.initial.n.abs().max(1.0));
        assert!((p - ledger.elements.initial.p).abs() < 1e-6 * ledger.elements.initial.p.abs().max(1.0));
    }

    #[test]
    fn producer_energy_ledger_balances() {
        let (mut pop, mut env, mut ledger) = setup();
        let params = EcologyParams::default();
        let allometry = AllometryCoefficients::default();
        for _ in 0..100 {
            process_producers(&mut pop, &mut env, &mut ledger, &params, &allometry);
        }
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
        assert!(ledger.energy.external_input > 0.0, "必须有太阳能输入");
    }

    #[test]
    fn producer_limited_by_nutrients() {
        let (mut pop, mut env, mut ledger) = setup();
        let params = EcologyParams::default();
        let allometry = AllometryCoefficients::default();
        let id = OrganismId::compose(1, 0, 1);
        let cell = env
            .cell_of_world(
                pop.get(id).unwrap().x,
                pop.get(id).unwrap().y,
            )
            .unwrap();

        // 抽走全部可用 N/P，生长必须停下。
        let n = env.available_n_at(cell);
        let p = env.available_p_at(cell);
        env.take_available_n(cell, n);
        env.take_available_p(cell, p);
        let before = pop.get(id).unwrap().element_c;
        for _ in 0..50 {
            process_producers(&mut pop, &mut env, &mut ledger, &params, &allometry);
        }
        let after = pop.get(id).unwrap().element_c;
        assert!((after - before).abs() < 1e-12, "无养分时不得增长");
        assert_eq!(env.negative_pool_count(), 0);
    }
}
