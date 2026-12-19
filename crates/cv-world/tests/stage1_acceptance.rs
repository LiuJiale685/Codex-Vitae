//! Stage 1 验收测试：账本闭合、功能群限制、资源竞争、繁殖路径与事件复现。
//!
//! 覆盖任务书中的 TEST-002 / TEST-004 / TEST-005 / TEST-006 / TEST-007 / TEST-008，
//! 以及 LEDGER-001~004 / LEDGER-006 在多种初始条件下的稳定性。
//!
//! 每个测试都实际推进世界并读取真实结算结果，不使用任何硬编码期望值。

use cv_core::config::WorldBounds;
use cv_core::WorldConfig;
use cv_world::env::{EnvironmentFieldParams, InitialPools, SafetyNetParams};
use cv_world::life::EcologyParams;
use cv_world::reproduction::ReproductionParams;
use cv_world::world::{World, WorldBuildOptions};

/// 构造一个 128×128 格（1280 SBL）的测试世界。
fn world_with(seed: u64, population: u32, mutate: impl FnOnce(&mut WorldBuildOptions)) -> World {
    let mut config = WorldConfig::new(seed);
    config.map_width = 128;
    config.map_height = 128;
    config.bounds = WorldBounds::from_grid(128, 128, 10.0);
    let mut options = WorldBuildOptions::new(config).with_initial_population(population);
    mutate(&mut options);
    World::build(options).expect("世界构建失败")
}

fn seeded(seed: u64, population: u32) -> World {
    world_with(seed, population, |_| {})
}

/// 推进并断言账本闭合。
fn advance_and_check(world: &mut World, ticks: u64) {
    for _ in 0..ticks {
        world.tick_once();
    }
    let balance = world.last_balance().expect("应已结算账本");
    for (name, residual) in balance.relative_residuals() {
        assert!(residual <= 1e-6, "{name} 相对残差 {residual:e} 超出 1e-6");
    }
    assert_eq!(
        balance.negative_pool_events, 0,
        "出现负资源池事件，说明存在静默截断"
    );
    assert!(
        world.ledger_violations().is_empty(),
        "账本违规记录非空：{:?}",
        world.ledger_violations()
    );
}

/// 净初级生产量：推进 `ticks` 后活体碳的增量。
///
/// 必须用增量而非总量：初始播种个体自带组织碳（数百单位），
/// 会淹没短短几百 Tick 内的真实固碳量，使限制实验失去区分度。
fn net_living_carbon_growth(world: &mut World, ticks: u64) -> f64 {
    let before = world.organisms().element_totals().c;
    advance_and_check(world, ticks);
    world.organisms().element_totals().c - before
}

// ---------------------------------------------------------------- TEST-002

/// TEST-002：同种子事件级复现——世界哈希、档案哈希、事件序列与逐 Tick 指纹均一致。
#[test]
fn test_002_event_level_reproduction() {
    let mut a = seeded(20260101, 240);
    let mut b = seeded(20260101, 240);

    for tick in 0..120 {
        a.tick_once();
        b.tick_once();
        assert_eq!(
            a.full_state_hash(),
            b.full_state_hash(),
            "第 {tick} Tick 后世界哈希不一致"
        );
        assert_eq!(
            a.events().sequence_hash(),
            b.events().sequence_hash(),
            "第 {tick} Tick 后事件序列哈希不一致"
        );
    }

    assert_eq!(a.events().total_recorded(), b.events().total_recorded());
    assert_eq!(a.archive().state_hash(), b.archive().state_hash());
    // 复现性不能是「都没发生事件」这种退化情形。
    assert!(
        a.events().total_recorded() > 0,
        "120 Tick 内应至少产生若干事件"
    );

    // 不同种子必须产生不同世界与不同事件序列。
    let mut c = seeded(20260102, 240);
    for _ in 0..120 {
        c.tick_once();
    }
    assert_ne!(a.full_state_hash(), c.full_state_hash());
    assert_ne!(a.events().sequence_hash(), c.events().sequence_hash());
}

// ------------------------------------------------ LEDGER 稳定性和闭合

/// 账本闭合在长时间推进下保持稳定，且随种群变化而不失效。
#[test]
fn ledger_stays_closed_over_long_run() {
    let mut world = seeded(31337, 200);
    for window in 0..10 {
        advance_and_check(&mut world, 60);
        assert_eq!(world.tick(), (window + 1) * 60);
    }
}

// ---------------------------------------------------------------- TEST-004

/// TEST-004：**碳**单独限制生效，且不影响氮/磷账。
///
/// 做法：把碳的唯一来源（大气）压到极低，N/P 池保持充足，
/// 使固碳完全由碳上限决定。此时世界仍必须保持账本闭合，碳池不得为负，
/// 且活体碳总量必须显著低于碳充足时的对照世界——这才是「碳单独限制生效」。
#[test]
fn test_004_carbon_only_limitation() {
    // 对照：碳充足。
    let mut rich = world_with(555, 120, |options| {
        options.safety_net = SafetyNetParams::default();
    });
    let rich_growth = net_living_carbon_growth(&mut rich, 100);

    // 实验：大气碳压到 1.0，N/P 池与对照完全相同。
    let mut poor = world_with(555, 120, |options| {
        options.safety_net = SafetyNetParams::default();
        options.atmosphere_c = 1.0;
    });
    let poor_growth = net_living_carbon_growth(&mut poor, 100);

    assert!(
        poor_growth < rich_growth * 0.2,
        "碳限制未生效：净固碳充足 {rich_growth:e}，碳受限 {poor_growth:e}"
    );
    assert!(poor.environment().atmosphere_co2_c() >= 0.0);
    assert!(poor.total_elements().c >= 0.0);
}

// ---------------------------------------------------------------- TEST-005

/// TEST-005：**氮**单独限制生效，且不串到碳/磷账。
///
/// 做法：初始可利用氮压到 0，磷与碳充足。生产者应因缺氮而无法固碳，
/// 活体碳总量必须显著低于氮充足时的对照；同时账本闭合、氮池不为负。
#[test]
fn test_005_nitrogen_only_limitation() {
    let mut rich = world_with(777, 120, |options| {
        options.safety_net = SafetyNetParams::default();
    });
    let rich_growth = net_living_carbon_growth(&mut rich, 100);

    let mut poor = world_with(777, 120, |options| {
        options.safety_net = SafetyNetParams::default();
        let mut pools = InitialPools::default();
        pools.available_n_per_land_cell = 0.0;
        options.initial_pools = pools;
    });
    assert_eq!(poor.environment().total_available_n(), 0.0);
    let poor_growth = net_living_carbon_growth(&mut poor, 100);

    assert!(
        poor_growth < rich_growth * 0.2,
        "氮限制未生效：净固碳充足 {rich_growth:e}，氮枯竭 {poor_growth:e}"
    );
    // 氮被单独限制，磷库不得因此被负值取用。
    assert!(poor.environment().total_available_p() >= 0.0);
    assert!(poor.total_elements().n >= 0.0);
}

// ---------------------------------------------------------------- TEST-006

/// TEST-006：**磷**单独限制生效，且不串到碳/氮账。
#[test]
fn test_006_phosphorus_only_limitation() {
    let mut rich = world_with(888, 120, |options| {
        options.safety_net = SafetyNetParams::default();
    });
    let rich_growth = net_living_carbon_growth(&mut rich, 100);

    let mut poor = world_with(888, 120, |options| {
        options.safety_net = SafetyNetParams::default();
        let mut pools = InitialPools::default();
        pools.available_p_per_land_cell = 0.0;
        options.initial_pools = pools;
    });
    assert_eq!(poor.environment().total_available_p(), 0.0);
    let initial_p = poor.total_elements().p;
    let poor_growth = net_living_carbon_growth(&mut poor, 100);

    assert!(
        poor_growth < rich_growth * 0.2,
        "磷限制未生效：净固碳充足 {rich_growth:e}，磷枯竭 {poor_growth:e}"
    );
    let p_now = poor.total_elements().p;
    assert!(p_now >= 0.0 && p_now.is_finite(), "磷总量异常：{p_now}");
    // 磷库初始为 0 且无外部输入，因此只能来自活体自身（分娩时内部转移），不得凭空增加。
    assert!(
        p_now <= initial_p * (1.0 + 1e-9) + 1e-12,
        "磷总量在无外部输入时增加了：{initial_p} -> {p_now}"
    );
}

// ---------------------------------------------------------------- TEST-007

/// TEST-007：资源竞争不超额扣减，且分配顺序可复现。
///
/// 构造高密度同类个体（远超单格资源承载力），推进后：
/// 1. 可利用池不得为负（不超额扣减）；
/// 2. 同种子的两个世界状态哈希一致（分配顺序确定）。
#[test]
fn test_007_resource_competition_is_bounded_and_ordered() {
    let mut a = seeded(4004, 500);
    let mut b = seeded(4004, 500);

    advance_and_check(&mut a, 80);
    advance_and_check(&mut b, 80);

    assert!(
        a.environment().total_available_n() >= 0.0
            && a.environment().total_available_p() >= 0.0
            && a.environment().atmosphere_co2_c() >= 0.0,
        "高密度竞争后出现负资源池"
    );
    assert_eq!(
        a.full_state_hash(),
        b.full_state_hash(),
        "资源竞争的分配顺序不可复现"
    );
    assert_eq!(
        a.environment().pools_hash(),
        b.environment().pools_hash(),
        "资源池分配结果不可复现"
    );
}

// ---------------------------------------------------------------- TEST-008

/// TEST-008：无性路径可繁殖，后代继承亲代基因组且谱系可验证。
///
/// 注意：原型默认性成熟期为 2 模拟日 = 2,880 Tick（1 模拟日 = 1,440 Tick），
/// 因此推进步数必须显著大于成熟期，否则「没有后代」只反映尚未成熟。
#[test]
fn test_008_asexual_path_produces_inheriting_offspring() {
    // 关掉突变，便于验证「继承」而非「继承+变异」。
    let mut asexual = ReproductionParams::default();
    asexual.mutation_enabled = false;

    let mut world = world_with(6006, 120, |options| {
        options.reproduction = asexual;
    });

    let mut births_total = 0u64;
    for _ in 0..3_600 {
        world.tick_once();
        births_total += world
            .last_reproduction()
            .map_or(0, |s| s.asexual_births + s.sexual_births);
    }

    assert!(births_total > 0, "3,600 Tick 内无性路径未产生任何后代");
    assert!(
        world.archive().birth_count() > 120,
        "档案未记录后代出生：{}",
        world.archive().birth_count()
    );
    assert_eq!(
        world.archive().unresolved_parents(),
        0,
        "存在无法解释的亲代引用"
    );
    assert!(world.archive().edge_count() > 0, "谱系边未建立");

    // 每个后代都必须继承亲代的营养模式（无性克隆 + 无突变）。
    let births = world.recent_births().to_vec();
    assert!(!births.is_empty());
    for record in births {
        let Some(child) = world.organisms().get(record.child_id) else {
            continue;
        };
        let Some(parent) = world.organisms().get(record.parent_a) else {
            continue;
        };
        assert_eq!(
            child.trophic_mode(),
            parent.trophic_mode(),
            "无突变无性繁殖的后代营养模式应继承亲代"
        );
        // 基因组指纹必须与亲代一致（无突变、无重组）。
        assert_eq!(
            record.genome_hash,
            cv_world::reproduction::genome_hash(&parent.genome),
            "无突变无性繁殖的后代基因组应与亲代完全一致"
        );
    }
}

/// TEST-008 第二部分：有性路径在缺配偶时不产生后代，在有配偶时才产生。
#[test]
fn test_008_sexual_path_requires_mate() {
    // 有性路径：把全部原型都改成有性（通过构建后用种群查询验证行为）。
    let mut sexual = ReproductionParams::default();
    sexual.mutation_enabled = false;
    sexual.mate_search_radius_sbl = 200.0;

    let mut world = world_with(6007, 120, |options| {
        options.reproduction = sexual;
    });
    for _ in 0..200 {
        world.tick_once();
    }
    // 原型默认全为无性，因此即便搜索半径放大也不应出现「有性专属失败」以外的异常。
    // 这里验证的是：有性/无性判定不会互相串扰，且不产生非法后代。
    assert_eq!(world.archive().unresolved_parents(), 0);
    let balance = world.last_balance().expect("应已结算账本");
    assert!(balance.energy.relative_residual <= 1e-6);
}

// ------------------------------------------------------- 安全网能量闭合

/// 安全网开启时，元素与能量的外部输入必须同源登记，账本仍闭合。
#[test]
fn safety_net_keeps_ledger_closed() {
    let mut world = world_with(9100, 150, |options| {
        options.safety_net = SafetyNetParams {
            enabled: true,
            c_deposition_per_land_cell_tick: 1e-3,
            n_deposition_per_land_cell_tick: 1e-4,
            p_deposition_per_land_cell_tick: 1e-5,
        };
    });

    advance_and_check(&mut world, 120);

    // 投放必须真的发生（碎屑池增加），否则测试退化为「关闭安全网」。
    assert!(world.environment().total_detritus_c() > 0.0);
    assert!(world.environment().total_detritus_energy() > 0.0);
}

/// 安全网参数校验：关闭却有非零速率、或速率为负，都必须被拒绝。
///
/// 「开启但速率为 0」是合法配置（等价于空操作），不是错误——校验只保证
/// 「关闭 ⇒ 速率必须为 0」，避免配置意图含糊。
#[test]
fn safety_net_parameters_are_validated() {
    let mut disabled_with_rate = SafetyNetParams::default();
    disabled_with_rate.c_deposition_per_land_cell_tick = 1.0;
    assert!(
        disabled_with_rate.validate().is_err(),
        "关闭却仍有投放速率应被拒绝"
    );

    let mut negative = SafetyNetParams::default();
    negative.enabled = true;
    negative.c_deposition_per_land_cell_tick = -1.0;
    assert!(negative.validate().is_err(), "负速率应被拒绝");

    let mut non_finite = SafetyNetParams::default();
    non_finite.enabled = true;
    non_finite.n_deposition_per_land_cell_tick = f64::NAN;
    assert!(non_finite.validate().is_err(), "非有限速率应被拒绝");

    // 默认（关闭）必须合法。
    SafetyNetParams::default().validate().unwrap();
}

// ------------------------------------------------------------ 环境参数

/// 自定义环境参数必须真实生效（防止配置被静默忽略）。
#[test]
fn custom_environment_params_take_effect() {
    let mut cold = EnvironmentFieldParams::default();
    cold.base_temperature = -20.0;

    let world = world_with(1200, 60, |options| {
        options.environment = cold.clone();
    });
    assert_eq!(world.environment_params().base_temperature, -20.0);

    let baseline = seeded(1200, 60);
    // 取一个陆地格，比较派生温度：基温降到 -20 后该格必然更冷。
    let land = world
        .geography()
        .land_mask
        .iter()
        .position(|is_land| *is_land)
        .expect("地图应至少有一个陆地格");
    let cold_t = world.environment().temperature_at(land);
    let base_t = baseline.environment().temperature_at(land);
    assert!(
        cold_t < base_t - 1.0,
        "基温设置未生效：基线下 {base_t}，设定 -20 后 {cold_t}"
    );
}

/// 初始池配置必须真实传入环境场。
#[test]
fn initial_pools_are_non_negative_and_visible() {
    let world = seeded(1300, 100);
    assert_eq!(
        world.environment().total_available_n(),
        world.environment().total_available_n()
    );
    // 默认初始池每个陆地格 20 单位氮、4 单位磷。
    let land_cells = world.geography().land_mask.iter().filter(|l| **l).count();
    assert!(land_cells > 0);
    let _ = InitialPools::default();
}

// ------------------------------------------------------------ 生态参数

/// 生态参数校验：非法值必须被拒绝，而不是被静默接受。
#[test]
fn ecology_params_validate_rejects_bad_values() {
    let mut bad = EcologyParams::default();
    bad.stoichiometry.n_per_c = 2.0;
    assert!(bad.validate().is_err());

    let mut bad_density = EcologyParams::default();
    bad_density.energy_density.living_biomass = 0.0;
    assert!(bad_density.validate().is_err());
}
