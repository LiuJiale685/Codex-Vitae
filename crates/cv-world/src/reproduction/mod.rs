//! R0 繁殖：有性 / 无性两条路径、遗传继承、突变与失败原因统计。
//!
//! 范围边界（Stage 1）：
//! - 只实现 R0。R1 的局部候选搜索、接触率模型、配偶识别与接受概率、繁殖窗口
//!   全部留到 Stage 2，本模块不伪造这些阶段。
//! - 繁殖漏斗按机制规格书 §4.1 的六阶段统计，但 Stage 1 只对「条件」「接受」
//!   「出生」三段有真实判定；「潜在接触」在无性路径无意义，在有性路径用
//!   感知半径内的同类计数近似，并在报告中标注口径。
//! - Genome v0 没有性别字段，因此有性路径不区分雌雄：任意两个满足条件的成熟
//!   个体即可配对。这是必须记入 open-issues 的简化，不得当作已实现性别机制。
//! - 不允许自交：配偶必须是不同个体。若找不到配偶则记 `no_mate` 失败，
//!   不静默退化为无性。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use cv_core::hash::StableHasher;
use cv_core::{
    AllometryCoefficients, GenomeV0, MutationClamp, OrganismId, OrganismIdAllocator, RngStreamId,
    RngStream, TimeProfile, TrophicMode,
};

use crate::env::EnvironmentField;
use crate::ledger::Ledger;
use crate::life::{EcologyParams, Organism, Population, Stoichiometry};
use crate::spatial::SpatialHash;

pub mod development;
pub mod funnel;

pub use development::{Brood, BroodKind, BroodPools, DevModeParams};
pub use funnel::{FunnelCoverage, FunnelWindow, OviparityStats, ViviparityStats};

/// 繁殖路径。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ReproductionMode {
    /// 无性繁殖：单亲，后代基因组为亲代 + 突变。
    Asexual,
    /// 有性繁殖：双亲，后代基因组为双亲重组 + 突变。
    Sexual,
}

impl ReproductionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ReproductionMode::Asexual => "asexual",
            ReproductionMode::Sexual => "sexual",
        }
    }
}

/// 繁殖失败原因。用于漏斗计数，失败不产生 `organism_id` 与亲子边。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum FailureReason {
    /// 未成熟。
    Immature,
    /// 仍在繁殖间隔内。
    InCooldown,
    /// 健康度不足。
    PoorHealth,
    /// 能量储备不足。
    InsufficientEnergy,
    /// 亲代投资后剩余质量低于可存活下限。
    ParentWouldDie,
    /// 有性路径找不到配偶。
    NoMate,
    /// 活体已达容量上限（POP-001 硬上限），本 Tick 不再产出后代。
    CapacityReached,
    /// 配偶不兼容（发育模式/模块不匹配）。
    MateIncompatible,
    /// 目标配偶超出感知/搜索半径。
    OutOfPerception,
    /// 卵不可孵化（温度/水分/未受精）。
    EggUnviable,
    /// 妊娠终止（能量/健康/灾害）。
    GestationTerminated,
}

impl FailureReason {
    pub fn as_str(self) -> &'static str {
        match self {
            FailureReason::Immature => "immature",
            FailureReason::InCooldown => "in_cooldown",
            FailureReason::PoorHealth => "poor_health",
            FailureReason::InsufficientEnergy => "insufficient_energy",
            FailureReason::ParentWouldDie => "parent_would_die",
            FailureReason::NoMate => "no_mate",
            FailureReason::CapacityReached => "capacity_reached",
            FailureReason::MateIncompatible => "mate_incompatible",
            FailureReason::OutOfPerception => "out_of_perception",
            FailureReason::EggUnviable => "egg_unviable",
            FailureReason::GestationTerminated => "gestation_terminated",
        }
    }

    /// 全部原因，保证报告输出顺序稳定。
    pub fn all() -> [FailureReason; 11] {
        [
            FailureReason::Immature,
            FailureReason::InCooldown,
            FailureReason::PoorHealth,
            FailureReason::InsufficientEnergy,
            FailureReason::ParentWouldDie,
            FailureReason::NoMate,
            FailureReason::CapacityReached,
            FailureReason::MateIncompatible,
            FailureReason::OutOfPerception,
            FailureReason::EggUnviable,
            FailureReason::GestationTerminated,
        ]
    }
}

/// 繁殖参数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReproductionParams {
    /// 触发繁殖所需的最低健康度。
    pub min_health: f64,
    /// 触发繁殖所需的最低能量储备，单位是「维持代谢的倍数」。
    pub min_reserve_fraction_of_maintenance: f64,
    /// 参与有性繁殖的配偶搜索半径，单位 SBL。
    pub mate_search_radius_sbl: f64,
    /// 每个后代的初始能量储备，单位是「其维持代谢的倍数」。
    pub offspring_reserve_fraction_of_maintenance: f64,
    /// 单后代出生质量占成体目标质量的上限（`config/stage1_baseline.md` §6）。
    ///
    /// 实际出生质量取 `min(亲代投资可支撑的质量, 本上限 × 成体目标质量)`：
    /// 亲代投资（GEN-009）是碳预算的权威来源，本参数只做上限约束。
    #[serde(default = "default_offspring_mass_fraction")]
    pub offspring_mass_fraction: f64,
    /// 连续性状的突变钳制区间（§1.3）。
    #[serde(default)]
    pub mutation_clamp: MutationClamp,
    /// 后代落点相对亲代的散布半径，单位 SBL。
    pub offspring_dispersal_radius_sbl: f64,
    /// 突变开关（与 `MutationProfile::enabled` 取与）。
    pub mutation_enabled: bool,
}

fn default_offspring_mass_fraction() -> f64 {
    0.35
}

impl Default for ReproductionParams {
    fn default() -> Self {
        Self {
            min_health: 0.6,
            min_reserve_fraction_of_maintenance: 4.0,
            mate_search_radius_sbl: 50.0,
            offspring_reserve_fraction_of_maintenance: 2.0,
            offspring_mass_fraction: default_offspring_mass_fraction(),
            mutation_clamp: MutationClamp::default(),
            offspring_dispersal_radius_sbl: 5.0,
            mutation_enabled: true,
        }
    }
}

impl ReproductionParams {
    pub fn validate(&self) -> Result<(), String> {
        if !(0.0..=1.0).contains(&self.min_health) {
            return Err("min_health 必须在 0–1".to_string());
        }
        if self.min_reserve_fraction_of_maintenance < 0.0 {
            return Err("min_reserve_fraction_of_maintenance 不得为负".to_string());
        }
        if self.mate_search_radius_sbl <= 0.0 {
            return Err("mate_search_radius_sbl 必须为正".to_string());
        }
        if self.offspring_reserve_fraction_of_maintenance < 0.0 {
            return Err("offspring_reserve_fraction_of_maintenance 不得为负".to_string());
        }
        if !(self.offspring_mass_fraction > 0.0 && self.offspring_mass_fraction <= 1.0) {
            return Err("offspring_mass_fraction 必须在 (0, 1]".to_string());
        }
        self.mutation_clamp.validate()?;
        if self.offspring_dispersal_radius_sbl < 0.0 {
            return Err("offspring_dispersal_radius_sbl 不得为负".to_string());
        }
        Ok(())
    }
}

/// 繁殖漏斗（机制规格书 §4.1 六阶段）。
///
/// Stage 1 的真实判定只覆盖条件、接受与出生；其余阶段保留计数槽位，
/// 值恒为 0 并在报告中标注「未实现」，不用 0 冒充「已测量为零」。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReproductionFunnel {
    /// 阶段 1：潜在接触（有性路径的配偶搜索命中数）。Stage 1 已实现。
    pub potential_contacts: u64,
    /// 阶段 2：繁殖条件通过数（成熟 + 冷却 + 健康 + 能量）。
    pub eligible: u64,
    /// 阶段 3：识别与接受（Stage 1 视为恒真，仅统计）。
    pub accepted: u64,
    /// 阶段 4：受精 / 配子结合（Stage 1 未建模）。
    pub conceived: u64,
    /// 阶段 5：出生（真实产出的后代数）。
    pub born: u64,
    /// 阶段 6：后代成熟并再次繁殖（跨 Tick 统计，Stage 1 未统计）。
    pub matured_and_reproduced: u64,
}

/// 一次成功繁殖的出生记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BirthRecord {
    pub tick: u64,
    pub child_id: OrganismId,
    pub mode: ReproductionMode,
    /// 亲代 A。无性路径即唯一亲代。
    pub parent_a: OrganismId,
    /// 亲代 B。仅 `mode == Sexual` 时存在，且保证与 A 不同（禁止自交）。
    pub parent_b: Option<OrganismId>,
    pub x: f64,
    pub y: f64,
    /// 后代基因组指纹，用于「继承可验证」的断言。
    pub genome_hash: u64,
}

/// 本 Tick 的繁殖统计。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReproductionStats {
    pub considered: u64,
    pub asexual_births: u64,
    pub sexual_births: u64,
    pub offspring_count: u64,
    pub mutations_applied: u64,
    pub failures: BTreeMap<&'static str, u64>,
    pub funnel: ReproductionFunnel,
    /// 本 Tick 中「窗口内出生、成熟后再次繁殖」的亲代数（第 6 阶段）。
    pub matured_and_reproduced: u64,
}

impl ReproductionStats {
    fn fail(&mut self, reason: FailureReason) {
        *self.failures.entry(reason.as_str()).or_insert(0) += 1;
    }

    /// 全部失败原因的出现次数（按 `FailureReason::all()` 顺序，缺项补 0）。
    pub fn failure_counts(&self) -> Vec<(&'static str, u64)> {
        FailureReason::all()
            .iter()
            .map(|r| (r.as_str(), *self.failures.get(r.as_str()).unwrap_or(&0)))
            .collect()
    }
}

/// 基因组指纹。用于验证「后代确实继承了亲代基因」与「突变确实发生」。
pub fn genome_hash(g: &GenomeV0) -> u64 {
    let mut h = StableHasher::new().domain("cv.genome.v1");
    crate::life::write_genome_hash(&mut h, g);
    h.finish()
}

/// 判断某个体当前是否满足繁殖条件，返回第一个不满足的原因。
fn eligibility(
    o: &Organism,
    params: &ReproductionParams,
    tick: u64,
) -> Result<(), FailureReason> {
    if o.age_ticks < o.maturity_ticks {
        return Err(FailureReason::Immature);
    }
    if let Some(last) = o.last_reproduction_tick {
        if tick < last + o.reproduction_interval_ticks {
            return Err(FailureReason::InCooldown);
        }
    }
    if o.health < params.min_health {
        return Err(FailureReason::PoorHealth);
    }
    let need = params.min_reserve_fraction_of_maintenance * o.phenotype.maintenance_e;
    if o.energy_reserve < need {
        return Err(FailureReason::InsufficientEnergy);
    }
    Ok(())
}

/// 从区间 `[0,1)` 均匀数生成标准正态样本（Box–Muller）。
///
/// 只用 `RngStream` 的 `next_f64`，不引入外部随机源，保证同种子逐位一致。
fn standard_normal(rng: &mut RngStream) -> f64 {
    // 避免 ln(0)。
    let u1 = rng.next_f64().max(f64::MIN_POSITIVE);
    let u2 = rng.next_f64();
    (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
}

/// 对基因组做一次突变，返回实际发生突变的性状数。
///
/// 规则：每个连续性状独立以 `mutation_rate` 概率偏移
/// `N(0, sigma × 性状标称尺度)`，随后按 `MutationClamp` 的区间钳制
/// （超出区间夹回边界，而不是丢弃突变，保证突变生效可观察）。
/// 离散模块（营养级、光合、碎屑处理）不参与突变：Stage 1 不建模模块演化。
pub fn mutate(
    genome: &mut GenomeV0,
    rate: f64,
    sigma: f64,
    clamp: &MutationClamp,
    rng: &mut RngStream,
) -> u32 {
    if rate <= 0.0 || sigma <= 0.0 {
        return 0;
    }
    let mut applied = 0u32;
    {
        let t = &mut genome.core_traits;
        // (当前值, 标称尺度, 钳制区间)
        let mut traits: [(&mut f64, f64, [f64; 2]); 6] = [
            (&mut t.body_scale, 1.0, clamp.body_scale),
            (&mut t.maintenance_rate, 1.0, clamp.maintenance_rate),
            (&mut t.activity_power, 1.0, clamp.activity_power),
            (&mut t.movement_efficiency, 1.0, clamp.movement_efficiency),
            (&mut t.perception_range, 5.0, clamp.perception_range),
            (&mut t.water_retention, 0.5, clamp.water_retention),
        ];
        for (value, scale, [lo, hi]) in traits.iter_mut() {
            if rng.next_f64() < rate {
                let delta = standard_normal(rng) * sigma * *scale;
                **value = (**value + delta).clamp(*lo, *hi);
                applied += 1;
            }
        }
        if rng.next_f64() < rate {
            let delta = standard_normal(rng) * sigma * 0.2;
            let [lo, hi] = clamp.reproductive_investment;
            t.reproductive_investment = (t.reproductive_investment + delta).clamp(lo, hi);
            applied += 1;
        }
        // 温度性状是 Option：仅当亲代已标定值时才突变，避免把「待校准」变成假数据。
        if let Some(opt) = t.thermal_optimum {
            if rng.next_f64() < rate {
                let delta = standard_normal(rng) * sigma * 1.0;
                let [lo, hi] = clamp.thermal_optimum;
                t.thermal_optimum = Some((opt + delta).clamp(lo, hi));
                applied += 1;
            }
        }
        if let Some(tol) = t.thermal_tolerance {
            if rng.next_f64() < rate {
                let delta = standard_normal(rng) * sigma * 0.35;
                let [lo, hi] = clamp.thermal_tolerance;
                t.thermal_tolerance = Some((tol + delta).clamp(lo, hi));
                applied += 1;
            }
        }
    }
    applied
}

/// 有性重组：每个连续性状独立等概率取自任一亲代，温度性状在双方均已标定时取算术均值。
fn recombine(a: &GenomeV0, b: &GenomeV0, rng: &mut RngStream) -> GenomeV0 {
    let mut child = a.clone();
    let ta = a.core_traits.clone();
    let tb = b.core_traits.clone();
    let pick = |rng: &mut RngStream, x: f64, y: f64| if rng.next_f64() < 0.5 { x } else { y };
    let t = &mut child.core_traits;
    t.body_scale = pick(rng, ta.body_scale, tb.body_scale);
    t.maintenance_rate = pick(rng, ta.maintenance_rate, tb.maintenance_rate);
    t.activity_power = pick(rng, ta.activity_power, tb.activity_power);
    t.movement_efficiency = pick(rng, ta.movement_efficiency, tb.movement_efficiency);
    t.perception_range = pick(rng, ta.perception_range, tb.perception_range);
    t.water_retention = pick(rng, ta.water_retention, tb.water_retention);
    t.reproductive_investment = pick(rng, ta.reproductive_investment, tb.reproductive_investment);
    t.thermal_optimum = match (ta.thermal_optimum, tb.thermal_optimum) {
        (Some(x), Some(y)) => Some((x + y) * 0.5),
        (x, y) => x.or(y),
    };
    t.thermal_tolerance = match (ta.thermal_tolerance, tb.thermal_tolerance) {
        (Some(x), Some(y)) => Some((x + y) * 0.5),
        (x, y) => x.or(y),
    };
    // 营养级 / 模块继承自亲代 A：Stage 1 不做跨营养级杂交（会造出无意义组合）。
    // 发育模式（Stage 3）从双亲等概率继承。
    child.modules.development_mode = if rng.next_f64() < 0.5 {
        a.modules.development_mode
    } else {
        b.modules.development_mode
    };
    child
}

/// 执行繁殖阶段。
///
/// 顺序：按 ID 升序快照候选者，逐个判定并产出后代，最后统一写入种群与空间索引。
/// 本 Tick 出生的个体不参与本 Tick 的繁殖（候选集在开始时已固定）。
///
/// 物质与能量都是**内部转移**：亲代的碳与能量转入后代，账本总量不变，
/// 因此本阶段不产生任何 `external_input` 或额外 `dissipation`（除非亲代
/// 因投资跌破可存活质量，此时由死亡阶段统一回收，仍闭合）。
#[allow(clippy::too_many_arguments)]
pub fn process_reproduction(
    population: &mut Population,
    spatial: &mut SpatialHash,
    allocator: &mut OrganismIdAllocator,
    rng: &mut RngStream,
    env: &EnvironmentField,
    _ledger: &mut Ledger,
    params: &ReproductionParams,
    ecology: &EcologyParams,
    allometry: &AllometryCoefficients,
    time: &TimeProfile,
    tick: u64,
    max_population: u32,
) -> (ReproductionStats, Vec<BirthRecord>) {
    let mut stats = ReproductionStats::default();
    let mut births: Vec<BirthRecord> = Vec::new();
    let candidates = population.ids();
    // 活体计数在循环外取一次，之后随产出递增。
    //
    // `Population::alive_count()` 是全量遍历，放在循环里就变成 O(n²)：
    // 实测 5,000 个体时繁殖阶段单 Tick 耗时 12 ms 以上，且质量校验失败
    // 的个体也会重复付这份代价。容量判定只需要当前活体总数，
    // 用累加变量即可，语义与每次重新遍历完全一致。
    let mut alive = population.alive_count() as u64;

    for id in candidates {
        // 快照亲代：后续需要可变借用种群，不能长借。
        let Some(parent_a) = population.get(id).cloned() else {
            continue;
        };
        if !parent_a.is_alive() {
            continue;
        }
        stats.considered += 1;
        if let Err(reason) = eligibility(&parent_a, params, tick) {
            stats.fail(reason);
            continue;
        }
        stats.funnel.eligible += 1;

        let sexual = parent_a.genome.modules.sexual_reproduction;
        // 阶段 1/3：有性路径必须先找到配偶；无性路径无此阶段。
        let mate = if sexual {
            let nearby = spatial.query_radius(parent_a.x, parent_a.y, params.mate_search_radius_sbl);
            stats.funnel.potential_contacts += nearby.len() as u64;
            let found = nearby
                .iter()
                .filter(|e| e.id != id)
                .filter_map(|e| population.get(e.id))
                .filter(|o| o.is_alive() && o.genome.modules.sexual_reproduction)
                .filter(|o| eligibility(o, params, tick).is_ok())
                .min_by_key(|o| o.id.raw())
                .map(|o| o.id);
            match found {
                Some(m) => Some(m),
                None => {
                    stats.fail(FailureReason::NoMate);
                    continue;
                }
            }
        } else {
            None
        };
        stats.funnel.accepted += 1;

        let parent_bsnapshot = match mate {
            Some(m) => match population.get(m) {
                Some(o) => Some(o.clone()),
                None => {
                    stats.fail(FailureReason::NoMate);
                    continue;
                }
            },
            None => None,
        };

        // 亲代投资：按 `reproductive_investment` 比例转移自身碳。
        // 容量上限会截断本胎的实际后代数，投资额必须按**实际产出数**分摊，
        // 否则超出的碳会被扣走却没有对应后代（账本看似闭合但语义错误）。
        let slots = (max_population as u64).saturating_sub(alive);
        if slots == 0 {
            stats.fail(FailureReason::CapacityReached);
            continue;
        }
        let offspring_count = (parent_a.life_history.offspring_count.max(1) as u32)
            .min(slots.min(u32::MAX as u64) as u32);
        let investment_frac = parent_a.genome.core_traits.reproductive_investment;
        let own_c = parent_a.element_c;
        // 亲代投资是碳预算的上限；`offspring_mass_fraction` 再对单后代质量做上限约束。
        // 实际投资按**实际产出数**分摊（容量上限可能截断本胎后代数），
        // 否则超出的碳会被扣走却没有对应后代（账本看似闭合但语义错误）。
        let per_child_c_budget = own_c * investment_frac / offspring_count as f64;
        let per_child_mass_cap = ecology.stoichiometry.carbon_of_total_mass(
            parent_a.phenotype.body_mass * params.offspring_mass_fraction,
        );
        let per_child_c = per_child_c_budget.min(per_child_mass_cap);
        let total_invested_c = per_child_c * offspring_count as f64;

        // 计算每个后代所需的能量储备。
        let mut produced: Vec<(GenomeV0, f64, f64, f64, f64)> = Vec::new();
        for k in 0..offspring_count {
            let genome = match &parent_bsnapshot {
                Some(b) => {
                    let mut g = recombine(&parent_a.genome, &b.genome, rng);
                    if params.mutation_enabled
                        && g.mutation_profile.enabled
                        && g.mutation_profile.mutation_rate.unwrap_or(0.0) > 0.0
                    {
                        let rate = g.mutation_profile.mutation_rate.unwrap_or(0.0);
                        let sigma = g.mutation_profile.mutation_sigma.unwrap_or(0.0);
                        stats.mutations_applied +=
                            mutate(&mut g, rate, sigma, &params.mutation_clamp, rng) as u64;
                    }
                    g
                }
                None => {
                    let mut g = parent_a.genome.clone();
                    if params.mutation_enabled
                        && g.mutation_profile.enabled
                        && g.mutation_profile.mutation_rate.unwrap_or(0.0) > 0.0
                    {
                        let rate = g.mutation_profile.mutation_rate.unwrap_or(0.0);
                        let sigma = g.mutation_profile.mutation_sigma.unwrap_or(0.0);
                        stats.mutations_applied +=
                            mutate(&mut g, rate, sigma, &params.mutation_clamp, rng) as u64;
                    }
                    g
                }
            };
            let phenotype = allometry.derive(&genome.core_traits, 1.0);
            let mass = per_child_c
                * ecology.stoichiometry.total_mass_of_carbon(1.0);
            let reserve = params.offspring_reserve_fraction_of_maintenance
                * phenotype.maintenance_e;
            // 落点：亲代周围确定性散布，落到非陆地则夹回亲代位置。
            let angle = rng.range_f64(0.0, std::f64::consts::TAU);
            let radius = rng.range_f64(0.0, params.offspring_dispersal_radius_sbl);
            let mut x = parent_a.x + radius * angle.cos();
            let mut y = parent_a.y + radius * angle.sin();
            let (max_x, max_y) = spatial.world_max();
            x = x.clamp(0.0, max_x);
            y = y.clamp(0.0, max_y);
            if !is_land_at(env, x, y) {
                x = parent_a.x;
                y = parent_a.y;
            }
            produced.push((genome, mass, reserve, x, y));
            let _ = k;
        }

        // 能量校验：亲代必须有足够储备支付全部后代的初始储备。
        let total_reserve_need: f64 = produced.iter().map(|p| p.2).sum();
        if parent_a.energy_reserve < total_reserve_need {
            stats.fail(FailureReason::InsufficientEnergy);
            continue;
        }
        // 质量校验：投资后剩余质量不得低于可存活下限。
        let remaining_c = own_c - total_invested_c;
        let floor_mass = ecology.mortality.min_viable_mass_fraction
            * parent_a.phenotype.body_mass;
        let remaining_mass = remaining_c * ecology.stoichiometry.total_mass_of_carbon(1.0);
        if remaining_mass < floor_mass {
            stats.fail(FailureReason::ParentWouldDie);
            continue;
        }

        // 后代体水来自亲代体水：按亲代当前库存分摊，绝不为零而凭空造水。
        // 水量账本（LEDGER-005）要求这一转移闭合；不足时后代体水按实际可支付量缩减。
        let child_count = produced.len() as f64;
        let water_per_child = if child_count > 0.0 {
            (parent_a.water_store / child_count).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let total_water_need = water_per_child * child_count;

        // 通过全部校验：实际扣减亲代，写入后代。
        let stoich: &Stoichiometry = &ecology.stoichiometry;
        if let Some(p) = population.get_mut(id) {
            let elements = stoich.elements_of_carbon(total_invested_c);
            p.element_c -= elements.c;
            p.element_n -= elements.n;
            p.element_p -= elements.p;
            p.energy_reserve -= total_reserve_need;
            p.water_store -= total_water_need;
            p.last_reproduction_tick = Some(tick);
            p.sync_derived(stoich, allometry);
        }
        if let Some(mid) = mate {
            if let Some(m) = population.get_mut(mid) {
                m.last_reproduction_tick = Some(tick);
            }
        }

        for (idx, (genome, mass, reserve, x, y)) in produced.into_iter().enumerate() {
            let Ok(child_id) = allocator.allocate() else {
                break;
            };
            let phenotype = allometry.derive(&genome.core_traits, 1.0);
            let genome_fingerprint = genome_hash(&genome);
            let child = Organism::new(
                child_id,
                parent_a.lineage_id,
                tick,
                x,
                y,
                mass,
                genome,
                phenotype,
                parent_a.life_history.clone(),
                time,
                stoich,
                reserve,
                water_per_child,
            );
            population.insert(child);
            // 空间索引：插入失败（越界）不应发生，坐标已钳制在界内。
            let _ = spatial.insert(child_id, x, y);
            births.push(BirthRecord {
                tick,
                child_id,
                mode: if mate.is_some() {
                    ReproductionMode::Sexual
                } else {
                    ReproductionMode::Asexual
                },
                parent_a: id,
                parent_b: mate,
                x,
                y,
                genome_hash: genome_fingerprint,
            });
            stats.offspring_count += 1;
            alive += 1;
            stats.funnel.born += 1;
            if mate.is_some() {
                stats.sexual_births += 1;
            } else {
                stats.asexual_births += 1;
            }
            let _ = idx;
        }
    }

    (stats, births)
}

/// 把即时出生转换为卵/妊娠育幼池（仅 `dev_mode.enabled` 时由世界调用）。
///
/// 子代在 `process_reproduction` 中已经获得亲代划转的物质/能量/水；
/// 这里把子代从种群与空间索引移出，原样放进育幼池，因此世界总量不变。
/// 生产者按孢子/种子口径保留即时出生，单列 `external_seed`。
pub fn defer_births_to_broods(
    population: &mut Population,
    spatial: &mut SpatialHash,
    births: Vec<BirthRecord>,
    dev: &DevModeParams,
    tick: u64,
    living_biomass_energy: f64,
) -> (Vec<BirthRecord>, Vec<Brood>, u64, u64) {
    let mut immediate = Vec::new();
    let mut broods = Vec::new();
    let mut deferred = 0u64;
    let mut external_seed = 0u64;
    for birth in births {
        let Some(parent) = population.get(birth.parent_a) else {
            immediate.push(birth);
            continue;
        };
        let is_producer = parent.trophic_mode() == TrophicMode::Producer;
        let mode = parent.genome.modules.development_mode;
        if is_producer {
            external_seed += 1;
            immediate.push(birth);
            continue;
        }
        let Some(child) = population.remove(birth.child_id) else {
            immediate.push(birth);
            continue;
        };
        spatial.remove(birth.child_id);
        let kind = match mode {
            cv_core::DevelopmentMode::Oviparity => BroodKind::Egg,
            cv_core::DevelopmentMode::Viviparity => BroodKind::Pregnancy,
        };
        let duration = match kind {
            BroodKind::Egg => dev.incubation_ticks,
            BroodKind::Pregnancy => dev.gestation_ticks,
        };
        broods.push(Brood {
            brood_id: 0,
            kind,
            parent_a: birth.parent_a,
            parent_b: birth.parent_b,
            start_tick: tick,
            due_tick: tick + duration.max(1),
            x: birth.x,
            y: birth.y,
            genomes: vec![child.genome],
            mass_c: child.element_c,
            mass_n: child.element_n,
            mass_p: child.element_p,
            // 结构能 + 储备能都进入育幼池；孵化时结构能由体质量重新体现。
            energy: child.element_c * living_biomass_energy + child.energy_reserve,
            water: child.water_store,
        });
        deferred += 1;
    }
    (immediate, broods, deferred, external_seed)
}

/// 世界坐标是否落在陆地上（用于后代落点校验）。
fn is_land_at(env: &EnvironmentField, x: f64, y: f64) -> bool {
    match env.cell_of_world(x, y) {
        Some(cell) => env.is_land_cell(cell),
        None => false,
    }
}

/// 繁殖阶段需要的随机子流 ID。Stage 1 不新增子流，复用 `Reproduction`。
pub const REPRODUCTION_STREAM: RngStreamId = RngStreamId::Reproduction;

#[cfg(test)]
mod tests {
    use super::*;
    use cv_core::{
        Archetype, GenomeDefaults, LifeHistoryParams, RngRegistry, TimeProfile,
        WorldGenerationConfig, WorldConfig,
    };

    fn env() -> EnvironmentField {
        let cfg = WorldGenerationConfig::default().with_seed(20240101);
        let generated = crate::geo::generate(&cfg, 64, 64, 20240101);
        EnvironmentField::build(
            &generated.geography,
            &crate::env::EnvironmentFieldParams::default(),
            &crate::env::InitialPools::default(),
            1_000_000.0,
            10.0,
        )
        .unwrap()
    }

    fn world_config() -> WorldConfig {
        let mut c = WorldConfig::new(20240101);
        c.map_width = 64;
        c.map_height = 64;
        c.bounds = cv_core::config::WorldBounds::from_grid(64, 64, 10.0);
        c
    }

    fn spawn(archetype: Archetype, pop: &mut Population, spatial: &mut SpatialHash, id_raw: u64, sexual: bool) {
        let defaults = GenomeDefaults::default();
        let mut genome = archetype.genome(&defaults);
        genome.modules.sexual_reproduction = sexual;
        genome.mutation_profile.enabled = true;
        let allometry = AllometryCoefficients::default();
        let phenotype = allometry.derive(&genome.core_traits, 1.0);
        let ecology = EcologyParams::default();
        let id = OrganismId::from_raw(id_raw);
        let mut o = Organism::new(
            id,
            id,
            0,
            100.0,
            100.0,
            phenotype.body_mass,
            genome,
            phenotype,
            LifeHistoryParams::default(),
            &TimeProfile::default(),
            &ecology.stoichiometry,
            5.0 * phenotype.maintenance_e,
            1.0,
        );
        // 令其立即成熟，便于测试繁殖路径。
        o.age_ticks = o.maturity_ticks;
        spatial.insert(id, o.x, o.y).unwrap();
        pop.insert(o);
    }

    fn setup() -> (Population, SpatialHash, EnvironmentField, WorldConfig) {
        let pop = Population::new();
        let cfg = world_config();
        let spatial = SpatialHash::new(10.0, cfg.bounds.width(), cfg.bounds.height());
        let env = env();
        (pop, spatial, env, cfg)
    }

    #[test]
    fn asexual_birth_produces_one_parent_and_inherited_genome() {
        let (mut pop, mut spatial, env, _cfg) = setup();
        spawn(Archetype::FastProducer, &mut pop, &mut spatial, 1, false);
        let mut allocator = OrganismIdAllocator::new(1, 0);
        let mut registry = RngRegistry::derive_all(42);
        let rng = registry.stream_mut(RngStreamId::Reproduction);
        let params = ReproductionParams::default();
        let ecology = EcologyParams::default();
        let allometry = AllometryCoefficients::default();
        let parent_genome = pop.get(OrganismId::from_raw(1)).unwrap().genome.clone();

        let (stats, births) = process_reproduction(
            &mut pop,
            &mut spatial,
            &mut allocator,
            rng,
            &env,
            &mut Ledger::new(crate::ledger::ElementTotals::new(0.0, 0.0, 0.0), 0.0),
            &params,
            &ecology,
            &allometry,
            &TimeProfile::default(),
            10,
            u32::MAX,
        );

        assert!(stats.offspring_count > 0, "应至少产出一个后代");
        let birth = &births[0];
        assert_eq!(birth.mode, ReproductionMode::Asexual);
        assert_eq!(birth.parent_b, None);
        assert_eq!(birth.parent_a, OrganismId::from_raw(1));
        assert!(pop.len() > 1, "后代应写入种群");
        // 继承可验证：后代营养级模块来自亲代，谱系归属亲代。
        let child = pop.get(birth.child_id).unwrap();
        assert_eq!(child.genome.modules.trophic_mode, parent_genome.modules.trophic_mode);
        let parent_lineage = pop.get(birth.parent_a).unwrap().lineage_id;
        assert_eq!(child.lineage_id, parent_lineage);
        assert!(stats.asexual_births > 0);
    }

    #[test]
    fn sexual_birth_has_two_distinct_parents() {
        let (mut pop, mut spatial, env, _cfg) = setup();
        spawn(Archetype::SmallConsumer, &mut pop, &mut spatial, 1, true);
        spawn(Archetype::SmallConsumer, &mut pop, &mut spatial, 2, true);
        let mut allocator = OrganismIdAllocator::new(1, 10);
        let mut registry = RngRegistry::derive_all(42);
        let rng = registry.stream_mut(RngStreamId::Reproduction);
        let params = ReproductionParams::default();
        let ecology = EcologyParams::default();
        let allometry = AllometryCoefficients::default();

        let (stats, births) = process_reproduction(
            &mut pop,
            &mut spatial,
            &mut allocator,
            rng,
            &env,
            &mut Ledger::new(crate::ledger::ElementTotals::new(0.0, 0.0, 0.0), 0.0),
            &params,
            &ecology,
            &allometry,
            &TimeProfile::default(),
            10,
            u32::MAX,
        );

        assert!(stats.sexual_births > 0, "应有有性后代");
        for b in &births {
            assert_eq!(b.mode, ReproductionMode::Sexual);
            let b_id = b.parent_b.expect("有性路径必须有第二亲代");
            assert_ne!(b.parent_a, b_id, "禁止自交");
        }
        assert!(stats.funnel.potential_contacts > 0);
    }

    #[test]
    fn no_mate_fails_instead_of_falling_back_to_asexual() {
        let (mut pop, mut spatial, env, _cfg) = setup();
        spawn(Archetype::SmallConsumer, &mut pop, &mut spatial, 1, true);
        let mut allocator = OrganismIdAllocator::new(1, 10);
        let mut registry = RngRegistry::derive_all(42);
        let rng = registry.stream_mut(RngStreamId::Reproduction);
        let params = ReproductionParams::default();
        let ecology = EcologyParams::default();
        let allometry = AllometryCoefficients::default();

        let (stats, births) = process_reproduction(
            &mut pop,
            &mut spatial,
            &mut allocator,
            rng,
            &env,
            &mut Ledger::new(crate::ledger::ElementTotals::new(0.0, 0.0, 0.0), 0.0),
            &params,
            &ecology,
            &allometry,
            &TimeProfile::default(),
            10,
            u32::MAX,
        );

        assert_eq!(stats.offspring_count, 0);
        assert!(births.is_empty());
        assert_eq!(stats.failures.get("no_mate"), Some(&1));
    }

    #[test]
    fn immature_organism_cannot_reproduce() {
        let (mut pop, mut spatial, env, _cfg) = setup();
        spawn(Archetype::FastProducer, &mut pop, &mut spatial, 1, false);
        pop.get_mut(OrganismId::from_raw(1)).unwrap().age_ticks = 0;
        let mut allocator = OrganismIdAllocator::new(1, 10);
        let mut registry = RngRegistry::derive_all(42);
        let rng = registry.stream_mut(RngStreamId::Reproduction);
        let params = ReproductionParams::default();
        let ecology = EcologyParams::default();
        let allometry = AllometryCoefficients::default();

        let (stats, _) = process_reproduction(
            &mut pop,
            &mut spatial,
            &mut allocator,
            rng,
            &env,
            &mut Ledger::new(crate::ledger::ElementTotals::new(0.0, 0.0, 0.0), 0.0),
            &params,
            &ecology,
            &allometry,
            &TimeProfile::default(),
            10,
            u32::MAX,
        );
        assert_eq!(stats.offspring_count, 0);
        assert_eq!(stats.failures.get("immature"), Some(&1));
    }

    #[test]
    fn mutation_is_deterministic_for_same_seed() {
        let base = GenomeDefaults::default();
        let g0 = Archetype::FastProducer.genome(&base);
        let run = |seed: u64| -> u64 {
            let mut g = g0.clone();
            let mut registry = RngRegistry::derive_all(seed);
            let rng = registry.stream_mut(RngStreamId::Reproduction);
            for _ in 0..20 {
                mutate(&mut g, 0.5, 0.1, &MutationClamp::default(), rng);
            }
            genome_hash(&g)
        };
        assert_eq!(run(11), run(11));
        assert_ne!(run(11), run(12), "不同种子应产生不同突变结果");
    }

    #[test]
    fn mutation_respects_bounds() {
        let base = GenomeDefaults::default();
        let mut g = Archetype::FastProducer.genome(&base);
        let clamp = MutationClamp::default();
        let mut registry = RngRegistry::derive_all(7);
        let rng = registry.stream_mut(RngStreamId::Reproduction);
        for _ in 0..200 {
            mutate(&mut g, 1.0, 5.0, &clamp, rng);
        }
        g.validate().expect("突变后基因组必须仍然合法");
        let t = &g.core_traits;
        assert!((clamp.body_scale[0]..=clamp.body_scale[1]).contains(&t.body_scale));
        assert!((clamp.maintenance_rate[0]..=clamp.maintenance_rate[1])
            .contains(&t.maintenance_rate));
        assert!((clamp.activity_power[0]..=clamp.activity_power[1]).contains(&t.activity_power));
        assert!((clamp.movement_efficiency[0]..=clamp.movement_efficiency[1])
            .contains(&t.movement_efficiency));
        assert!((clamp.perception_range[0]..=clamp.perception_range[1])
            .contains(&t.perception_range));
        assert!((clamp.water_retention[0]..=clamp.water_retention[1]).contains(&t.water_retention));
        assert!((clamp.reproductive_investment[0]..=clamp.reproductive_investment[1])
            .contains(&t.reproductive_investment));
        let opt = t.thermal_optimum.expect("原型已标定温度中心");
        assert!((clamp.thermal_optimum[0]..=clamp.thermal_optimum[1]).contains(&opt));
        let tol = t.thermal_tolerance.expect("原型已标定温度耐受");
        assert!((clamp.thermal_tolerance[0]..=clamp.thermal_tolerance[1]).contains(&tol));
    }

    #[test]
    fn reproduction_conserves_parent_and_child_carbon() {
        let (mut pop, mut spatial, env, _cfg) = setup();
        spawn(Archetype::FastProducer, &mut pop, &mut spatial, 1, false);
        let before = pop.element_totals();
        let mut allocator = OrganismIdAllocator::new(1, 10);
        let mut registry = RngRegistry::derive_all(42);
        let rng = registry.stream_mut(RngStreamId::Reproduction);
        let params = ReproductionParams::default();
        let ecology = EcologyParams::default();
        let allometry = AllometryCoefficients::default();
        process_reproduction(
            &mut pop,
            &mut spatial,
            &mut allocator,
            rng,
            &env,
            &mut Ledger::new(crate::ledger::ElementTotals::new(0.0, 0.0, 0.0), 0.0),
            &params,
            &ecology,
            &allometry,
            &TimeProfile::default(),
            10,
            u32::MAX,
        );
        let after = pop.element_totals();
        assert!(
            (before.c - after.c).abs() < 1e-9,
            "繁殖是内部转移，总碳必须守恒：{before:?} → {after:?}"
        );
        assert!((before.n - after.n).abs() < 1e-9);
        assert!((before.p - after.p).abs() < 1e-9);
    }
}
