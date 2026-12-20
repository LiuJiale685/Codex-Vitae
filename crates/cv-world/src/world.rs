//! 世界状态与确定性推进（技术架构 §6.1、§6.3）。
//!
//! 状态分层（PRD §5.2）：
//! - **静态/缓变地理**：`Geography`，初始化生成后不再逐 Tick 改变。
//! - **全局配置**：`WorldConfig`，不在每个格子里复制。
//! - **运行态**：Tick 计数、RNG 子流、ID 分配器、被测实体位置。
//! - **派生缓存**：`SpatialHash`，可由实体列表重建，不进入快照。
//!
//! Stage 0 的“实体”是**显式的空间索引验证探针**，不是模拟生命：
//! 它们不会代谢、不会繁殖、不会被生成，只能通过显式 API 创建。
//! 这样既能真实验证空间索引与快照重建，又不会伪造生态行为。

use std::collections::BTreeMap;

use cv_core::hash::StableHasher;
use cv_core::{
    AllometryCoefficients, ArchetypeMix, GenomeDefaults, GenomeV0, LifeHistoryParams,
    OrganismId, OrganismIdAllocator, RngRegistry, RngStreamId, WorldConfig,
};

use crate::archive::{Archive, DeathCauseCategory, OriginType};
use crate::env::{EnvironmentField, EnvironmentFieldParams, InitialPools};
use crate::event::{EventKind, EventLog, Fact};
use crate::geo::{self, Geography, TerrainType};
use crate::identity::{IdentityError, IdentityRegistry, NamingRule};
use crate::ledger::{ElementTotals, Ledger, LedgerBalance, LedgerPolicy};
use crate::life::{
    consumer, decomposer, mortality, producer, EcologyParams, Organism, Population,
};
use crate::reproduction::{self, BirthRecord, ReproductionParams, ReproductionStats};
use crate::scheduler::{AdvanceOutcome, TickPhase, TickScheduler};
use crate::spatial::{SpatialEntry, SpatialHash};

/// 显式登记的观察探针实体（Stage 0 仅用于空间索引验证）。
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeEntity {
    pub id: OrganismId,
    pub x: f64,
    pub y: f64,
    /// 创建时的世界 Tick，用于验证“身份不随时间漂移”。
    pub spawned_at_tick: u64,
    /// Genome v0 骨架。Stage 0 只保存，不表达、不突变。
    pub genome: GenomeV0,
}

/// 单个 Tick 的推进日志（轻量，用于确定性核验与报告）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickRecord {
    pub tick: u64,
    /// 该 Tick 结束时计算的滚动指纹。
    pub rollup_hash: u64,
    /// 该 Tick 内发生的实体变更数量（Stage 0 恒为 0，除非显式插入/移除）。
    pub entity_changes: u32,
}

/// 世界。
#[derive(Debug, Clone)]
pub struct World {
    config: WorldConfig,
    geography: Geography,
    rng: RngRegistry,
    allocator: OrganismIdAllocator,
    /// 当前 Tick（已完成推进的 Tick 数）。
    tick: u64,
    /// 探针实体，按 ID 升序保存，保证遍历顺序确定。
    probes: BTreeMap<u64, ProbeEntity>,
    /// 派生缓存，不持久化。
    spatial: SpatialHash,
    scheduler: TickScheduler,
    /// 生态实体（Stage 1 起为真实个体）。
    organisms: Population,
    /// 环境场：静态派生量 + 逐格资源池。
    environment: EnvironmentField,
    /// 环境场构建参数（快照与重建需要，缺它会静默回落默认值）。
    environment_params: crate::env::EnvironmentFieldParams,
    /// 物质与能量账本。
    ledger: Ledger,
    /// 生态参数（含化学计量、能量密度、各功能群系数）。
    ecology: EcologyParams,
    /// 异速系数。
    allometry: AllometryCoefficients,
    /// 繁殖参数。
    reproduction: ReproductionParams,
    /// 生活史参数（LIFE-001~004）。播种与 `--load-population` 共用。
    life_history: LifeHistoryParams,
    /// 待校准基因参数（GEN-007/008/010/011）。
    genome_defaults: GenomeDefaults,
    /// 初始种群原型配比（POP-002）。
    archetype_mix: [ArchetypeMix; 5],
    /// 账本门禁策略。
    ledger_policy: LedgerPolicy,
    /// 外部背景补给（安全网）。默认关闭，开启后全部投放量登记为外部输入。
    safety_net: crate::env::SafetyNetParams,
    /// 动态环境参数总成（diel/season/weather/water）。
    dynamics: crate::env::DynamicsParams,
    /// 效用行为参数（Stage 3）。
    behavior: crate::behavior::BehaviorParams,
    /// 当前行为窗口与最近完成窗口。
    behavior_window: crate::behavior::BehaviorWindow,
    last_behavior_window: Option<crate::behavior::BehaviorWindow>,
    /// 发育模式参数（卵生/胎生）。
    dev_mode: crate::reproduction::DevModeParams,
    /// 育幼池（卵/妊娠）。
    broods: crate::reproduction::BroodPools,
    /// R1 漏斗窗口。
    funnel_window: crate::reproduction::FunnelWindow,
    last_funnel_window: Option<crate::reproduction::FunnelWindow>,
    funnel_window_ticks: u64,
    funnel_min_sample_size: u64,
    /// 区域灾害状态与参数（Stage 3）。
    disaster: crate::disaster::DisasterState,
    disaster_params: crate::disaster::DisasterParams,
    /// 世界播报（由事件日志幂等派生）。
    broadcasts: crate::event::BroadcastLog,
    /// 天气场（区域级，进快照）。
    weather: crate::weather::WeatherField,
    /// 水量状态（区域水汽 + 通量累计，进快照）。
    water: crate::water::WaterState,
    /// 活体容量上限（POP-001 硬上限）。`u32::MAX` 表示不限制。
    ///
    /// 该值来自基线配置的 `population.max_count`。历史实现只解析、不执行，
    /// 导致活体从 500 一路涨到 4,992 仍在增长，单 Tick 成本升到 59 ms
    /// （PERF-001 实测掉到 30 Tick/s）。容量上限必须在繁殖阶段真正生效。
    max_population: u32,
    /// 本 Tick 的繁殖统计（供报告读取）。
    last_reproduction: Option<ReproductionStats>,
    /// 累计出生记录（Stage 1 只保留最近若干，完整档案在 `archive` 中）。
    recent_births: Vec<BirthRecord>,
    /// 个体档案与谱系 DAG。
    archive: Archive,
    /// 展示名 / 名称历史 / 关注 / 收藏（Stage 2，PED-P1-01/02）。
    ///
    /// 不参与模拟结算，也不进入 `full_state_hash`：它是玩家视角的元数据，
    /// 由快照的 `identity` 段单独持久化（ADR-0023）。
    identity: IdentityRegistry,
    /// 只读附身注册表与决策证据缓冲（Stage 4）。
    ///
    /// 与 `identity` 同型：纯观察元数据，**不进入** `full_state_hash`，
    /// 由快照的独立 `possession` 段持久化（ADR-0031/0032）。
    possession: crate::possession::PossessionState,
    /// 社会生态状态（Stage 5A）：关系事实表 + 窗口 + ID 分配器。
    ///
    /// 与 `identity`/`possession` 相反：社会关系是**模拟状态**，必须进入
    /// `full_state_hash`、快照 v6 与分支（ADR-0033/0034）。
    social: crate::social::SocialState,
    /// 事件日志（有界，累计计数单独维护）。
    events: EventLog,
    /// 每个 Tick 结算的账本快照，用于实时监测与验收。
    last_balance: Option<LedgerBalance>,
    /// 最近一次账本相对残差超阈值的 Tick（应为空）。
    ledger_violations: Vec<u64>,
    /// 滚动指纹链：把每个 Tick 的指纹串联，任何一处差异都会导致最终值不同。
    rollup_chain: u64,
    /// 最近若干 Tick 的记录（有界，避免内存增长）。
    recent_ticks: Vec<TickRecord>,
    /// 累计执行 Tick 数（与 tick 相同，单独保存以便快照校验）。
    ticks_executed: u64,
}

/// 创建世界的选项。
#[derive(Debug, Clone)]
pub struct WorldBuildOptions {
    pub config: WorldConfig,
    /// 是否创建探针实体（用于空间索引验证）。
    pub probe_count: u32,
    /// 初始生态个体数量（POP-002）。0 表示不播种，保持 Stage 0 语义。
    pub initial_population: u32,
    /// 生态参数（默认 `EcologyParams::default()`）。
    pub ecology: EcologyParams,
    /// 环境场参数（温度/光照/水分查表，默认 `EnvironmentFieldParams::default()`）。
    pub environment: crate::env::EnvironmentFieldParams,
    /// 异速系数（默认 `AllometryCoefficients::default()`）。
    pub allometry: AllometryCoefficients,
    /// 繁殖参数（默认 `ReproductionParams::default()`）。
    pub reproduction: ReproductionParams,
    /// 生活史参数（LIFE-001~004，播种与后代继承共用）。
    pub life_history: LifeHistoryParams,
    /// 待校准基因参数（GEN-007/008/010/011，播种时注入原型基因组）。
    pub genome_defaults: GenomeDefaults,
    /// 初始种群的原型配比（POP-002）。
    pub archetype_mix: [ArchetypeMix; 5],
    /// 账本门禁策略（阈值 / epsilon / 逐 Tick 负池检查）。
    pub ledger_policy: LedgerPolicy,
    /// 外部背景补给（安全网，默认关闭）。
    pub safety_net: crate::env::SafetyNetParams,
    /// 动态环境参数总成（diel/season/weather/water）。Stage 3 原型默认。
    pub dynamics: crate::env::DynamicsParams,
    /// 效用行为参数（默认关闭，保持 Stage 0–2 语义）。
    pub behavior: crate::behavior::BehaviorParams,
    /// 发育模式参数（默认关闭，保持即时出生语义）。
    pub dev_mode: crate::reproduction::DevModeParams,
    /// R1 漏斗窗口长度与最小样本量。
    pub funnel_window_ticks: u64,
    pub funnel_min_sample_size: u64,
    /// 灾害参数（默认关闭）。
    pub disaster: crate::disaster::DisasterParams,
    /// 是否启用动态环境（昼夜/季节/天气/水量）。默认 false，保持 Stage 0–2 语义。
    pub dynamic_environment: bool,
    /// 初始资源池分布（默认按格投放 20 N / 4 P）。
    ///
    /// 提供该入口是为了让「单一元素限制」可通过对照实验验证（TEST-004~006），
    /// 而不是只能在参数手册里声明。
    pub initial_pools: InitialPools,
    /// 初始大气碳库（碳质量单位）。
    pub atmosphere_c: f64,
    /// 活体容量上限（POP-001 硬上限）。`0` 表示不限制。
    pub max_population: u32,
    /// 命名规则（词表 + 序号位数 + 改名上限）。默认与 Stage 2 基线一致。
    pub naming_rule: NamingRule,
    /// 只读附身参数（Stage 4）。
    pub possession: crate::possession::PossessionParams,
    /// 社会生态参数（Stage 5A；默认关闭，保持 Stage 0–4 语义）。
    pub social: crate::social::SocialParams,
}

impl WorldBuildOptions {
    pub fn new(config: WorldConfig) -> Self {
        Self {
            config,
            probe_count: 0,
            initial_population: 0,
            ecology: EcologyParams::default(),
            environment: crate::env::EnvironmentFieldParams::default(),
            allometry: AllometryCoefficients::default(),
            reproduction: ReproductionParams::default(),
            life_history: LifeHistoryParams::default(),
            genome_defaults: GenomeDefaults::default(),
            archetype_mix: ArchetypeMix::defaults(),
            ledger_policy: LedgerPolicy::default(),
            safety_net: crate::env::SafetyNetParams::default(),
            dynamics: crate::env::DynamicsParams::default(),
            behavior: crate::behavior::BehaviorParams::default(),
            dev_mode: crate::reproduction::DevModeParams::default(),
            funnel_window_ticks: 1440,
            funnel_min_sample_size: 30,
            disaster: crate::disaster::DisasterParams::default(),
            dynamic_environment: false,
            initial_pools: InitialPools::default(),
            atmosphere_c: DEFAULT_ATMOSPHERE_CO2_C,
            max_population: 0,
            naming_rule: NamingRule::default(),
            possession: crate::possession::PossessionParams::default(),
            social: crate::social::SocialParams::default(),
        }
    }

    /// 设置探针数量。
    pub fn with_probe_count(mut self, count: u32) -> Self {
        self.probe_count = count;
        self
    }

    /// 设置初始生态个体数量。
    pub fn with_initial_population(mut self, count: u32) -> Self {
        self.initial_population = count;
        self
    }

    /// 覆盖生态参数。
    pub fn with_ecology(mut self, ecology: EcologyParams) -> Self {
        self.ecology = ecology;
        self
    }

    /// 覆盖异速系数。
    pub fn with_allometry(mut self, allometry: AllometryCoefficients) -> Self {
        self.allometry = allometry;
        self
    }

    /// 覆盖繁殖参数。
    pub fn with_reproduction(mut self, reproduction: ReproductionParams) -> Self {
        self.reproduction = reproduction;
        self
    }

    /// 覆盖生活史参数。
    pub fn with_life_history(mut self, life_history: LifeHistoryParams) -> Self {
        self.life_history = life_history;
        self
    }

    /// 覆盖待校准基因参数。
    pub fn with_genome_defaults(mut self, genome_defaults: GenomeDefaults) -> Self {
        self.genome_defaults = genome_defaults;
        self
    }

    /// 覆盖初始种群原型配比。
    pub fn with_archetype_mix(mut self, archetype_mix: [ArchetypeMix; 5]) -> Self {
        self.archetype_mix = archetype_mix;
        self
    }

    /// 覆盖账本门禁策略。
    pub fn with_ledger_policy(mut self, ledger_policy: LedgerPolicy) -> Self {
        self.ledger_policy = ledger_policy;
        self
    }

    /// 覆盖环境场参数。
    pub fn with_environment(mut self, environment: crate::env::EnvironmentFieldParams) -> Self {
        self.environment = environment;
        self
    }

    /// 覆盖安全网参数。
    pub fn with_safety_net(mut self, safety_net: crate::env::SafetyNetParams) -> Self {
        self.safety_net = safety_net;
        self
    }

    /// 覆盖动态环境参数（diel/season/weather/water）。
    pub fn with_dynamics(mut self, dynamics: crate::env::DynamicsParams) -> Self {
        self.dynamics = dynamics;
        self
    }

    /// 启用/禁用动态环境（昼夜、季节、天气、水量）。
    pub fn with_dynamic_environment(mut self, enabled: bool) -> Self {
        self.dynamic_environment = enabled;
        self
    }

    /// 覆盖效用行为参数（Stage 3）。
    pub fn with_behavior(mut self, behavior: crate::behavior::BehaviorParams) -> Self {
        self.behavior = behavior;
        self
    }

    /// 覆盖发育模式参数（Stage 3）。
    pub fn with_dev_mode(mut self, dev_mode: crate::reproduction::DevModeParams) -> Self {
        self.dev_mode = dev_mode;
        self
    }

    /// 覆盖 R1 漏斗窗口参数。
    pub fn with_funnel_window(mut self, window_ticks: u64, min_sample_size: u64) -> Self {
        self.funnel_window_ticks = window_ticks;
        self.funnel_min_sample_size = min_sample_size;
        self
    }

    /// 覆盖灾害参数（Stage 3）。
    pub fn with_disaster(mut self, disaster: crate::disaster::DisasterParams) -> Self {
        self.disaster = disaster;
        self
    }

    /// 覆盖初始资源池分布。
    pub fn with_initial_pools(mut self, initial_pools: InitialPools) -> Self {
        self.initial_pools = initial_pools;
        self
    }

    /// 覆盖初始大气碳库。
    pub fn with_atmosphere_c(mut self, atmosphere_c: f64) -> Self {
        self.atmosphere_c = atmosphere_c;
        self
    }

    /// 覆盖活体容量上限（0 表示不限制）。
    pub fn with_max_population(mut self, max_population: u32) -> Self {
        self.max_population = max_population;
        self
    }

    /// 覆盖命名规则（Stage 2）。
    pub fn with_naming_rule(mut self, naming_rule: NamingRule) -> Self {
        self.naming_rule = naming_rule;
        self
    }

    /// 覆盖只读附身参数（Stage 4）。
    pub fn with_possession(mut self, possession: crate::possession::PossessionParams) -> Self {
        self.possession = possession;
        self
    }

    /// 覆盖社会生态参数（Stage 5A）。
    pub fn with_social(mut self, social: crate::social::SocialParams) -> Self {
        self.social = social;
        self
    }
}

const MAX_RECENT_TICKS: usize = 256;

/// 跨 Tick 保留的出生记录上限。Stage 1 只做有界摘要，完整谱系在 `archive`。
const MAX_RECENT_BIRTHS: usize = 4096;

/// 初始大气碳库（碳质量单位）。全部外部碳输入只有一个来源：大气。
const DEFAULT_ATMOSPHERE_CO2_C: f64 = 1_000_000.0;

/// 滚动指纹链的初始值。
const INITIAL_ROLLUP: u64 = 0x0DE0_5EED_0BAD_F00D;

/// 校验原型配比：权重必须为非负有限值，且总和为正。
fn validate_archetype_mix(mix: &[ArchetypeMix; 5]) -> Result<(), String> {
    let mut sum = 0.0;
    for m in mix {
        if !(m.weight.is_finite() && m.weight >= 0.0) {
            return Err(format!("原型 {} 的权重必须为非负有限值", m.archetype.id()));
        }
        sum += m.weight;
    }
    if sum <= 0.0 {
        return Err("原型配比权重之和必须为正".to_string());
    }
    Ok(())
}

impl World {
    /// 依据配置生成世界。
    pub fn build(options: WorldBuildOptions) -> Result<Self, String> {
        let mut config = options.config;
        config.simulation_profile.dynamic_environment =
            config.simulation_profile.dynamic_environment || options.dynamic_environment;
        config.validate()?;
        options.ecology.validate()?;
        options.allometry.validate()?;
        options.reproduction.validate()?;
        options.life_history.validate()?;
        options.genome_defaults.validate()?;
        options.ledger_policy.validate()?;
        validate_archetype_mix(&options.archetype_mix)?;
        options.safety_net.validate()?;
        options.dynamics.validate()?;
        options.behavior.validate()?;
        options.dev_mode.validate()?;
        options.disaster.validate()?;
        if options.funnel_window_ticks == 0 || options.funnel_min_sample_size == 0 {
            return Err("漏斗窗口长度与最小样本量必须为正".to_string());
        }
        options.initial_pools.validate()?;
        options.naming_rule.validate()?;
        options.social.validate()?;
        if !options.atmosphere_c.is_finite() || options.atmosphere_c < 0.0 {
            return Err(format!(
                "初始大气碳库必须为非负有限值，当前 {}",
                options.atmosphere_c
            ));
        }

        let generated = geo::generate(
            &config.generation,
            config.map_width,
            config.map_height,
            config.generation.seed,
        );

        let world_namespace = OrganismIdAllocator::world_namespace_from_seed(config.seed);
        let allocator = OrganismIdAllocator::new(world_namespace, 0);
        let rng = RngRegistry::derive_all(config.seed);

        let spatial = SpatialHash::new(
            config.unit_profile.sbl_per_cell,
            config.bounds.width(),
            config.bounds.height(),
        );

        let environment_params = options.environment;
        let mut environment = EnvironmentField::build(
            &generated.geography,
            &environment_params,
            &options.initial_pools,
            options.atmosphere_c,
            config.unit_profile.sbl_per_cell,
        )?;
        let dynamics = options.dynamics;
        let weather = crate::weather::WeatherField::new(
            environment.width(),
            environment.height(),
            &dynamics.weather,
        );
        let water = if config.simulation_profile.dynamic_environment {
            let (env_w, env_h) = (environment.width(), environment.height());
            crate::water::WaterState::new(&mut environment, env_w, env_h, &dynamics.water)
        } else {
            crate::water::WaterState::default()
        };
        // 动态环境在 Tick 0 就与公式一致：否则第一个 Tick 会出现「初始静态值 → 午夜值」跳变。
        // 水汽库已由 `WaterState::new` 初始化，可在此派生空气湿度。
        if config.simulation_profile.dynamic_environment {
            let ticks_per_day = config.time_profile.ticks_per_sim_day.max(1);
            let astro = crate::env::dynamic::sample(
                0,
                ticks_per_day,
                &dynamics.diel,
                &dynamics.season,
            );
            environment.apply_weather_astronomy(0, &astro, &weather, &dynamics.weather);
            environment.update_humidity_and_moisture(
                0,
                water.vapor(),
                &dynamics.water,
                &weather,
                &dynamics.weather,
            );
        }

        let ecology = options.ecology;
        let allometry = options.allometry;
        let reproduction = options.reproduction;
        let life_history = options.life_history;
        let genome_defaults = options.genome_defaults;
        let archetype_mix = options.archetype_mix;
        let ledger_policy = options.ledger_policy;
        let safety_net = options.safety_net;
        let behavior = options.behavior;
        let dev_mode = options.dev_mode.clone();
        let funnel_window_ticks = options.funnel_window_ticks;
        let funnel_min_sample_size = options.funnel_min_sample_size;
        let disaster_params = options.disaster;
        let ledger = Ledger::new(ElementTotals::new(0.0, 0.0, 0.0), 0.0);

        let mut world = Self {
            config,
            geography: generated.geography,
            rng,
            allocator,
            tick: 0,
            probes: BTreeMap::new(),
            spatial,
            scheduler: TickScheduler::new(),
            organisms: Population::new(),
            environment,
            environment_params,
            ledger,
            ecology,
            allometry,
            reproduction,
            life_history,
            genome_defaults,
            archetype_mix,
            ledger_policy,
            safety_net,
            dynamics,
            behavior,
            behavior_window: crate::behavior::BehaviorWindow::new(0, &behavior),
            last_behavior_window: None,
            dev_mode,
            broods: crate::reproduction::BroodPools::new(),
            funnel_window: crate::reproduction::FunnelWindow::new(0, funnel_window_ticks),
            last_funnel_window: None,
            funnel_window_ticks,
            funnel_min_sample_size,
            disaster: crate::disaster::DisasterState::default(),
            disaster_params,
            broadcasts: crate::event::BroadcastLog::new(),
            weather,
            water,
            max_population: if options.max_population == 0 {
                u32::MAX
            } else {
                options.max_population
            },
            last_reproduction: None,
            recent_births: Vec::new(),
            archive: Archive::new(),
            identity: IdentityRegistry::new(options.naming_rule),
            possession: crate::possession::PossessionState::new(&options.possession),
            social: crate::social::SocialState::new(&options.social),
            events: EventLog::default(),
            last_balance: None,
            ledger_violations: Vec::new(),
            rollup_chain: INITIAL_ROLLUP,
            recent_ticks: Vec::new(),
            ticks_executed: 0,
        };

        if options.probe_count > 0 {
            world.spawn_probes(options.probe_count)?;
        }
        if options.initial_population > 0 {
            world.seed_population(options.initial_population)?;
        }
        world.reset_ledger_baseline();
        Ok(world)
    }

    /// 由快照部件组装世界（不重新生成地理）。
    ///
    /// 用途：保证快照加载不依赖当前生成算法版本，旧档在地形算法升级后仍可读取。
    pub fn from_snapshot_parts(config: WorldConfig, geography: Geography) -> Result<Self, String> {
        config.validate()?;
        if geography.width != config.map_width || geography.height != config.map_height {
            return Err(format!(
                "快照地理尺寸 {}x{} 与配置 {}x{} 不一致",
                geography.width, geography.height, config.map_width, config.map_height
            ));
        }
        let spatial = SpatialHash::new(
            config.unit_profile.sbl_per_cell,
            config.bounds.width(),
            config.bounds.height(),
        );
        let rng = RngRegistry::derive_all(config.seed);
        let world_namespace = OrganismIdAllocator::world_namespace_from_seed(config.seed);
        let width = geography.width;
        let height = geography.height;
        let environment = EnvironmentField::build(
            &geography,
            &EnvironmentFieldParams::default(),
            &InitialPools::default(),
            DEFAULT_ATMOSPHERE_CO2_C,
            config.unit_profile.sbl_per_cell,
        )?;
        Ok(Self {
            config,
            geography,
            rng,
            allocator: OrganismIdAllocator::new(world_namespace, 0),
            tick: 0,
            probes: BTreeMap::new(),
            spatial,
            scheduler: TickScheduler::new(),
            organisms: Population::new(),
            environment,
            environment_params: crate::env::EnvironmentFieldParams::default(),
            ledger: Ledger::new(ElementTotals::new(0.0, 0.0, 0.0), 0.0),
            ecology: EcologyParams::default(),
            allometry: AllometryCoefficients::default(),
            reproduction: ReproductionParams::default(),
            life_history: LifeHistoryParams::default(),
            genome_defaults: GenomeDefaults::default(),
            archetype_mix: ArchetypeMix::defaults(),
            ledger_policy: LedgerPolicy::default(),
            safety_net: crate::env::SafetyNetParams::default(),
            dynamics: crate::env::DynamicsParams::default(),
            behavior: crate::behavior::BehaviorParams::default(),
            behavior_window: crate::behavior::BehaviorWindow::new(
                0,
                &crate::behavior::BehaviorParams::default(),
            ),
            last_behavior_window: None,
            dev_mode: crate::reproduction::DevModeParams::default(),
            broods: crate::reproduction::BroodPools::new(),
            funnel_window: crate::reproduction::FunnelWindow::new(0, 1440),
            last_funnel_window: None,
            funnel_window_ticks: 1440,
            funnel_min_sample_size: 30,
            disaster: crate::disaster::DisasterState::default(),
            disaster_params: crate::disaster::DisasterParams::default(),
            broadcasts: crate::event::BroadcastLog::new(),
            weather: crate::weather::WeatherField::new(
                width,
                height,
                &crate::weather::WeatherParams::default(),
            ),
            water: crate::water::WaterState::default(),
            max_population: u32::MAX,
            last_reproduction: None,
            recent_births: Vec::new(),
            archive: Archive::new(),
            identity: IdentityRegistry::default(),
            possession: crate::possession::PossessionState::default(),
            social: crate::social::SocialState::default(),
            events: EventLog::default(),
            last_balance: None,
            ledger_violations: Vec::new(),
            rollup_chain: INITIAL_ROLLUP,
            recent_ticks: Vec::new(),
            ticks_executed: 0,
        })
    }

    pub fn config(&self) -> &WorldConfig {
        &self.config
    }

    /// 旧快照迁移完成后把配置版本字段升级为当前构建的版本。
    ///
    /// 只改版本声明，不改任何模拟参数：避免「v4 容器 + 旧 sim_version」
    /// 的存档在下次加载时被版本校验拒绝（ADR-0025）。
    pub(crate) fn adopt_current_versions(&mut self) {
        self.config.sim_version = cv_core::SIM_VERSION.to_string();
        self.config.schema_version = cv_core::SCHEMA_VERSION;
    }

    pub fn geography(&self) -> &Geography {
        &self.geography
    }

    pub fn rng(&self) -> &RngRegistry {
        &self.rng
    }

    pub fn allocator(&self) -> &OrganismIdAllocator {
        &self.allocator
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn ticks_executed(&self) -> u64 {
        self.ticks_executed
    }

    pub fn probe_count(&self) -> usize {
        self.probes.len()
    }

    pub fn probes(&self) -> impl Iterator<Item = &ProbeEntity> {
        self.probes.values()
    }

    pub fn spatial(&self) -> &SpatialHash {
        &self.spatial
    }

    pub fn scheduler(&self) -> &TickScheduler {
        &self.scheduler
    }

    pub fn scheduler_mut(&mut self) -> &mut TickScheduler {
        &mut self.scheduler
    }

    pub fn rollup_chain(&self) -> u64 {
        self.rollup_chain
    }

    pub fn organisms(&self) -> &Population {
        &self.organisms
    }

    pub fn organisms_mut(&mut self) -> &mut Population {
        &mut self.organisms
    }

    pub fn environment(&self) -> &EnvironmentField {
        &self.environment
    }

    pub fn environment_mut(&mut self) -> &mut EnvironmentField {
        &mut self.environment
    }

    /// 环境场构建参数（只读）。
    pub fn environment_params(&self) -> &crate::env::EnvironmentFieldParams {
        &self.environment_params
    }

    /// 动态环境参数总成（diel/season/weather/water）。
    pub fn dynamics_params(&self) -> &crate::env::DynamicsParams {
        &self.dynamics
    }

    /// 效用行为参数（只读）。
    pub fn behavior_params(&self) -> &crate::behavior::BehaviorParams {
        &self.behavior
    }

    /// 当前行为窗口（只读）。
    pub fn behavior_window(&self) -> &crate::behavior::BehaviorWindow {
        &self.behavior_window
    }

    /// 最近完成的行为窗口（只读）。
    pub fn last_behavior_window(&self) -> Option<&crate::behavior::BehaviorWindow> {
        self.last_behavior_window.as_ref()
    }

    /// 发育模式参数（只读）。
    pub fn dev_mode_params(&self) -> &crate::reproduction::DevModeParams {
        &self.dev_mode
    }

    /// 育幼池（只读）。
    pub fn broods(&self) -> &crate::reproduction::BroodPools {
        &self.broods
    }

    /// 当前 R1 漏斗窗口（只读）。
    pub fn funnel_window(&self) -> &crate::reproduction::FunnelWindow {
        &self.funnel_window
    }

    /// 最近完成的 R1 漏斗窗口（只读）。
    pub fn last_funnel_window(&self) -> Option<&crate::reproduction::FunnelWindow> {
        self.last_funnel_window.as_ref()
    }

    /// R1 漏斗最小样本量（只读）。
    pub fn funnel_min_sample_size(&self) -> u64 {
        self.funnel_min_sample_size
    }

    /// R1 漏斗窗口长度（只读）。
    pub fn funnel_window_ticks(&self) -> u64 {
        self.funnel_window_ticks
    }

    /// 灾害状态（只读）。
    pub fn disaster(&self) -> &crate::disaster::DisasterState {
        &self.disaster
    }

    /// 灾害参数（只读）。
    pub fn disaster_params(&self) -> &crate::disaster::DisasterParams {
        &self.disaster_params
    }

    /// 世界播报（只读）。
    pub fn broadcasts(&self) -> &crate::event::BroadcastLog {
        &self.broadcasts
    }

    /// 天气场（区域级，只读）。
    pub fn weather(&self) -> &crate::weather::WeatherField {
        &self.weather
    }

    /// 水量状态（区域水汽 + 通量累计，只读）。
    pub fn water(&self) -> &crate::water::WaterState {
        &self.water
    }

    /// 当前世界水量总量（水汽 + 土壤 + 地表 + 生物体水）。
    pub fn total_water(&self) -> f64 {
        self.water.total_vapor()
            + self.environment.total_soil_water()
            + self.environment.total_surface_water()
            + self.organisms.water_total()
            + self.broods.total_water()
    }

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    pub fn ecology_params(&self) -> &EcologyParams {
        &self.ecology
    }

    pub fn allometry(&self) -> &AllometryCoefficients {
        &self.allometry
    }

    pub fn last_balance(&self) -> Option<&LedgerBalance> {
        self.last_balance.as_ref()
    }

    pub fn reproduction_params(&self) -> &ReproductionParams {
        &self.reproduction
    }

    /// 生活史参数（只读）。
    pub fn life_history(&self) -> &LifeHistoryParams {
        &self.life_history
    }

    /// 待校准基因参数（只读）。
    pub fn genome_defaults(&self) -> &GenomeDefaults {
        &self.genome_defaults
    }

    /// 活体容量上限（`u32::MAX` 表示不限制）。
    pub fn max_population(&self) -> u32 {
        self.max_population
    }

    /// 账本门禁策略（只读）。
    pub fn ledger_policy(&self) -> &LedgerPolicy {
        &self.ledger_policy
    }

    pub fn last_reproduction(&self) -> Option<&ReproductionStats> {
        self.last_reproduction.as_ref()
    }

    /// 安全网参数（只读）。
    pub fn safety_net_params(&self) -> &crate::env::SafetyNetParams {
        &self.safety_net
    }

    /// 最近出生的后代记录（上限 `MAX_RECENT_BIRTHS`，跨 Tick 保留）。
    pub fn recent_births(&self) -> &[BirthRecord] {
        &self.recent_births
    }

    /// 个体档案与谱系（只读）。
    pub fn archive(&self) -> &Archive {
        &self.archive
    }

    /// 身份扩展状态（展示名 / 名称历史 / 关注 / 收藏，只读）。
    pub fn identity(&self) -> &IdentityRegistry {
        &self.identity
    }

    /// 只读附身注册表与决策证据缓冲（Stage 4）。
    pub fn possession(&self) -> &crate::possession::PossessionState {
        &self.possession
    }

    /// 附身参数（只读）。
    pub fn possession_params(&self) -> crate::possession::PossessionParams {
        crate::possession::PossessionParams {
            enabled: self.possession.enabled,
            evidence_capacity: self.possession.capacity,
            max_observed: self.possession.max_observed,
        }
    }

    /// 社会生态状态（只读）。
    pub fn social(&self) -> &crate::social::SocialState {
        &self.social
    }

    /// 社会生态参数（只读）。
    pub fn social_params(&self) -> crate::social::SocialParams {
        self.social.params
    }

    /// 设置只读附身对象（`None` 表示解除）。
    ///
    /// 只接受当前存活个体；该操作只改观察注册表，不写个体状态、不改变决策，
    /// 也不进入 `full_state_hash`。
    pub fn set_possession(&mut self, id: Option<OrganismId>) -> Result<(), String> {
        match id {
            Some(id) => self.possession.attach(&self.organisms, id),
            None => {
                self.possession.detach();
                Ok(())
            }
        }
    }

    /// 改名（PED-P1-01）。目标可以已死亡；`organism_id` 不变。
    ///
    /// 名称历史从出生 Tick 起算；出生档案缺失时（导入/外部实体）从 0 起算，
    /// 不猜测出生时间。
    pub fn rename_organism(
        &mut self,
        id: OrganismId,
        new_name: &str,
    ) -> Result<String, IdentityError> {
        let birth_tick = self.archive.birth(id).map(|b| b.birth_tick).unwrap_or(0);
        self.identity.rename(id, new_name, self.tick, birth_tick)
    }

    /// 关注 / 收藏（PED-P1-02）。返回操作后的状态。
    pub fn set_watched(&mut self, id: OrganismId, on: bool) -> bool {
        self.identity.set_watched(id, on)
    }

    pub fn set_favorite(&mut self, id: OrganismId, on: bool) -> bool {
        self.identity.set_favorite(id, on)
    }

    /// 某个体出生 Tick（无档案时返回 None）。
    pub fn birth_tick_of(&self, id: OrganismId) -> Option<u64> {
        self.archive.birth(id).map(|b| b.birth_tick)
    }

    /// 事件日志（只读）。
    pub fn events(&self) -> &EventLog {
        &self.events
    }

    /// 账本相对残差曾超阈值的 Tick 列表（应为空）。
    pub fn ledger_violations(&self) -> &[u64] {
        &self.ledger_violations
    }

    pub fn recent_ticks(&self) -> &[TickRecord] {
        &self.recent_ticks
    }

    /// 查询某环境格的地形。越界返回 `None`。
    pub fn terrain_at_cell(&self, x: u32, y: u32) -> Option<TerrainType> {
        if x >= self.geography.width || y >= self.geography.height {
            return None;
        }
        Some(self.geography.terrain[self.geography.idx(x, y)])
    }

    /// 把世界坐标（SBL）换算为环境格。
    pub fn cell_at_world(&self, x_sbl: f64, y_sbl: f64) -> Option<(u32, u32)> {
        if x_sbl < 0.0 || y_sbl < 0.0 {
            return None;
        }
        let cx = (x_sbl / self.config.unit_profile.sbl_per_cell).floor();
        let cy = (y_sbl / self.config.unit_profile.sbl_per_cell).floor();
        if cx >= self.config.map_width as f64 || cy >= self.config.map_height as f64 {
            return None;
        }
        Some((cx as u32, cy as u32))
    }

    /// 创建探针实体。位置由环境子流的确定性采样决定，
    /// 保证“同种子 → 同探针位置”。
    pub fn spawn_probes(&mut self, count: u32) -> Result<(), String> {
        if count == 0 {
            return Ok(());
        }
        let width_sbl = self.config.bounds.width();
        let height_sbl = self.config.bounds.height();
        for _ in 0..count {
            let id = self.allocator.allocate()?;
            // 探针只落在大陆格上，避免把空间索引验证变成“水下打点”。
            let mut placed = false;
            for _attempt in 0..64 {
                let x = self
                    .rng
                    .stream_mut(RngStreamId::Environment)
                    .range_f64(0.0, width_sbl - 1e-6);
                let y = self
                    .rng
                    .stream_mut(RngStreamId::Environment)
                    .range_f64(0.0, height_sbl - 1e-6);
                let Some((cx, cy)) = self.cell_at_world(x, y) else {
                    continue;
                };
                let terrain = self.geography.terrain[self.geography.idx(cx, cy)];
                if !terrain.is_land() {
                    continue;
                }
                self.spatial.insert(id, x, y)?;
                self.probes.insert(
                    id.raw(),
                    ProbeEntity {
                        id,
                        x,
                        y,
                        spawned_at_tick: self.tick,
                        genome: GenomeV0::default(),
                    },
                );
                placed = true;
                break;
            }
            if !placed {
                // 采样失败不能静默吞掉：说明地形/坐标映射有问题。
                return Err(format!(
                    "探针 {} 无法放置在陆地上，请检查地形生成与坐标映射",
                    id.display()
                ));
            }
        }
        Ok(())
    }

    /// 按 POP-002 配比播种初始种群。
    ///
    /// 位置由环境子流确定性采样，只落在陆地格上；同种子 → 同初始布局。
    ///
    /// ## 为什么是「局域群落」而不是全域均匀撒点
    ///
    /// 感知半径 GEN-005 默认 5 SBL，而 1 环境格 = 10 SBL（`unit_profile`）。
    /// 若把 5,000 个体均匀撒到 7,000+ 陆地格上，局部密度约 0.7 个体/格，
    /// 消费者的感知半径平均只能覆盖 0.5 个格，几乎必然找不到猎物而在几十 Tick 内
    /// 全部饿死——那是初始条件不可行，不是生态过程有问题。
    ///
    /// 因此把个体投放到若干个**斑块**（每斑块约 `PATCH_SIZE` 个体），
    /// 各功能群在同一斑块内混合，食物网在局部即可成立。
    /// 斑块中心仍由环境子流采样，因此同种子布局完全可复现。
    pub fn seed_population(&mut self, count: u32) -> Result<(), String> {
        /// 每个斑块承载的个体数（经验值：使斑块半径内的期望猎物数 > 10）。
        const PATCH_SIZE: u32 = 60;
        /// 斑块半径（SBL）。
        ///
        /// 必须与感知半径（GEN-005 默认 5 SBL）同量级：斑块内 60 个体、生产者占 40%，
        /// 半径 12 SBL 时感知圆面积（≈78 SBL²）覆盖的期望生产者数约为
        /// `60 × 0.4 × 78 / (π × 12²) ≈ 4.1`，消费者才有稳定遭遇率。
        const PATCH_RADIUS_SBL: f64 = 12.0;

        let mix = self.archetype_mix;
        let allocation = ArchetypeMix::allocate_counts(&mix, count);
        let defaults = self.genome_defaults.clone();
        let life_history = self.life_history.clone();
        let time = self.config.time_profile.clone();
        let width_sbl = self.config.bounds.width();
        let height_sbl = self.config.bounds.height();
        let patch_count = count.div_ceil(PATCH_SIZE).max(1);

        // 先采样斑块中心（只保留落在陆地上的中心）。
        let mut patch_centers: Vec<(f64, f64)> = Vec::new();
        let mut guard = 0u64;
        while (patch_centers.len() as u32) < patch_count {
            guard += 1;
            if guard > 100_000 {
                return Err("无法采样到足够的陆地斑块中心，请检查地形生成".to_string());
            }
            let x = self
                .rng
                .stream_mut(RngStreamId::Environment)
                .range_f64(0.0, width_sbl - 1e-6);
            let y = self
                .rng
                .stream_mut(RngStreamId::Environment)
                .range_f64(0.0, height_sbl - 1e-6);
            let Some((cx, cy)) = self.cell_at_world(x, y) else {
                continue;
            };
            if !self.geography.terrain[self.geography.idx(cx, cy)].is_land() {
                continue;
            }
            patch_centers.push((x, y));
        }

        let mut seq = 0u32;
        for (archetype, n) in allocation {
            for _ in 0..n {
                let genome = archetype.genome(&defaults);
                // Stage 3：按 dev_mode 配置显式开启指定原型的有性路径，
                // 不改变 Stage 1/2 默认原型（默认列表为空）。
                let mut genome = genome;
                if self.dev_mode.enabled
                    && self
                        .dev_mode
                        .sexual_archetypes
                        .iter()
                        .any(|a| a == archetype.id())
                {
                    genome.modules.sexual_reproduction = true;
                }
                if self
                    .dev_mode
                    .viviparity_archetypes
                    .iter()
                    .any(|a| a == archetype.id())
                {
                    genome.modules.development_mode = cv_core::DevelopmentMode::Viviparity;
                }
                let phenotype = self.allometry.derive(&genome.core_traits, 1.0);
                let mut placed = false;
                for attempt in 0..256 {
                    // 轮流分配到各斑块，保证每个斑块都有完整的食物网组成。
                    let (pcx, pcy) =
                        patch_centers[(seq as usize + attempt) % patch_centers.len()];
                    let x = (pcx
                        + self
                            .rng
                            .stream_mut(RngStreamId::Environment)
                            .range_f64(-PATCH_RADIUS_SBL, PATCH_RADIUS_SBL))
                    .clamp(0.0, width_sbl - 1e-6);
                    let y = (pcy
                        + self
                            .rng
                            .stream_mut(RngStreamId::Environment)
                            .range_f64(-PATCH_RADIUS_SBL, PATCH_RADIUS_SBL))
                    .clamp(0.0, height_sbl - 1e-6);
                    let Some((cx, cy)) = self.cell_at_world(x, y) else {
                        continue;
                    };
                    if !self.geography.terrain[self.geography.idx(cx, cy)].is_land() {
                        continue;
                    }
                    let reserve = self.ecology.reserve.starting_fraction_of_maintenance
                        * phenotype.maintenance_e;
                    let id = self.allocator.allocate()?;
                    let organism = Organism::new(
                        id,
                        id,
                        self.tick,
                        x,
                        y,
                        phenotype.body_mass,
                        genome,
                        phenotype,
                        life_history.clone(),
                        &time,
                        &self.ecology.stoichiometry,
                        reserve,
                        1.0,
                    );
                    self.spatial.insert(id, x, y)?;
                    self.archive
                        .record_founder(id, self.tick, x, y, OriginType::Founder)
                        .map_err(|e| format!("初始个体档案写入失败: {e}"))?;
                    self.organisms.insert(organism);
                    // Stage 5A：种子个体按（种子、基因组指纹、ID）派生社会性状，
                    // 不消耗 RNG，避免扰动 Stage 1–4 的随机序列。
                    if self.social.params.enabled {
                        let ranges = self.social.params.traits;
                        if let Some(o) = self.organisms.get_mut(id) {
                            let genome_hash = reproduction::genome_hash(&o.genome);
                            o.social = crate::social::SocialTraitProfile::founder(
                                self.config.seed,
                                genome_hash,
                                id,
                                &ranges,
                            );
                        }
                    }
                    seq += 1;
                    placed = true;
                    break;
                }
                if !placed {
                    return Err(format!(
                        "初始个体 #{} ({}) 无法放置在陆地上，请检查地形与坐标映射",
                        seq,
                        archetype.id()
                    ));
                }
            }
        }
        Ok(())
    }

    /// 以当前环境 + 种群状态重置账本基线。
    ///
    /// 必须在播种与快照加载之后调用，否则「初始库存」会与真实起点不一致。
    pub fn reset_ledger_baseline(&mut self) {
        let elements = self.total_elements();
        let energy = self.total_energy();
        self.ledger = Ledger::new(elements, energy);
        // 水量账本从当前水库合计起算：初始库存与期末库存同一口径，残差为 0。
        self.ledger.water = crate::ledger::WaterLedger::new(self.total_water());
        self.last_balance = None;
        self.ledger_violations.clear();
    }

    /// 当前世界的 C/N/P 总量（所有库存 + 大气 + 可利用池 + 碎屑池）。
    pub fn total_elements(&self) -> ElementTotals {
        let pop = self.organisms.element_totals();
        ElementTotals::new(
            self.environment.atmosphere_co2_c()
                + pop.c
                + self.broods.total_c()
                + self.environment.total_detritus_c(),
            self.environment.total_available_n()
                + pop.n
                + self.broods.total_n()
                + self.environment.total_detritus_n(),
            self.environment.total_available_p()
                + pop.p
                + self.broods.total_p()
                + self.environment.total_detritus_p(),
        )
    }

    /// 当前世界的能量总量（结构能 + 储备 + 碎屑能量）。
    pub fn total_energy(&self) -> f64 {
        self.organisms
            .structural_energy_total(&self.ecology.energy_density)
            + self.organisms.energy_reserve_total()
            + self.broods.total_energy()
            + self.environment.total_detritus_energy()
    }

    /// 推进 1 Tick。阶段顺序冻结（参数手册 `tick_phase_order`）：
    /// 1. `TickBegin`：世界时间 +1；
    /// 2. `Environment`：推进个体年龄（Stage 1 环境为静态派生量）；
    /// 3. `Life`：生产者 → 消费者 → 分解者 → 死亡；
    /// 4. `Ecology`：结算物质/能量账本并检查负池；
    /// 5. `TickEnd`：计算并串联滚动指纹。
    ///
    /// 负资源池或账本无法结算会直接 `panic`：这是硬性不变量，
    /// 不允许静默降级（LEDGER-006）。
    pub fn tick_once(&mut self) -> AdvanceOutcome {
        // 不把 `self` 借给调度器闭包：调度器只维护计数器，
        // 阶段体需要 `&mut self` 全量访问。这里手动镜像其计数语义。
        let start = self.scheduler.advanced_total();
        let mut phase_log: Vec<TickPhase> = Vec::with_capacity(TickPhase::ALL.len());

        phase_log.push(TickPhase::TickBegin);
        self.tick += 1;
        self.ticks_executed += 1;

        phase_log.push(TickPhase::Environment);
        // Stage 3 子阶段：昼夜季节 → 天气 → 水量 → 空气湿度（顺序固定，ADR-0026/0027/0028）。
        let mut changes = if self.config.simulation_profile.dynamic_environment {
            self.advance_environment_dynamics()
        } else {
            0
        };
        changes += self.advance_age();

        phase_log.push(TickPhase::Life);
        // 安全网投放必须先于生命阶段：让本 Tick 追加的碎屑可被分解者取用，
        // 且投放量在 `settle_ecology` 时计入 external_input，账本仍然闭合。
        changes += self.apply_safety_net();
        changes += self.run_life();

        phase_log.push(TickPhase::Ecology);
        if let Err(e) = self.settle_ecology() {
            panic!("生态阶段不变量被破坏: {e}");
        }

        phase_log.push(TickPhase::TickEnd);
        // 播报由事件日志幂等派生：灾害/灭绝等事件进入环形日志后自动生成。
        self.broadcasts.sync(&self.events);
        let rollup_hash = tick_fingerprint(
            self.tick,
            &self.rng,
            &self.allocator,
            &self.spatial,
            &self.probes,
            &self.organisms,
        );
        self.rollup_chain = chain(self.rollup_chain, rollup_hash, self.tick);
        if self.recent_ticks.len() >= MAX_RECENT_TICKS {
            self.recent_ticks.remove(0);
        }
        self.recent_ticks.push(TickRecord {
            tick: self.tick,
            rollup_hash,
            entity_changes: changes,
        });

        self.scheduler.restore_counter(self.tick);
        debug_assert_eq!(phase_log.len(), TickPhase::ALL.len());
        AdvanceOutcome {
            start_tick: start,
            end_tick: start + 1,
            advanced: 1,
            skipped_due_to_pause: false,
        }
    }

    /// 安全网：向陆地格碎屑池投放背景补给，并登记为外部输入。
    ///
    /// 关闭时是纯 no-op，不产生任何状态变化（因此不改变哈希）。
    fn apply_safety_net(&mut self) -> u32 {
        if !self.safety_net.enabled {
            return 0;
        }
        let detritus_density = self.ecology.energy_density.detritus;
        let (c, n, p, energy) = self
            .environment
            .deposit_safety_net(&self.safety_net, detritus_density);
        if c == 0.0 && n == 0.0 && p == 0.0 && energy == 0.0 {
            return 0;
        }
        self.ledger
            .elements
            .record_external_input(&ElementTotals::new(c, n, p));
        // 元素与能量必须同源登记：只投元素会让分解者凭空造出结构能。
        self.ledger.energy.record_external_input(energy);
        1
    }

    /// 动态环境子阶段：天体采样 → 天气推进 → 水量结算 → 空气湿度派生。
    ///
    /// 只在实际启用动态环境时调用；所有随机性来自 `Environment` 子流。
    fn advance_environment_dynamics(&mut self) -> u32 {
        let ticks_per_day = self.config.time_profile.ticks_per_sim_day.max(1);
        let astro = crate::env::dynamic::sample(
            self.tick,
            ticks_per_day,
            &self.dynamics.diel,
            &self.dynamics.season,
        );
        self.weather.advance(
            self.tick,
            &self.dynamics.weather,
            self.rng.stream_mut(RngStreamId::Environment),
            astro.temperature_offset,
        );
        self.environment.apply_weather_astronomy(
            self.tick,
            &astro,
            &self.weather,
            &self.dynamics.weather,
        );
        // 灾害在天气之后叠加，只改动态层；阶段切换写事件，野火燃烧碎屑。
        self.advance_disasters(astro.temperature_offset);
        self.environment.apply_disaster_effects(
            &self.disaster,
            self.dynamics.weather.region_cells,
        );
        self.burn_wildfire();
        let boundary_in = self.water.settle(
            &mut self.environment,
            &self.geography,
            &mut self.organisms,
            &self.weather,
            &self.dynamics.weather,
            &self.dynamics.water,
            self.tick,
        );
        if boundary_in > 0.0 {
            self.ledger.water.record_external_input(boundary_in);
        }
        self.environment.update_humidity_and_moisture(
            self.tick,
            self.water.vapor(),
            &self.dynamics.water,
            &self.weather,
            &self.dynamics.weather,
        );
        1
    }

    /// 给本 Tick 出生的后代写入社会性状（Stage 5A）。
    ///
    /// 策略（ADR-0033）：
    /// - 有亲代：双亲均值 + `Social` 子流上的正态扰动（`trait_mutation_sigma`）；
    /// - 亲代缺失（外部投放、亲代已消失）：按（种子、基因组指纹、ID）派生，
    ///   不消耗 RNG。
    /// 抽取顺序由出生列表顺序（种群 id 升序）决定，因此可复现。
    fn assign_birth_traits(&mut self, births: &[reproduction::BirthRecord]) {
        if !self.social.params.enabled || births.is_empty() {
            return;
        }
        let params = self.social.params;
        for b in births {
            let genome_hash = match self.organisms.get(b.child_id) {
                Some(child) => reproduction::genome_hash(&child.genome),
                None => continue,
            };
            let parent_a = self.organisms.get(b.parent_a).map(|o| o.social);
            let parent_b = b
                .parent_b
                .and_then(|id| self.organisms.get(id).map(|o| o.social));
            let profile = match parent_a {
                Some(pa) => {
                    let rng = self.rng.stream_mut(RngStreamId::Social);
                    crate::social::SocialTraitProfile::inherit(
                        &pa,
                        parent_b.as_ref(),
                        rng,
                        params.trait_mutation_sigma,
                        &params.traits,
                    )
                }
                None => crate::social::SocialTraitProfile::founder(
                    self.config.seed,
                    genome_hash,
                    b.child_id,
                    &params.traits,
                ),
            };
            if let Some(o) = self.organisms.get_mut(b.child_id) {
                o.social = profile;
            }
        }
    }

    /// 写入出生档案、事件与最近出生缓存（即时出生与孵化共用）。
    fn record_birth_records(
        &mut self,
        births: &[reproduction::BirthRecord],
        offspring_this_tick: u64,
    ) {
        for b in births {
            let parents: Vec<OrganismId> = match b.parent_b {
                Some(pb) => vec![b.parent_a, pb],
                None => vec![b.parent_a],
            };
            self.archive
                .record_birth(b.child_id, b.tick, b.x, b.y, &parents, None)
                .unwrap_or_else(|e| panic!("出生档案写入失败: {e}"));
            let cell = self.cell_at_world(b.x, b.y);
            let mut refs = vec![b.child_id];
            refs.extend(parents.iter().copied());
            self.events.push(
                b.tick,
                EventKind::Birth,
                cell,
                refs,
                vec![
                    Fact::entity("child", b.child_id),
                    Fact::category(
                        "mode",
                        match b.mode {
                            reproduction::ReproductionMode::Asexual => "asexual",
                            reproduction::ReproductionMode::Sexual => "sexual",
                        },
                    ),
                    Fact::count("parent_count", parents.len() as u64),
                ],
                vec![Fact::count("offspring_this_tick", offspring_this_tick)],
                Vec::new(),
            );
        }
        if self.recent_births.len() + births.len() > MAX_RECENT_BIRTHS {
            let overflow = self.recent_births.len() + births.len() - MAX_RECENT_BIRTHS;
            let drop_n = overflow.min(self.recent_births.len());
            self.recent_births.drain(0..drop_n);
        }
        self.recent_births.extend_from_slice(births);
    }

    /// 推进育幼池：妊娠每 Tick 支付额外维持代谢，到期孵化/分娩或失败回收。
    fn advance_broods(&mut self) -> u32 {
        if !self.dev_mode.enabled || self.broods.is_empty() {
            return 0;
        }
        let ids: Vec<u64> = self.broods.iter().map(|b| b.brood_id).collect();
        let time = self.config.time_profile.clone();
        let mut births: Vec<reproduction::BirthRecord> = Vec::new();
        let mut changes = 0u32;

        for id in ids {
            let Some(brood) = self.broods.get(id).cloned() else {
                continue;
            };
            let cell = self.environment.cell_of_world(brood.x, brood.y);

            // 妊娠：逐 Tick 支付额外维持代谢；支付不起或母体死亡即终止。
            if brood.kind == reproduction::BroodKind::Pregnancy {
                let mother = self.organisms.get(brood.parent_a).cloned();
                let Some(mother) = mother.filter(|m| m.is_alive()) else {
                    self.broods.remove(id);
                    self.funnel_window.viviparity.gestation_fail_health += 1;
                    self.recycle_brood(&brood, cell);
                    continue;
                };
                let cost = if brood.due_tick > brood.start_tick {
                    mother.phenotype.maintenance_e
                        * (self.dev_mode.gestation_extra_maintenance - 1.0).max(0.0)
                } else {
                    0.0
                };
                if mother.energy_reserve < cost {
                    self.broods.remove(id);
                    self.funnel_window.viviparity.gestation_fail_energy += 1;
                    self.recycle_brood(&brood, cell);
                    continue;
                }
                if cost > 0.0 {
                    if let Some(m) = self.organisms.get_mut(brood.parent_a) {
                        m.energy_reserve -= cost;
                    }
                    self.ledger.energy.record_dissipation(cost);
                }
                if self.tick < brood.due_tick {
                    continue;
                }
            } else if self.tick < brood.due_tick {
                continue;
            }

            // 卵：温度/水分条件不满足则失败。
            if brood.kind == reproduction::BroodKind::Egg {
                let suitable = cell
                    .map(|c| {
                        let t = self.environment.ambient_temperature_at(c);
                        let m = self.environment.ambient_moisture_at(c);
                        t >= self.dev_mode.egg_min_temperature
                            && t <= self.dev_mode.egg_max_temperature
                            && m >= self.dev_mode.egg_min_moisture
                    })
                    .unwrap_or(false);
                if !suitable {
                    self.broods.remove(id);
                    if cell.is_none() {
                        self.funnel_window.oviparity.hatch_fail_lost += 1;
                    } else if cell
                        .map(|c| {
                            let t = self.environment.ambient_temperature_at(c);
                            t < self.dev_mode.egg_min_temperature
                                || t > self.dev_mode.egg_max_temperature
                        })
                        .unwrap_or(false)
                    {
                        self.funnel_window.oviparity.hatch_fail_temperature += 1;
                    } else {
                        self.funnel_window.oviparity.hatch_fail_moisture += 1;
                    }
                    self.recycle_brood(&brood, cell);
                    continue;
                }
            }

            // 成功：把育幼池物质/能量/水转移给后代个体。
            let Some(cell) = cell else {
                self.broods.remove(id);
                self.recycle_brood(&brood, None);
                continue;
            };
            let count = brood.genomes.len().max(1) as f64;
            let per_c = brood.mass_c / count;
            let per_n = brood.mass_n / count;
            let per_p = brood.mass_p / count;
            let per_energy = brood.energy / count;
            let per_water = brood.water / count;
            // 结构能由体质量体现，额外储备 = 总能量 − 结构能。
            let structural = per_c * self.ecology.energy_density.living_biomass;
            let per_reserve = (per_energy - structural).max(0.0);
            let stoich = self.ecology.stoichiometry.clone();
            let mut produced = 0u32;
            for genome in &brood.genomes {
                let Ok(child_id) = self.allocator.allocate() else {
                    break;
                };
                let phenotype = self.allometry.derive(&genome.core_traits, 1.0);
                let total_mass = (per_c + per_n + per_p).max(0.0);
                let child = crate::life::Organism::new(
                    child_id,
                    brood.parent_a,
                    self.tick,
                    brood.x,
                    brood.y,
                    total_mass,
                    genome.clone(),
                    phenotype,
                    self.life_history.clone(),
                    &time,
                    &stoich,
                    per_reserve,
                    per_water,
                );
                self.organisms.insert(child);
                let _ = self.spatial.insert(child_id, brood.x, brood.y);
                births.push(reproduction::BirthRecord {
                    tick: self.tick,
                    child_id,
                    mode: if brood.parent_b.is_some() {
                        reproduction::ReproductionMode::Sexual
                    } else {
                        reproduction::ReproductionMode::Asexual
                    },
                    parent_a: brood.parent_a,
                    parent_b: brood.parent_b,
                    x: brood.x,
                    y: brood.y,
                    genome_hash: reproduction::genome_hash(genome),
                });
                produced += 1;
            }
            // 若分配器耗尽或容量截断，剩余物质进入碎屑，避免凭空消失。
            if (produced as f64) < count {
                let remaining = count - produced as f64;
                let leftover = reproduction::Brood {
                    mass_c: per_c * remaining,
                    mass_n: per_n * remaining,
                    mass_p: per_p * remaining,
                    energy: per_energy * remaining,
                    water: per_water * remaining,
                    ..brood.clone()
                };
                self.recycle_brood(&leftover, Some(cell));
            }
            self.broods.remove(id);
            match brood.kind {
                reproduction::BroodKind::Egg => self.funnel_window.oviparity.hatched += 1,
                reproduction::BroodKind::Pregnancy => {
                    self.funnel_window.viviparity.delivered += 1
                }
            }
            self.funnel_window.viable_offspring += produced as u64;
            changes += produced;
        }

        self.assign_birth_traits(&births);
        self.record_birth_records(&births, births.len() as u64);
        self.record_social_reproduction(&births, crate::social::ReproductionSource::BroodHatch);
        changes
    }

    /// 育幼失败：C/N/P 与能量进入同格碎屑，水回土壤/地表。
    fn recycle_brood(&mut self, brood: &reproduction::Brood, cell: Option<usize>) {
        let Some(cell) = cell else {
            // 越界（理论上不会发生）：能量记耗散，水不可回收，物质记耗散不可行。
            self.ledger.energy.record_dissipation(brood.energy.max(0.0));
            return;
        };
        let detritus_energy = (brood.mass_c.max(0.0) * self.ecology.energy_density.detritus)
            .min(brood.energy.max(0.0));
        let dissipated = (brood.energy - detritus_energy).max(0.0);
        if dissipated > 0.0 {
            self.ledger.energy.record_dissipation(dissipated);
        }
        self.environment.add_detritus(
            cell,
            brood.mass_c,
            brood.mass_n,
            brood.mass_p,
            detritus_energy,
        );
        let water = brood.water.max(0.0);
        if water > 0.0 {
            if self.environment.is_land_cell(cell) {
                self.environment.soil_water_mut()[cell] += water;
            } else {
                self.environment.surface_water_mut()[cell] += water;
            }
        }
    }

    /// 推进灾害状态机并按需触发新灾害，阶段切换写入事件。
    fn advance_disasters(&mut self, temperature_offset: f64) {
        if !self.disaster_params.enabled {
            return;
        }
        let side = self.weather.region_side().max(1);
        let mut changes = self
            .disaster
            .advance(self.tick, &self.disaster_params, side);
        if self
            .tick
            .saturating_sub(self.disaster.last_eval_tick())
            >= self.disaster_params.eval_interval_ticks
        {
            let params = self.disaster_params;
            let trigger = self
                .disaster
                .evaluate(
                    self.tick,
                    &params,
                    self.rng.stream_mut(RngStreamId::Disaster),
                    side,
                    temperature_offset,
                );
            changes.extend(trigger);
        }
        for change in changes {
            let region_cells = self.dynamics.weather.region_cells.max(1);
            let rx = change.region % side;
            let ry = change.region / side;
            let cell = (
                rx * region_cells + region_cells / 2,
                ry * region_cells + region_cells / 2,
            );
            self.events.push(
                change.tick,
                EventKind::DisasterPhase,
                Some(cell),
                Vec::new(),
                vec![
                    Fact::category("disaster", change.kind.as_str()),
                    Fact::category("phase", change.phase.as_str()),
                    Fact::count("instance_id", change.instance_id),
                    Fact::count("region", change.region as u64),
                ],
                Vec::new(),
                Vec::new(),
            );
        }
    }

    /// 野火 Active 区域按比例燃烧碎屑：C 转大气、N/P 回可利用池、能量记耗散。
    fn burn_wildfire(&mut self) {
        if !self.disaster_params.enabled {
            return;
        }
        let rc = self.dynamics.weather.region_cells.max(1);
        let width = self.environment.width();
        let height = self.environment.height();
        for y in 0..height {
            for x in 0..width {
                if !self.disaster.wildfire_active_at(x, y, rc) {
                    continue;
                }
                let cell = y as usize * width as usize + x as usize;
                let (c, n, p, energy) = self.environment.take_detritus(
                    cell,
                    self.disaster_params.wildfire_burn_fraction,
                    0.0,
                );
                if c <= 0.0 {
                    continue;
                }
                self.environment.release_atmosphere_c(c);
                self.environment.add_available_n(cell, n);
                self.environment.add_available_p(cell, p);
                if energy > 0.0 {
                    self.ledger.energy.record_dissipation(energy);
                }
            }
        }
    }

    /// 环境阶段：推进个体年龄。
    fn advance_age(&mut self) -> u32 {
        let mut aged = 0u32;
        for o in self.organisms.iter_mut() {
            if o.is_alive() {
                o.age_ticks += 1;
                aged += 1;
            }
        }
        aged
    }

    /// 生命阶段：行为意图 → 生产者 → 消费者 → 分解者 → 死亡。
    fn run_life(&mut self) -> u32 {
        let mut changes = 0u32;
        if self.behavior.enabled {
            if self.tick >= self.behavior_window.window_end_tick {
                let mut finished = std::mem::replace(
                    &mut self.behavior_window,
                    crate::behavior::BehaviorWindow::new(self.tick, &self.behavior),
                );
                finished.finish(&self.behavior);
                self.last_behavior_window = Some(finished);
            }
            let stats = crate::behavior::plan_behaviors(
                &mut self.organisms,
                &self.spatial,
                &self.environment,
                &self.behavior,
                self.tick,
                &mut self.behavior_window,
                &self.possession.observed,
                &mut self.possession.buffers,
            );
            changes += stats.switches;
        }
        changes += producer::process_producers(
            &mut self.organisms,
            &mut self.environment,
            &mut self.ledger,
            &self.ecology,
            &self.allometry,
        )
        .processed as u32;
        changes += consumer::process_consumers_with_behavior(
            &mut self.organisms,
            &mut self.spatial,
            &mut self.environment,
            &mut self.ledger,
            &self.ecology,
            &self.allometry,
            Some(&self.behavior),
        )
        .processed as u32;
        changes += decomposer::process_decomposers(
            &mut self.organisms,
            &mut self.environment,
            &mut self.ledger,
            &self.ecology,
            &self.allometry,
        )
        .processed as u32;

        // Stage 5A：社会阶段（繁殖前）——照料成本、纽带维持/形成、聚集采样。
        // 放在繁殖之前，让照料成本影响本 Tick 的死亡判定与后代状态。
        self.advance_social_pre_birth();

        // 繁殖：在死亡阶段之前，让新个体本 Tick 尚不参与摄食/繁殖判定。
        let time = self.config.time_profile.clone();
        // 容量上限必须把育幼池中的待出生后代计入，否则卵/妊娠会突破 POP-001。
        let pending = self
            .broods
            .pending_offspring()
            .min(u32::MAX as u64) as u32;
        let effective_max = self.max_population.saturating_sub(pending);
        let (mut repro_stats, births) = reproduction::process_reproduction(
            &mut self.organisms,
            &mut self.spatial,
            &mut self.allocator,
            self.rng.stream_mut(RngStreamId::Reproduction),
            &self.environment,
            &mut self.ledger,
            &self.reproduction,
            &self.ecology,
            &self.allometry,
            &time,
            self.tick,
            effective_max,
        );

        // 发育模式：把消费者/分解者的即时出生转为卵/妊娠育幼池。
        let births = if self.dev_mode.enabled {
            let (immediate, broods, deferred, external_seed) =
                reproduction::defer_births_to_broods(
                    &mut self.organisms,
                    &mut self.spatial,
                    births,
                    &self.dev_mode,
                    self.tick,
                    self.ecology.energy_density.living_biomass,
                );
            if deferred > 0 {
                repro_stats.offspring_count =
                    repro_stats.offspring_count.saturating_sub(deferred);
                repro_stats.sexual_births =
                    repro_stats.sexual_births.saturating_sub(deferred);
                repro_stats.funnel.born = repro_stats.funnel.born.saturating_sub(deferred);
                repro_stats.funnel.conceived += deferred;
            }
            if external_seed > 0 {
                self.funnel_window.external_seed += external_seed;
            }
            for brood in broods {
                let kind = brood.kind;
                self.broods.insert(brood);
                match kind {
                    reproduction::BroodKind::Egg => self.funnel_window.oviparity.laid += 1,
                    reproduction::BroodKind::Pregnancy => {
                        self.funnel_window.viviparity.pregnancies += 1
                    }
                }
            }
            immediate
        } else {
            births
        };

        // 第 6 阶段：窗口内出生、成熟后再次繁殖的亲代计数。
        let window_start = self.funnel_window.window_start_tick;
        for id in self.organisms.ids() {
            if let Some(o) = self.organisms.get(id) {
                if o.last_reproduction_tick == Some(self.tick)
                    && o.birth_tick >= window_start
                    && o.age_ticks >= o.maturity_ticks
                {
                    repro_stats.matured_and_reproduced += 1;
                }
            }
        }

        changes += repro_stats.offspring_count as u32;
        // 社会性状继承必须在出生档案提交之前写入（同一 Tick 的确定性顺序）。
        self.assign_birth_traits(&births);
        self.record_birth_records(&births, repro_stats.offspring_count);
        self.record_social_reproduction(&births, crate::social::ReproductionSource::Immediate);
        // 漏斗窗口：到窗口末提交，进行中的窗口可查询。
        if self.tick >= self.funnel_window.window_end_tick {
            let mut finished = std::mem::replace(
                &mut self.funnel_window,
                crate::reproduction::FunnelWindow::new(
                    self.tick,
                    self.funnel_window_ticks,
                ),
            );
            finished.finish(self.funnel_min_sample_size);
            self.last_funnel_window = Some(finished);
        }
        self.funnel_window.record_tick(&repro_stats);
        self.last_reproduction = Some(repro_stats);

        // 孵化 / 分娩：到期育幼池转为个体或失败回收。
        changes += self.advance_broods();

        let (mortality_stats, events) = mortality::process_mortality(
            &mut self.organisms,
            &mut self.environment,
            &mut self.ledger,
            &self.ecology,
            self.tick,
        );
        let mut deaths: Vec<OrganismId> = Vec::new();
        for e in &events {
            deaths.push(e.organism_id);
            let cause = match e.cause {
                mortality::DeathCause::Starvation => DeathCauseCategory::Starvation,
                mortality::DeathCause::OldAge => DeathCauseCategory::OldAge,
                mortality::DeathCause::MassLoss => DeathCauseCategory::MassLoss,
            };
            self.archive
                .record_death_idempotent(e.organism_id, e.tick, e.x, e.y, cause)
                .unwrap_or_else(|err| panic!("死亡档案写入失败: {err}"));
            let cell = self.cell_at_world(e.x, e.y);
            self.events.push(
                e.tick,
                EventKind::Death,
                cell,
                vec![e.organism_id],
                vec![
                    Fact::entity("organism", e.organism_id),
                    Fact::category("cause", cause.as_str()),
                ],
                // 关联因素：本 Tick 死亡总数，同期统计而非因果。
                vec![Fact::count("deaths_this_tick", mortality_stats.died as u64)],
                Vec::new(),
            );
            // 死亡个体必须立刻移出空间索引，否则索引会持续保留尸体，
            // 后续邻域查询（配偶搜索、捕食）会命中死个体。
            self.spatial.remove(e.organism_id);
            // 也必须从个体集合中删除。历史实现只移出空间索引，尸体永久留在
            // `organisms` 里，导致每 Tick 的遍历成本随「累计死亡数」线性增长：
            // 实测 10,000 Tick 时活体 3,422 有 121 Tick/s，20,000 Tick 时活体
            // 仅 1,360 却掉到 40 Tick/s。档案与事件已独立留档，删除不影响历史。
            if let Some(dead) = self.organisms.remove(e.organism_id) {
                // 体水回土壤/地表，保持水量账本闭合（LEDGER-005）。
                // 动态环境关闭时同样执行：否则死亡个体的体水会从水库合计里消失。
                self.water.release_organism_water(
                    &mut self.environment,
                    dead.x,
                    dead.y,
                    dead.water_store,
                );
            }
        }
        changes += mortality_stats.died as u32;
        // Stage 5A：死亡终止社会关系（必须写终止原因并保留历史），然后提交窗口。
        self.advance_social_post_birth(&deaths);
        // 附身对象死亡后保留历史只读并标记死亡，避免注册表悬空引用。
        self.possession.prune_dead(&self.organisms, self.tick);
        changes
    }

    /// 社会阶段（繁殖前）：照料结算 → 纽带维持 → 纽带形成 → 照料形成 → 聚集采样。
    ///
    /// 全部为 `params.enabled=false` 时的纯 no-op，因此 Stage 0–4 行为不变。
    fn advance_social_pre_birth(&mut self) {
        if !self.social.params.enabled {
            return;
        }
        let params = self.social.params;
        let ticks_per_day = self.config.time_profile.ticks_per_sim_day.max(1);
        let reserve_cap_fraction = self.ecology.reserve.max_fraction_of_maintenance;
        let mut stats = crate::social::phase::SocialTickStats::default();
        {
            let mut phase = crate::social::phase::SocialPhase {
                params: &params,
                state: &mut self.social,
                population: &mut self.organisms,
                spatial: &self.spatial,
                environment: &self.environment,
                archive: &self.archive,
                events: &mut self.events,
                ledger: &mut self.ledger,
                tick: self.tick,
                ticks_per_day,
                reserve_cap_fraction,
            };
            phase.maintain_bonds(&mut stats);
            phase.settle_care(&mut stats);
            phase.form_bonds(&mut stats);
            phase.form_care(&mut stats);
            phase.sample_aggregations(&mut stats);
        }
        // 统计只用于报告；不改变 Tick 的 entity_changes 语义。
        let _ = stats;
    }

    /// 社会阶段（死亡后）：死亡终止 + 窗口提交（共居晋升、成员离群、单元解散）。
    fn advance_social_post_birth(&mut self, deaths: &[OrganismId]) {
        if !self.social.params.enabled {
            return;
        }
        let params = self.social.params;
        let ticks_per_day = self.config.time_profile.ticks_per_sim_day.max(1);
        let reserve_cap_fraction = self.ecology.reserve.max_fraction_of_maintenance;
        let mut stats = crate::social::phase::SocialTickStats::default();
        {
            let mut phase = crate::social::phase::SocialPhase {
                params: &params,
                state: &mut self.social,
                population: &mut self.organisms,
                spatial: &self.spatial,
                environment: &self.environment,
                archive: &self.archive,
                events: &mut self.events,
                ledger: &mut self.ledger,
                tick: self.tick,
                ticks_per_day,
                reserve_cap_fraction,
            };
            phase.terminate_deaths(deaths, &mut stats);
            phase.close_window(&mut stats);
        }
        let _ = stats;
    }

    /// 把本批出生登记为 `ReproductionEvent`（每繁殖批一条，不重复计数）。
    fn record_social_reproduction(
        &mut self,
        births: &[reproduction::BirthRecord],
        source: crate::social::ReproductionSource,
    ) {
        if !self.social.params.enabled || births.is_empty() {
            return;
        }
        crate::social::phase::record_reproduction_events(
            &mut self.social,
            births,
            source,
            self.tick,
            &mut self.events,
        );
    }

    /// 生态阶段：结算物质/能量账本并检查负池。
    fn settle_ecology(&mut self) -> Result<(), String> {
        let elements = self.total_elements();
        self.ledger.elements.update_current(elements);
        self.ledger.energy.update_current(self.total_energy());
        self.ledger.water.update_current(self.total_water());
        self.ledger.negative_pool_events = self.environment.negative_pool_count() as u64;

        let balance = self.ledger.settle(self.ledger_policy.epsilon);
        if balance.negative_pool_events > 0 && self.ledger_policy.check_negative_pools_every_tick {
            // 先留档再中止：即使进程随后 panic，事件日志也能说明发生过什么。
            self.events.push(
                self.tick,
                EventKind::NegativePool,
                None,
                Vec::new(),
                vec![Fact::count(
                    "negative_pool_events",
                    balance.negative_pool_events,
                )],
                Vec::new(),
                Vec::new(),
            );
            return Err(format!(
                "Tick {} 出现 {} 次负资源池（LEDGER-006）",
                self.tick, balance.negative_pool_events
            ));
        }
        if !balance.passes(self.ledger_policy.relative_residual_threshold) {
            self.ledger_violations.push(self.tick);
            self.events.push(
                self.tick,
                EventKind::LedgerViolation,
                None,
                Vec::new(),
                balance
                    .relative_residuals()
                    .iter()
                    .filter(|(_, r)| *r > 1e-6)
                    .map(|(name, r)| Fact::mass(*name, *r))
                    .collect(),
                Vec::new(),
                Vec::new(),
            );
        }
        self.last_balance = Some(balance);
        Ok(())
    }

    /// 连续推进 `ticks` 个 Tick。暂停时不推进。
    pub fn advance(&mut self, ticks: u64) -> AdvanceOutcome {
        if self.scheduler.is_paused() {
            // 把真实请求量传给调度器，才能正确报告“因暂停被跳过”。
            return self.scheduler.advance(ticks, |_| {});
        }
        if ticks == 0 {
            return self.scheduler.advance(0, |_| {});
        }
        let start = self.tick;
        let mut last = start;
        for _ in 0..ticks {
            self.tick_once();
            last += 1;
        }
        AdvanceOutcome {
            start_tick: start,
            end_tick: last,
            advanced: ticks,
            skipped_due_to_pause: false,
        }
    }

    /// 完整状态哈希（昂贵，用于验收与报告）。
    ///
    /// 覆盖：配置标识、Tick、RNG 状态、ID 分配器、地理指纹、全部探针位置、
    /// 空间索引条目、滚动链。任何影响后续结果的状态都必须在这里体现。
    pub fn full_state_hash(&self) -> u64 {
        let mut h = StableHasher::new().domain("cv.world.state.v1");
        h.write_str(&self.config.world_id);
        h.write_u64(self.config.seed);
        h.write_str(&self.config.sim_version);
        h.write_u32(self.config.schema_version);
        h.write_u64(self.tick);
        h.write_u64(self.ticks_executed);
        h.write_u64(self.rollup_chain);
        h.write_u64(self.geography.generation_hash);

        // 影响后续结果的生活史与容量参数必须进入状态哈希：
        // 否则「恢复后丢失容量上限」这类差异不会体现在 TEST-002 的对比里。
        h.write_f64(self.life_history.maturity_age_days);
        h.write_f64(self.life_history.lifespan_days);
        h.write_f64(self.life_history.reproduction_interval_days);
        h.write_u32(self.life_history.offspring_count);
        h.write_u32(self.max_population);
        h.write_f64(self.ledger_policy.relative_residual_threshold);
        h.write_f64(self.ledger_policy.epsilon);
        h.write_byte(self.ledger_policy.check_negative_pools_every_tick as u8);

        for stream in self.rng.streams() {
            h.write_str(stream.id().as_str());
            h.write_u64(stream.draws());
            // 通过序列化状态字段参与哈希：draws + 派生标识已能反映推进状态，
            // 这里额外写入状态指纹由 registries 自身保证（快照对比会精确比状态）。
            h.write_u64(stream_state_fingerprint(stream));
        }

        h.write_u32(self.allocator.world_namespace() as u32);
        h.write_u32(self.allocator.branch_namespace() as u32);
        h.write_u32(self.allocator.next_sequence());
        h.write_u64(self.allocator.allocated_in_branch());

        for probe in self.probes.values() {
            h.write_u64(probe.id.raw());
            h.write_f64(probe.x);
            h.write_f64(probe.y);
        }

        for entry in self.spatial.all_entries() {
            h.write_u64(entry.id.raw());
            h.write_f64(entry.x);
            h.write_f64(entry.y);
        }

        h.write_u64(self.organisms.state_hash());
        h.write_u64(self.environment.static_field_hash());
        h.write_u64(self.environment.pools_hash());
        h.write_u64(self.environment.dynamic_hash());
        h.write_u64(self.weather.state_hash());
        h.write_u64(self.water.state_hash());
        h.write_u64(self.behavior_window.state_hash());
        h.write_u64(
            self.last_behavior_window
                .as_ref()
                .map(|w| w.state_hash())
                .unwrap_or(0),
        );
        h.write_byte(u8::from(self.behavior.enabled));
        h.write_u64(self.behavior.decision_interval_ticks);
        h.write_f64(self.behavior.hysteresis_margin);
        h.write_u64(self.broods.state_hash());
        h.write_u64(self.funnel_window.state_hash());
        h.write_u64(self.disaster.state_hash());
        h.write_u64(self.broadcasts.state_hash());
        h.write_u64(
            self.last_funnel_window
                .as_ref()
                .map(|w| w.state_hash())
                .unwrap_or(0),
        );
        let totals = self.total_elements();
        h.write_f64(totals.c);
        h.write_f64(totals.n);
        h.write_f64(totals.p);
        h.write_f64(self.total_energy());
        h.write_u64(self.archive.state_hash());
        h.write_u64(self.events.state_hash());
        // Stage 5A：社会关系是模拟状态，必须进入状态哈希（与 identity/possession 相反）。
        h.write_u64(self.social.state_hash());
        // 注意：`identity` 与 `possession` 是玩家视角的只读元数据，
        // 明确不进入状态哈希——否则「附身前/后同 Tick」哈希会不同，
        // TEST-POSS-01 的只读性证明将失效（Stage 4）。

        h.finish()
    }

    /// 地图数据哈希（只覆盖静态地理），用于验证“同种子同地图”。
    pub fn geography_hash(&self) -> u64 {
        self.geography.generation_hash
    }

    /// 装配 Stage 1 生态报告。所有数字直接取自世界状态，不含占位值。
    ///
    /// 传 `inputs` 是本次运行的实测输入（Tick 数、耗时、分段延迟），
    /// 用于把门禁结论与性能指标绑到同一次运行上。
    pub fn ecology_report(
        &self,
        inputs: &crate::report::EcologyReportInputs,
    ) -> crate::report::EcologyReport {
        use crate::report::{
            ArchiveReport, EcologyReport, EnvironmentPoolReport, EventCountReport, EventReport,
            LedgerReport, PopulationReport, ResidualReport,
        };

        let (producers, consumers, decomposers) = self.organisms.counts_by_trophic_mode();
        let organism_elements = self.organisms.element_totals();

        // 有性/无性出生次数从档案统计（档案是出生事实的唯一权威源）。
        let mut sexual = 0u64;
        let mut asexual = 0u64;
        for record in self.archive.birth_records() {
            match record.origin_type {
                OriginType::Offspring => match record.parent_organism_ids.len() {
                    2 => sexual += 1,
                    1 => asexual += 1,
                    _ => {}
                },
                _ => {}
            }
        }

        let population = PopulationReport {
            alive: self.organisms.alive_count(),
            producers,
            consumers,
            decomposers,
            organism_elements: [organism_elements.c, organism_elements.n, organism_elements.p],
            organism_energy_reserve: self.organisms.energy_reserve_total(),
            organism_structural_energy: self
                .organisms
                .structural_energy_total(&self.ecology.energy_density),
            sexual_births: sexual,
            asexual_births: asexual,
        };

        let environment_pools = EnvironmentPoolReport {
            atmosphere_co2_c: self.environment.atmosphere_co2_c(),
            available_n: self.environment.total_available_n(),
            available_p: self.environment.total_available_p(),
            detritus_c: self.environment.total_detritus_c(),
            detritus_n: self.environment.total_detritus_n(),
            detritus_p: self.environment.total_detritus_p(),
            detritus_energy: self.environment.total_detritus_energy(),
            static_field_hash: format!("{:016x}", self.environment.static_field_hash()),
            pools_hash: format!("{:016x}", self.environment.pools_hash()),
        };

        let threshold = self.ledger_policy.relative_residual_threshold;
        let balance = self.ledger.settle(self.ledger_policy.epsilon);
        let ledger = LedgerReport {
            energy: ResidualReport::from_account(&balance.energy),
            carbon: ResidualReport::from_account(&balance.elements.c),
            nitrogen: ResidualReport::from_account(&balance.elements.n),
            phosphorus: ResidualReport::from_account(&balance.elements.p),
            negative_pool_events: self.ledger.negative_pool_events,
            violation_ticks: self.ledger_violations.clone(),
            threshold,
            passed: self.ledger_violations.is_empty() && balance.passes(threshold),
        };

        let archive = ArchiveReport {
            births: self.archive.birth_count() as u64,
            deaths: self.archive.death_count() as u64,
            parent_child_edges: self.archive.edge_count() as u64,
            unresolved_parents: self.archive.unresolved_parents(),
            max_generation_observed: self.archive.max_generation(),
            deaths_by_cause: {
                let mut counts = [0u64; 4];
                for record in self.archive.death_records() {
                    let idx = match record.cause_category {
                        crate::archive::DeathCauseCategory::Starvation => 0,
                        crate::archive::DeathCauseCategory::OldAge => 1,
                        crate::archive::DeathCauseCategory::MassLoss => 2,
                        crate::archive::DeathCauseCategory::External => 3,
                    };
                    counts[idx] += 1;
                }
                counts
            },
            state_hash: format!("{:016x}", self.archive.state_hash()),
        };

        let events = EventReport {
            total_recorded: self.events.total_recorded(),
            retained: self.events.records().len(),
            max_events: crate::event::DEFAULT_MAX_EVENTS,
            counts: self
                .events
                .counts()
                .iter()
                .map(|(kind, count)| EventCountReport {
                    kind: kind.clone(),
                    count: *count,
                })
                .collect(),
            sequence_hash: format!("{:016x}", self.events.sequence_hash()),
            state_hash: format!("{:016x}", self.events.state_hash()),
        };

        let gates = self.stage1_gates(inputs, &balance, &population);

        EcologyReport {
            population,
            environment_pools,
            ledger,
            archive,
            events,
            gates,
        }
    }

    /// 逐条计算 Stage 1 门禁实测结论。
    fn stage1_gates(
        &self,
        inputs: &crate::report::EcologyReportInputs,
        balance: &LedgerBalance,
        population: &crate::report::PopulationReport,
    ) -> Vec<crate::report::GateReport> {
        use crate::report::GateReport;

        let mut gates = Vec::new();
        let threshold = self.ledger_policy.relative_residual_threshold;

        gates.push(GateReport {
            id: "LEDGER-001".to_string(),
            name: "能量相对残差".to_string(),
            passed: balance.energy.relative_residual <= threshold,
            observed: format!("{:.3e}", balance.energy.relative_residual),
            threshold: format!("≤ {threshold:.0e}"),
        });
        for (id, name, account) in [
            ("LEDGER-002", "碳相对残差", &balance.elements.c),
            ("LEDGER-003", "氮相对残差", &balance.elements.n),
            ("LEDGER-004", "磷相对残差", &balance.elements.p),
        ] {
            gates.push(GateReport {
                id: id.to_string(),
                name: name.to_string(),
                passed: account.relative_residual <= threshold,
                observed: format!("{:.3e}", account.relative_residual),
                threshold: format!("≤ {threshold:.0e}"),
            });
        }
        gates.push(GateReport {
            id: "LEDGER-006".to_string(),
            name: "资源池不得为负".to_string(),
            passed: self.ledger.negative_pool_events == 0,
            observed: format!("{} 次", self.ledger.negative_pool_events),
            threshold: "0 次".to_string(),
        });

        gates.push(GateReport {
            id: "POP-002".to_string(),
            name: "初始个体 500（可配）".to_string(),
            passed: inputs.initial_population == 500,
            observed: format!("{}", inputs.initial_population),
            threshold: "500".to_string(),
        });
        gates.push(GateReport {
            id: "POP-001".to_string(),
            name: "5,000 个体压测".to_string(),
            passed: inputs.peak_population >= 5000 || inputs.load_population >= 5000,
            observed: format!("峰值 {}（压测负载 {}）", inputs.peak_population, inputs.load_population),
            threshold: "≥ 5,000".to_string(),
        });
        gates.push(GateReport {
            id: "PERF-001".to_string(),
            name: "吞吐与 p95 延迟".to_string(),
            // 未逐 Tick 采样时无法判定延迟，标为未通过并注明原因。
            // 若把「未采集」当成 0 ms，该项会无条件通过，属于假通过。
            passed: inputs.perf_sampled
                && inputs.ticks_per_second >= 60.0
                && inputs.p95_tick_ms <= 16.7,
            observed: if inputs.perf_sampled {
                format!(
                    "{:.1} Tick/s，p50 {:.3} ms，p95 {:.3} ms",
                    inputs.ticks_per_second, inputs.p50_tick_ms, inputs.p95_tick_ms
                )
            } else {
                format!(
                    "{:.1} Tick/s，未逐 Tick 采样（未开启 --perf），延迟未验证",
                    inputs.ticks_per_second
                )
            },
            threshold: "≥ 60 Tick/s 且 p95 ≤ 16.7 ms".to_string(),
        });
        gates.push(GateReport {
            id: "TEST-001".to_string(),
            name: "100,000 Tick 无崩溃".to_string(),
            passed: inputs.ticks >= 100_000 && !inputs.crashed,
            observed: format!(
                "{} Tick，崩溃 {}",
                inputs.ticks,
                if inputs.crashed { "是" } else { "否" }
            ),
            threshold: "≥ 100,000 Tick 且不崩溃".to_string(),
        });

        let _ = population;
        gates
    }

    /// 重建派生缓存。快照加载后必须调用。
    pub fn rebuild_caches(&mut self) -> Result<(), String> {
        let mut entries: Vec<SpatialEntry> = self
            .probes
            .values()
            .map(|p| SpatialEntry {
                id: p.id,
                x: p.x,
                y: p.y,
            })
            .collect();
        entries.extend(self.organisms.iter().filter(|o| o.is_alive()).map(|o| SpatialEntry {
            id: o.id,
            x: o.x,
            y: o.y,
        }));
        self.spatial.rebuild(entries)?;
        Ok(())
    }

    /// 恢复用：直接设置内部状态（仅快照模块调用）。
    pub(crate) fn restore_parts(
        &mut self,
        tick: u64,
        ticks_executed: u64,
        rollup_chain: u64,
        rng: RngRegistry,
        allocator: OrganismIdAllocator,
        probes: BTreeMap<u64, ProbeEntity>,
    ) {
        self.tick = tick;
        self.ticks_executed = ticks_executed;
        self.rollup_chain = rollup_chain;
        self.rng = rng;
        self.allocator = allocator;
        self.probes = probes;
        self.scheduler.restore_counter(tick);
        self.recent_ticks.clear();
    }

    pub(crate) fn probes_map(&self) -> &BTreeMap<u64, ProbeEntity> {
        &self.probes
    }

    /// 恢复身份扩展段（仅快照恢复使用）。
    pub(crate) fn restore_identity(&mut self, identity: IdentityRegistry) -> Result<(), String> {
        identity.rule.validate()?;
        self.identity = identity;
        Ok(())
    }

    /// 恢复只读附身段（仅快照恢复使用）。
    ///
    /// 必须在 `restore_stage1` 之后调用：观察对象是否存活需要以恢复后的种群为准。
    /// 旧档缺失该段时得到空注册表；观察对象已不存在则标记为死亡（保留历史）。
    pub(crate) fn restore_possession(
        &mut self,
        mut possession: crate::possession::PossessionState,
    ) -> Result<(), String> {
        possession.repair();
        self.possession = possession;
        self.possession.prune_dead(&self.organisms, self.tick);
        Ok(())
    }

    /// 恢复社会生态段（仅快照恢复使用）。
    ///
    /// 旧档（v2–v5）缺失该段时得到**空社会注册表**（`enabled=false`），
    /// 不补造任何关系；派生索引在恢复后重建。
    pub(crate) fn restore_social(
        &mut self,
        mut social: crate::social::SocialState,
    ) -> Result<(), String> {
        social.params.validate()?;
        social.repair();
        social.rebuild_indexes();
        self.social = social;
        Ok(())
    }

    /// 补派生缺失的 RNG 子流（仅快照恢复使用）。
    ///
    /// Stage 5A 新增 `RngStreamId::Social`，旧档 RNG 注册表只有 6 条流；
    /// 按索引取流会越界。这里按 `(seed, id, 分支命名空间)` 派生缺失项，
    /// 已存在子流的状态不受影响。
    pub(crate) fn repair_rng_streams(&mut self) {
        if self.rng.streams().len() >= cv_core::RngStreamId::COUNT {
            return;
        }
        let seed = self.config.seed;
        let branch = self.allocator.branch_namespace() as u64;
        let missing: Vec<cv_core::RngStreamId> = cv_core::RngStreamId::ALL
            .iter()
            .copied()
            .skip(self.rng.streams().len())
            .collect();
        self.rng.append_streams(seed, branch, &missing);
    }

    /// 覆盖 Stage 1 生态运行态（仅快照恢复使用）。
    ///
    /// 必须在 `restore_parts` 之后调用：`restore_parts` 会清空 `recent_ticks`，
    /// 而这个函数只负责环境、账本、种群、档案与事件。
    pub(crate) fn restore_stage1(
        &mut self,
        state: crate::snapshot::Stage1State,
    ) -> Result<(), String> {
        self.environment = state.environment;
        self.environment_params = state.environment_params;
        self.ecology = state.ecology;
        self.allometry = state.allometry;
        self.reproduction = state.reproduction;
        self.life_history = state.life_history;
        self.ledger_policy = state.ledger_policy;
        self.max_population = if state.max_population == 0 {
            u32::MAX
        } else {
            state.max_population
        };
        self.safety_net = state.safety_net;
        self.dynamics = state.dynamics;
        self.weather = state.weather;
        self.water = state.water;
        self.behavior = state.behavior;
        self.behavior_window = state.behavior_window;
        self.last_behavior_window = state.last_behavior_window;
        self.dev_mode = state.dev_mode;
        self.broods = state.broods;
        self.funnel_window = state.funnel_window;
        self.last_funnel_window = state.last_funnel_window;
        if state.funnel_min_sample_size > 0 {
            self.funnel_min_sample_size = state.funnel_min_sample_size;
        }
        if state.funnel_window_ticks > 0 {
            self.funnel_window_ticks = state.funnel_window_ticks;
        }
        self.disaster = state.disaster;
        self.disaster_params = state.disaster_params;
        self.broadcasts = state.broadcasts;
        self.broadcasts.rebuild_indexes();
        self.ledger = state.ledger;
        self.organisms = state.organisms;
        self.archive = state.archive;
        self.events = state.events;
        self.events.rebuild_indexes();
        self.recent_births = state.recent_births;
        self.ledger_violations = state.ledger_violations;
        self.last_reproduction = None;
        self.last_balance = None;

        // 环境场必须与世界尺寸一致，否则后续逐格查询会越界。
        if self.environment.width() != self.config.map_width
            || self.environment.height() != self.config.map_height
        {
            return Err(format!(
                "快照环境场尺寸 {}x{} 与配置 {}x{} 不一致",
                self.environment.width(),
                self.environment.height(),
                self.config.map_width,
                self.config.map_height
            ));
        }

        // 旧档（v2/v3）没有动态层与水量状态：补齐数组并按当前库存重建水量基线。
        self.environment.repair_dynamic_arrays();
        if self.config.simulation_profile.dynamic_environment {
            self.weather.repair(
                self.config.map_width,
                self.config.map_height,
                &self.dynamics.weather,
            );
            self.water.repair(
                &mut self.environment,
                self.config.map_width,
                self.config.map_height,
                &self.dynamics.water,
            );
        }
        if self.ledger.water.initial == 0.0 && self.ledger.water.current == 0.0 {
            self.ledger.water = crate::ledger::WaterLedger::new(self.total_water());
        }
        Ok(())
    }
}

/// 单个 Tick 的轻量指纹：只覆盖会影响后续结果的最小状态集。
///
/// 注意：这里**不做**全网格遍历，否则 100,000 Tick 会变成 O(Tick × Cell)。
/// 地理指纹已在初始状态哈希中体现，且地理在 Stage 0 不随时间变化。
fn tick_fingerprint(
    tick: u64,
    rng: &RngRegistry,
    allocator: &OrganismIdAllocator,
    spatial: &SpatialHash,
    probes: &BTreeMap<u64, ProbeEntity>,
    organisms: &Population,
) -> u64 {
    let mut h = StableHasher::new().domain("cv.tick.v1");
    h.write_u64(tick);
    for stream in rng.streams() {
        h.write_u64(stream.draws());
    }
    h.write_u32(allocator.next_sequence());
    h.write_u64(spatial.len() as u64);
    let mut acc = 0u64;
    for probe in probes.values() {
        acc = acc
            .wrapping_mul(0x100_0000_01B3)
            .wrapping_add(probe.id.raw())
            .wrapping_add(probe.x.to_bits())
            .wrapping_add(probe.y.to_bits().rotate_left(17));
    }
    h.write_u64(acc);
    h.write_u64(organisms.state_hash());
    h.finish()
}

#[inline]
fn chain(prev: u64, next: u64, tick: u64) -> u64 {
    let mut h = StableHasher::new().domain("cv.chain.v1");
    h.write_u64(prev);
    h.write_u64(next);
    h.write_u64(tick);
    h.finish()
}

/// RNG 子流状态指纹。用于状态哈希，不读取私有字段。
fn stream_state_fingerprint(stream: &cv_core::RngStream) -> u64 {
    // 通过 JSON 序列化实际状态字段，保证哈希随真实状态变化。
    // 该操作只在报告/验收时调用，不在每 Tick 路径上。
    let json = serde_json::to_string(stream).unwrap_or_default();
    cv_core::hash::hash_bytes(json.as_bytes())
}
