//! 个体模型与三类功能群过程（ADR-0011 / ADR-0013）。
//!
//! 本模块定义 Stage 1 的唯一实体：`Organism`。它不是 Stage 0 的“探针”，
//! 而是会代谢、摄取、死亡的真实个体。
//!
//! ## 质量与元素的一致性
//!
//! `body_mass`（干物质总质量）**由三元素池之和定义**：
//!
//! ```text
//! body_mass = element_c + element_n + element_p
//! ```
//!
//! 三元素按固定化学计量挂钩：
//! `element_n = element_c × n_per_c`，`element_p = element_c × p_per_c`。
//! 因此**任何**增删都必须按同一比例同时作用，禁止单独改某一个——
//! 否则化学计量会被破坏，账本也会对不上。
//!
//! `body_length` 由 `body_mass` 按异速公式反解，保持与体长/质量的联动关系。
//!
//! ## 能量的记账口径
//!
//! 能量账的「期末库存」= 活体 `energy_reserve` + 活体结构能
//! （`element_c × energy_density.living_biomass`）+ 碎屑能量池。
//! 这样：
//! - 光合作用把太阳能登记为**外部输入**（唯一合法能量来源）；
//! - 摄食是活体结构能的空间转移，总量不变；
//! - 呼吸把储备搬进耗散，净值不变；
//! - 死亡把结构能按碎屑能量密度重估，差额记入耗散。

pub mod consumer;
pub mod decomposer;
pub mod mortality;
pub mod producer;

use serde::{Deserialize, Serialize};

use cv_core::hash::StableHasher;
use cv_core::{
    AllometryCoefficients, GenomeV0, LifeHistoryParams, OrganismId, PhenotypeDerived, TrophicMode,
};

use crate::env::EnvironmentField;
use crate::ledger::{ElementTotals, Ledger};

/// 化学计量比（`ecology.stoichiometry`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stoichiometry {
    /// N / C 比。
    pub n_per_c: f64,
    /// P / C 比。
    pub p_per_c: f64,
}

impl Default for Stoichiometry {
    fn default() -> Self {
        Self {
            n_per_c: 0.15,
            p_per_c: 0.02,
        }
    }
}

impl Stoichiometry {
    pub fn validate(&self) -> Result<(), String> {
        if self.n_per_c < 0.0 || self.p_per_c < 0.0 {
            return Err("化学计量比不得为负".to_string());
        }
        if self.n_per_c + self.p_per_c >= 1.0 {
            return Err("n_per_c + p_per_c 必须小于 1".to_string());
        }
        Ok(())
    }

    /// 总干物质中碳所占份额 `1 / (1 + n_per_c + p_per_c)`。
    pub fn carbon_share(&self) -> f64 {
        1.0 / (1.0 + self.n_per_c + self.p_per_c)
    }

    /// 由干物质总质量反推碳质量。
    pub fn carbon_of_total_mass(&self, mass: f64) -> f64 {
        mass * self.carbon_share()
    }

    /// 由碳质量推干物质总质量。
    pub fn total_mass_of_carbon(&self, c: f64) -> f64 {
        c * (1.0 + self.n_per_c + self.p_per_c)
    }

    /// 由碳质量构造三元素分账。
    pub fn elements_of_carbon(&self, c: f64) -> ElementTotals {
        ElementTotals::new(c, c * self.n_per_c, c * self.p_per_c)
    }
}

/// 能量密度（`ecology.energy_density`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EnergyDensity {
    /// 活体组织单位碳对应的能量。
    pub living_biomass: f64,
    /// 碎屑单位碳对应的能量。
    pub detritus: f64,
}

impl Default for EnergyDensity {
    fn default() -> Self {
        Self {
            living_biomass: 50.0,
            detritus: 35.0,
        }
    }
}

impl EnergyDensity {
    pub fn validate(&self) -> Result<(), String> {
        if self.living_biomass <= 0.0 || self.detritus <= 0.0 {
            return Err("能量密度必须为正".to_string());
        }
        if self.detritus > self.living_biomass {
            return Err("碎屑能量密度不得高于活体".to_string());
        }
        Ok(())
    }
}

/// 生产者固碳参数（`ecology.producer`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProducerParams {
    /// 每 Tick 单位自身碳质量的最大固碳量。
    pub specific_fixation_per_tick: f64,
    /// 水分因子的下限（避免完全归零）。
    pub min_water_factor: f64,
    /// 光照半饱和常数。
    pub light_half_saturation: f64,
    /// 单位固定碳所对应的太阳能输入相对活体结构能的倍数（>1 才有净能量盈余）。
    pub solar_energy_multiplier: f64,
}

impl Default for ProducerParams {
    fn default() -> Self {
        Self {
            specific_fixation_per_tick: 0.01,
            min_water_factor: 0.05,
            light_half_saturation: 0.3,
            solar_energy_multiplier: 3.0,
        }
    }
}

impl ProducerParams {
    pub fn validate(&self) -> Result<(), String> {
        if self.specific_fixation_per_tick < 0.0 {
            return Err("specific_fixation_per_tick 不得为负".to_string());
        }
        if self.light_half_saturation <= 0.0 {
            return Err("light_half_saturation 必须为正".to_string());
        }
        if !(0.0..=1.0).contains(&self.min_water_factor) {
            return Err("min_water_factor 必须在 0–1".to_string());
        }
        if self.solar_energy_multiplier < 1.0 || !self.solar_energy_multiplier.is_finite() {
            return Err("solar_energy_multiplier 必须 ≥ 1".to_string());
        }
        Ok(())
    }
}

/// 消费者摄食参数（`ecology.consumer`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ConsumerParams {
    /// 摄入碳中真正被同化为自身组织的比例，其余作为消化损失处理。
    pub assimilation_efficiency: f64,
    /// 消化损失中进入能量储备的份额，其余进入同格碎屑池
    /// （`config/stage1_baseline.md` §5.5）。
    #[serde(default = "default_reserve_share_of_digestive_loss")]
    pub reserve_share_of_digestive_loss: f64,
    /// 单次摄食最多带走猎物碳质量的比例。
    pub max_prey_mass_fraction_per_tick: f64,
    pub min_prey_mass: f64,
}

fn default_reserve_share_of_digestive_loss() -> f64 {
    0.5
}

impl Default for ConsumerParams {
    fn default() -> Self {
        Self {
            assimilation_efficiency: 0.6,
            reserve_share_of_digestive_loss: default_reserve_share_of_digestive_loss(),
            max_prey_mass_fraction_per_tick: 0.25,
            min_prey_mass: 0.01,
        }
    }
}

impl ConsumerParams {
    pub fn validate(&self) -> Result<(), String> {
        if !(0.0..=1.0).contains(&self.assimilation_efficiency) {
            return Err("assimilation_efficiency 必须在 0–1".to_string());
        }
        if !(0.0..=1.0).contains(&self.reserve_share_of_digestive_loss) {
            return Err("reserve_share_of_digestive_loss 必须在 0–1".to_string());
        }
        if !(0.0..=1.0).contains(&self.max_prey_mass_fraction_per_tick)
            || self.max_prey_mass_fraction_per_tick <= 0.0
        {
            return Err("max_prey_mass_fraction_per_tick 必须在 (0,1]".to_string());
        }
        if self.min_prey_mass < 0.0 {
            return Err("min_prey_mass 不得为负".to_string());
        }
        Ok(())
    }
}

/// 分解者参数（`ecology.decomposer`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DecomposerParams {
    /// 摄入碎屑碳中同化为自身组织的比例，其余矿化回可利用 N/P 与大气碳。
    pub assimilation_efficiency: f64,
    pub max_detritus_fraction_per_tick: f64,
    pub min_detritus_mass: f64,
}

impl Default for DecomposerParams {
    fn default() -> Self {
        Self {
            assimilation_efficiency: 0.3,
            max_detritus_fraction_per_tick: 0.2,
            min_detritus_mass: 0.001,
        }
    }
}

impl DecomposerParams {
    pub fn validate(&self) -> Result<(), String> {
        if !(0.0..=1.0).contains(&self.assimilation_efficiency) {
            return Err("assimilation_efficiency 必须在 0–1".to_string());
        }
        if !(0.0..=1.0).contains(&self.max_detritus_fraction_per_tick)
            || self.max_detritus_fraction_per_tick <= 0.0
        {
            return Err("max_detritus_fraction_per_tick 必须在 (0,1]".to_string());
        }
        if self.min_detritus_mass < 0.0 {
            return Err("min_detritus_mass 不得为负".to_string());
        }
        Ok(())
    }
}

/// 能量储备参数（`ecology.reserve`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ReserveParams {
    pub storage_efficiency: f64,
    pub starting_fraction_of_maintenance: f64,
    pub max_fraction_of_maintenance: f64,
}

impl Default for ReserveParams {
    fn default() -> Self {
        Self {
            storage_efficiency: 0.8,
            starting_fraction_of_maintenance: 5.0,
            max_fraction_of_maintenance: 200.0,
        }
    }
}

impl ReserveParams {
    pub fn validate(&self) -> Result<(), String> {
        if !(0.0..=1.0).contains(&self.storage_efficiency) {
            return Err("storage_efficiency 必须在 0–1".to_string());
        }
        if self.starting_fraction_of_maintenance <= 0.0 {
            return Err("starting_fraction_of_maintenance 必须为正".to_string());
        }
        if self.max_fraction_of_maintenance < self.starting_fraction_of_maintenance {
            return Err("最大储备不得低于初始储备".to_string());
        }
        Ok(())
    }
}

/// 死亡参数（`ecology.mortality`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MortalityParams {
    pub starvation_health_loss_per_tick: f64,
    pub health_recovery_per_tick: f64,
    pub min_viable_mass_fraction: f64,
    pub death_energy_dissipation_ratio: f64,
}

impl Default for MortalityParams {
    fn default() -> Self {
        Self {
            starvation_health_loss_per_tick: 0.05,
            health_recovery_per_tick: 0.02,
            min_viable_mass_fraction: 0.25,
            death_energy_dissipation_ratio: 1.0,
        }
    }
}

impl MortalityParams {
    pub fn validate(&self) -> Result<(), String> {
        if !(0.0..=1.0).contains(&self.min_viable_mass_fraction) {
            return Err("min_viable_mass_fraction 必须在 0–1".to_string());
        }
        if self.starvation_health_loss_per_tick < 0.0 || self.health_recovery_per_tick < 0.0 {
            return Err("健康度变化率不得为负".to_string());
        }
        Ok(())
    }
}

/// 全部生态过程参数的集合。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EcologyParams {
    pub stoichiometry: Stoichiometry,
    pub energy_density: EnergyDensity,
    pub producer: ProducerParams,
    pub consumer: ConsumerParams,
    pub decomposer: DecomposerParams,
    pub reserve: ReserveParams,
    pub mortality: MortalityParams,
}

impl Default for EcologyParams {
    fn default() -> Self {
        Self {
            stoichiometry: Stoichiometry::default(),
            energy_density: EnergyDensity::default(),
            producer: ProducerParams::default(),
            consumer: ConsumerParams::default(),
            decomposer: DecomposerParams::default(),
            reserve: ReserveParams::default(),
            mortality: MortalityParams::default(),
        }
    }
}

impl EcologyParams {
    pub fn validate(&self) -> Result<(), String> {
        self.stoichiometry.validate()?;
        self.energy_density.validate()?;
        self.producer.validate()?;
        self.consumer.validate()?;
        self.decomposer.validate()?;
        self.reserve.validate()?;
        self.mortality.validate()
    }
}

/// 个体状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganismState {
    Alive,
    Dead,
}

impl OrganismState {
    pub fn code(self) -> u8 {
        match self {
            OrganismState::Alive => 0,
            OrganismState::Dead => 1,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => OrganismState::Alive,
            1 => OrganismState::Dead,
            _ => return None,
        })
    }
}

/// 个体。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Organism {
    pub id: OrganismId,
    /// 谱系标识：与 `id` 相同者视为新谱系根。
    pub lineage_id: OrganismId,
    pub state: OrganismState,
    pub birth_tick: u64,
    pub x: f64,
    pub y: f64,
    /// 体长（SBL），由质量反解。
    pub body_length: f64,
    /// 干物质总质量 = `element_c + element_n + element_p`。
    pub body_mass: f64,
    pub element_c: f64,
    pub element_n: f64,
    pub element_p: f64,
    pub energy_reserve: f64,
    pub water_store: f64,
    pub age_ticks: u64,
    /// 健康度 [0,1]。
    pub health: f64,
    pub genome: GenomeV0,
    /// 基因组满质量时的表现型（维持代谢与目标质量的基准）。
    pub phenotype: PhenotypeDerived,
    pub life_history: LifeHistoryParams,
    /// 由 `life_history` + `TimeProfile` 预先折算的 Tick 阈值。
    /// 存下来是为了让快照不依赖 `TimeProfile` 的即时重算，也让死亡/繁殖判定无歧义。
    pub maturity_ticks: u64,
    pub lifespan_ticks: u64,
    pub reproduction_interval_ticks: u64,
    pub last_reproduction_tick: Option<u64>,
    pub death_tick: Option<u64>,
    /// 效用行为状态（Stage 3）；未启用行为时保持默认。
    #[serde(default)]
    pub behavior: crate::behavior::BehaviorState,
    /// 版本化社会性状（Stage 5A）；旧快照缺失时为全 0 占位（社会默认关闭）。
    #[serde(default)]
    pub social: crate::social::SocialTraitProfile,
}

impl Organism {
    /// 新建一个满质量个体。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: OrganismId,
        lineage_id: OrganismId,
        birth_tick: u64,
        x: f64,
        y: f64,
        dry_mass: f64,
        genome: GenomeV0,
        phenotype: PhenotypeDerived,
        life_history: LifeHistoryParams,
        time: &cv_core::TimeProfile,
        stoich: &Stoichiometry,
        reserve: f64,
        water_store: f64,
    ) -> Self {
        let elements = stoich.elements_of_carbon(stoich.carbon_of_total_mass(dry_mass));
        let mut o = Self {
            id,
            lineage_id,
            state: OrganismState::Alive,
            birth_tick,
            x,
            y,
            body_length: phenotype.body_length,
            body_mass: 0.0,
            element_c: elements.c,
            element_n: elements.n,
            element_p: elements.p,
            energy_reserve: reserve.max(0.0),
            water_store: water_store.max(0.0),
            age_ticks: 0,
            health: 1.0,
            genome,
            phenotype,
            maturity_ticks: life_history.maturity_ticks(time),
            lifespan_ticks: life_history.lifespan_ticks(time),
            reproduction_interval_ticks: life_history.reproduction_interval_ticks(time),
            life_history,
            last_reproduction_tick: None,
            death_tick: None,
            behavior: crate::behavior::BehaviorState::default(),
            social: crate::social::SocialTraitProfile::default(),
        };
        o.sync_derived(stoich, &AllometryCoefficients::default());
        o
    }

    /// 重算 `body_mass` 与 `body_length`，保持与元素池、异速公式一致。
    pub fn sync_derived(&mut self, _stoich: &Stoichiometry, allometry: &AllometryCoefficients) {
        self.body_mass = self.element_c + self.element_n + self.element_p;
        if self.body_mass > 0.0 && allometry.mass_coefficient > 0.0 {
            let length = (self.body_mass / allometry.mass_coefficient)
                .powf(1.0 / allometry.mass_exponent);
            self.body_length = length;
        } else {
            self.body_length = 0.0;
        }
    }

    pub fn is_alive(&self) -> bool {
        self.state == OrganismState::Alive
    }

    pub fn trophic_mode(&self) -> TrophicMode {
        self.genome.modules.trophic_mode
    }

    /// 结构能（活体组织含能），用于能量账。
    pub fn structural_energy(&self, density: &EnergyDensity) -> f64 {
        self.element_c * density.living_biomass
    }

    /// 实际质量相对基因组目标质量的比例，用于缩放维持代谢。
    pub fn mass_scale(&self) -> f64 {
        if self.phenotype.body_mass > 0.0 {
            self.body_mass / self.phenotype.body_mass
        } else {
            0.0
        }
    }

    /// 储备上限。`max_fraction_of_maintenance` 为 `ReserveParams` 的对应项。
    pub fn reserve_cap(&self, max_fraction_of_maintenance: f64) -> f64 {
        max_fraction_of_maintenance * self.phenotype.maintenance_e
    }

    /// 向能量储备注入 `amount`，返回超出上限而未被接受的部分。
    ///
    /// 调用方必须把返回值记入能量耗散——超限部分是真实发生的能量流出，
    /// 静默丢弃会让能量账出现正残差。
    pub fn add_energy_reserve(&mut self, amount: f64, max_fraction_of_maintenance: f64) -> f64 {
        if amount <= 0.0 {
            return 0.0;
        }
        let room = (self.reserve_cap(max_fraction_of_maintenance) - self.energy_reserve).max(0.0);
        let accepted = amount.min(room);
        self.energy_reserve += accepted;
        amount - accepted
    }

    /// 状态指纹，用于世界哈希。
    pub fn state_hash(&self, h: &mut StableHasher) {
        h.write_u64(self.id.raw());
        h.write_u64(self.lineage_id.raw());
        h.write_byte(self.state.code());
        h.write_u64(self.birth_tick);
        h.write_f64(self.x);
        h.write_f64(self.y);
        h.write_f64(self.body_length);
        h.write_f64(self.body_mass);
        h.write_f64(self.element_c);
        h.write_f64(self.element_n);
        h.write_f64(self.element_p);
        h.write_f64(self.energy_reserve);
        h.write_f64(self.water_store);
        h.write_u64(self.age_ticks);
        h.write_f64(self.health);
        h.write_u64(self.last_reproduction_tick.unwrap_or(u64::MAX));
        h.write_u64(self.death_tick.unwrap_or(u64::MAX));
        self.behavior.state_hash(h);
        self.social.state_hash(h);
        write_genome_hash(h, &self.genome);
    }
}

/// Genome 的状态哈希（字段级）。
pub fn write_genome_hash(h: &mut StableHasher, g: &GenomeV0) {
    h.write_u32(g.genome_version as u32);
    let t = &g.core_traits;
    h.write_f64(t.body_scale);
    h.write_f64(t.maintenance_rate);
    h.write_f64(t.activity_power);
    h.write_f64(t.movement_efficiency);
    h.write_f64(t.perception_range);
    h.write_f64(t.water_retention);
    h.write_f64(t.thermal_optimum.unwrap_or(f64::NAN));
    h.write_f64(t.thermal_tolerance.unwrap_or(f64::NAN));
    h.write_f64(t.reproductive_investment);
    h.write_byte(match g.modules.trophic_mode {
        TrophicMode::Producer => 0,
        TrophicMode::Consumer => 1,
        TrophicMode::Decomposer => 2,
    });
    h.write_byte(u8::from(g.modules.motile));
    h.write_byte(u8::from(g.modules.sexual_reproduction));
    h.write_byte(u8::from(g.modules.detritus_processing));
    h.write_byte(u8::from(g.modules.photosynthesis));
    h.write_byte(g.modules.development_mode.code());
    h.write_f64(g.mutation_profile.mutation_rate.unwrap_or(f64::NAN));
    h.write_f64(g.mutation_profile.mutation_sigma.unwrap_or(f64::NAN));
    h.write_f64(g.mutation_profile.large_mutation_multiplier);
    h.write_byte(u8::from(g.mutation_profile.enabled));
}

/// 温度适宜因子：以 `thermal_optimum` 为中心的高斯型响应。
///
/// 未标定（`None`）时按 1.0 处理，但调用方必须在报告中标注为待校准。
pub fn thermal_factor(genome: &GenomeV0, temperature: f64) -> f64 {
    match (
        genome.core_traits.thermal_optimum,
        genome.core_traits.thermal_tolerance,
    ) {
        (Some(opt), Some(tol)) if tol > 0.0 => {
            let z = (temperature - opt) / tol;
            (-(z * z)).exp()
        }
        _ => 1.0,
    }
}

/// 水分适宜因子。
pub fn water_factor(genome: &GenomeV0, moisture: f64) -> f64 {
    let retention = genome.core_traits.water_retention.clamp(0.0, 1.0);
    (moisture * (0.3 + 0.7 * retention)).clamp(0.0, 1.0)
}

/// 综合环境适宜度（用于维持代谢缩放）。
pub fn environment_factor(genome: &GenomeV0, temperature: f64, moisture: f64) -> f64 {
    (thermal_factor(genome, temperature) * water_factor(genome, moisture)).clamp(0.0, 1.0)
}

/// 单个个体的过程结果，用于累计统计与事件记录。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProcessOutcome {
    /// 本 Tick 固定的碳（生产者）。
    pub fixed_carbon: f64,
    /// 本 Tick 摄取的碳（消费者/分解者）。
    pub ingested_carbon: f64,
    /// 本 Tick 呼吸耗散的能量。
    pub respired_energy: f64,
    /// 是否因资源不足进入饥饿状态。
    pub starved: bool,
}

/// 生态过程的执行上下文。
pub struct ProcessContext<'a> {
    pub env: &'a mut EnvironmentField,
    pub ledger: &'a mut Ledger,
    pub params: &'a EcologyParams,
    pub allometry: &'a AllometryCoefficients,
}

/// 活体个体集合（按 ID 升序，遍历顺序确定）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Population {
    organisms: std::collections::BTreeMap<u64, Organism>,
}

impl Population {
    pub fn new() -> Self {
        Self {
            organisms: std::collections::BTreeMap::new(),
        }
    }

    pub fn insert(&mut self, organism: Organism) {
        self.organisms.insert(organism.id.raw(), organism);
    }

    pub fn get(&self, id: OrganismId) -> Option<&Organism> {
        self.organisms.get(&id.raw())
    }

    pub fn get_mut(&mut self, id: OrganismId) -> Option<&mut Organism> {
        self.organisms.get_mut(&id.raw())
    }

    pub fn remove(&mut self, id: OrganismId) -> Option<Organism> {
        self.organisms.remove(&id.raw())
    }

    pub fn len(&self) -> usize {
        self.organisms.len()
    }

    /// 活体数量。
    ///
    /// `World::run_life` 在死亡阶段结束后会把尸体从集合中删除，因此正常
    /// 推进后 `len() == alive_count()`；保留本方法是因为单独调用
    /// `process_mortality`（单元测试、诊断）时集合里仍可能留有尸体。
    pub fn alive_count(&self) -> usize {
        self.organisms.values().filter(|o| o.is_alive()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.organisms.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Organism> {
        self.organisms.values()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Organism> {
        self.organisms.values_mut()
    }

    /// ID 升序快照（迭代期间需要修改集合时使用）。
    pub fn ids(&self) -> Vec<OrganismId> {
        self.organisms.values().map(|o| o.id).collect()
    }

    /// 各类功能群计数（只计活体）。
    pub fn counts_by_trophic_mode(&self) -> (usize, usize, usize) {
        let mut p = 0;
        let mut c = 0;
        let mut d = 0;
        for o in self.organisms.values().filter(|o| o.is_alive()) {
            match o.trophic_mode() {
                TrophicMode::Producer => p += 1,
                TrophicMode::Consumer => c += 1,
                TrophicMode::Decomposer => d += 1,
            }
        }
        (p, c, d)
    }

    /// 活体三元素合计。
    pub fn element_totals(&self) -> ElementTotals {
        let mut t = ElementTotals::default();
        for o in self.organisms.values() {
            t.c += o.element_c;
            t.n += o.element_n;
            t.p += o.element_p;
        }
        t
    }

    /// 活体能量储备合计。
    pub fn energy_reserve_total(&self) -> f64 {
        self.organisms.values().map(|o| o.energy_reserve).sum()
    }

    /// 全部个体体水合计（WU），用于水量账本（与干物质分账）。
    pub fn water_total(&self) -> f64 {
        self.organisms.values().map(|o| o.water_store).sum()
    }

    /// 活体结构能合计。
    pub fn structural_energy_total(&self, density: &EnergyDensity) -> f64 {
        self.organisms
            .values()
            .map(|o| o.structural_energy(density))
            .sum()
    }

    /// 整体状态指纹。
    pub fn state_hash(&self) -> u64 {
        let mut h = StableHasher::new().domain("cv.life.population");
        h.write_u32(self.organisms.len() as u32);
        for o in self.organisms.values() {
            o.state_hash(&mut h);
        }
        h.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::{EnvironmentField, EnvironmentFieldParams, InitialPools};
    use cv_core::{Archetype, GenomeDefaults};

    fn stoich() -> Stoichiometry {
        Stoichiometry::default()
    }

    fn organism(archetype: Archetype, seq: u32) -> Organism {
        let allometry = AllometryCoefficients::default();
        let defaults = GenomeDefaults::default();
        let genome = archetype.genome(&defaults);
        let phenotype = allometry.derive(&genome.core_traits, 1.0);
        Organism::new(
            OrganismId::compose(1, 0, seq),
            OrganismId::compose(1, 0, seq),
            0,
            100.0,
            100.0,
            phenotype.body_mass,
            genome,
            phenotype,
            LifeHistoryParams::default(),
            &cv_core::TimeProfile::default(),
            &stoich(),
            10.0,
            1.0,
        )
    }

    #[test]
    fn mass_equals_sum_of_elements() {
        let o = organism(Archetype::SmallConsumer, 1);
        let sum = o.element_c + o.element_n + o.element_p;
        assert!((o.body_mass - sum).abs() < 1e-9);
        assert!(o.body_mass > 0.0);
        assert!(o.body_length > 0.0);
    }

    #[test]
    fn stoichiometry_roundtrip() {
        let s = stoich();
        let c = s.carbon_of_total_mass(100.0);
        let m = s.total_mass_of_carbon(c);
        assert!((m - 100.0).abs() < 1e-9);
        let e = s.elements_of_carbon(c);
        assert!((e.n / e.c - s.n_per_c).abs() < 1e-12);
    }

    #[test]
    fn thermal_response_peaks_at_optimum() {
        let genome = Archetype::FastProducer.genome(&GenomeDefaults::default());
        let at_opt = thermal_factor(&genome, 1.0);
        let far = thermal_factor(&genome, 2.0);
        assert!((at_opt - 1.0).abs() < 1e-9);
        assert!(far < at_opt);
        assert!(far > 0.0);
    }

    #[test]
    fn population_totals_consistent() {
        let mut pop = Population::new();
        for i in 0..5u32 {
            pop.insert(organism(Archetype::FastProducer, i));
        }
        assert_eq!(pop.len(), 5);
        let totals = pop.element_totals();
        let mass: f64 = pop.iter().map(|o| o.body_mass).sum();
        assert!((totals.c + totals.n + totals.p - mass).abs() < 1e-9);
        assert_eq!(pop.counts_by_trophic_mode(), (5, 0, 0));
    }

    #[test]
    fn environment_field_lookup_by_world_coords() {
        let cfg = cv_core::WorldGenerationConfig::default().with_seed(12345);
        let geo = crate::geo::generate(&cfg, 128, 128, 12345).geography;
        let field = EnvironmentField::build(
            &geo,
            &EnvironmentFieldParams::default(),
            &InitialPools::default(),
            1000.0,
            10.0,
        )
        .unwrap();
        assert_eq!(field.cell_of_world(5.0, 5.0), Some(0));
        assert_eq!(field.cell_of_world(-1.0, 5.0), None);
        assert_eq!(field.cell_of_world(1e9, 5.0), None);
    }
}
