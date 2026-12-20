//! 发育模式（卵生 / 胎生）与育幼池（ADR-0030 预留编号）。
//!
//! 边界：
//! - 发育模式是 Genome v0 的唯一新增枚举字段，不扩性状；
//! - 卵/胚胎是真实水库：C/N/P、能量、水都进入世界总量，孵化/分娩只是内部转移；
//! - 卵失败时物质进入同格碎屑、水回土壤，能量按碎屑密度折算并登记耗散；
//! - 生产者按孢子/种子口径单列 `external_seed`，不参与卵生/胎生统计。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use cv_core::{GenomeV0, OrganismId};

pub use cv_core::DevelopmentMode;

/// 发育参数（`dev_mode` 段，原型默认）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DevModeParams {
    /// 是否启用延迟育幼（卵/妊娠）。关闭时保持 Stage 1 即时出生语义。
    pub enabled: bool,
    /// 卵孵化时长（Tick）。
    pub incubation_ticks: u64,
    /// 妊娠时长（Tick）。
    pub gestation_ticks: u64,
    /// 重组时切换发育模式的概率（DEV-011）。
    pub mode_switch_probability: f64,
    /// 卵孵化最低温度（归一化）。
    pub egg_min_temperature: f64,
    /// 卵孵化最高温度（归一化）。
    pub egg_max_temperature: f64,
    /// 卵孵化最低土壤水分 [0,1]。
    pub egg_min_moisture: f64,
    /// 妊娠期额外维持代谢倍数（DEV-009）。
    pub gestation_extra_maintenance: f64,
    /// 允许有性繁殖的原型 ID（为空表示不改变原型）。
    pub sexual_archetypes: Vec<String>,
    /// 初始为胎生的原型 ID（为空表示全部卵生）。
    pub viviparity_archetypes: Vec<String>,
}

impl Default for DevModeParams {
    fn default() -> Self {
        Self {
            enabled: false,
            incubation_ticks: 4320,
            gestation_ticks: 2880,
            mode_switch_probability: 1e-5,
            egg_min_temperature: 0.2,
            egg_max_temperature: 1.8,
            egg_min_moisture: 0.15,
            gestation_extra_maintenance: 1.3,
            sexual_archetypes: Vec::new(),
            viviparity_archetypes: Vec::new(),
        }
    }
}

impl DevModeParams {
    pub fn validate(&self) -> Result<(), String> {
        if self.incubation_ticks == 0 {
            return Err("dev_mode.incubation_ticks 必须为正".to_string());
        }
        if self.gestation_ticks == 0 {
            return Err("dev_mode.gestation_ticks 必须为正".to_string());
        }
        if !(0.0..=1.0).contains(&self.mode_switch_probability) {
            return Err("dev_mode.mode_switch_probability 必须在 0–1".to_string());
        }
        if !(self.egg_min_temperature.is_finite()
            && self.egg_max_temperature.is_finite()
            && self.egg_min_temperature < self.egg_max_temperature)
        {
            return Err("dev_mode 卵孵化温度区间无效".to_string());
        }
        if !(0.0..=1.0).contains(&self.egg_min_moisture) {
            return Err("dev_mode.egg_min_moisture 必须在 0–1".to_string());
        }
        if !(self.gestation_extra_maintenance >= 1.0) {
            return Err("dev_mode.gestation_extra_maintenance 必须 ≥ 1".to_string());
        }
        Ok(())
    }
}

/// 育幼类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BroodKind {
    Egg,
    Pregnancy,
}

impl BroodKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BroodKind::Egg => "oviparity",
            BroodKind::Pregnancy => "viviparity",
        }
    }
}

/// 一窝卵 / 一次妊娠。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Brood {
    pub brood_id: u64,
    pub kind: BroodKind,
    pub parent_a: OrganismId,
    pub parent_b: Option<OrganismId>,
    pub start_tick: u64,
    pub due_tick: u64,
    /// 孵化/分娩地点。
    pub x: f64,
    pub y: f64,
    /// 每个后代的基因组。
    pub genomes: Vec<GenomeV0>,
    /// 育幼池中的物质与能量（全部计入世界总量）。
    pub mass_c: f64,
    pub mass_n: f64,
    pub mass_p: f64,
    pub energy: f64,
    pub water: f64,
}

impl Brood {
    pub fn offspring_count(&self) -> usize {
        self.genomes.len()
    }

    pub fn state_hash(&self, h: &mut cv_core::hash::StableHasher) {
        h.write_u64(self.brood_id);
        h.write_byte(match self.kind {
            BroodKind::Egg => 0,
            BroodKind::Pregnancy => 1,
        });
        h.write_u64(self.parent_a.raw());
        h.write_u64(self.parent_b.map(|p| p.raw()).unwrap_or(u64::MAX));
        h.write_u64(self.start_tick);
        h.write_u64(self.due_tick);
        h.write_f64(self.x);
        h.write_f64(self.y);
        h.write_u32(self.genomes.len() as u32);
        h.write_f64(self.mass_c);
        h.write_f64(self.mass_n);
        h.write_f64(self.mass_p);
        h.write_f64(self.energy);
        h.write_f64(self.water);
    }
}

/// 育幼池（世界级，进快照）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BroodPools {
    next_id: u64,
    broods: BTreeMap<u64, Brood>,
}

impl BroodPools {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            broods: BTreeMap::new(),
        }
    }

    pub fn insert(&mut self, mut brood: Brood) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        brood.brood_id = id;
        self.broods.insert(id, brood);
        id
    }

    pub fn remove(&mut self, id: u64) -> Option<Brood> {
        self.broods.remove(&id)
    }

    pub fn get(&self, id: u64) -> Option<&Brood> {
        self.broods.get(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Brood> {
        self.broods.values()
    }

    pub fn len(&self) -> usize {
        self.broods.len()
    }

    pub fn is_empty(&self) -> bool {
        self.broods.is_empty()
    }

    /// 待出生后代数（用于容量上限判定）。
    pub fn pending_offspring(&self) -> u64 {
        self.broods
            .values()
            .map(|b| b.genomes.len() as u64)
            .sum()
    }

    pub fn total_c(&self) -> f64 {
        self.broods.values().map(|b| b.mass_c).sum()
    }

    pub fn total_n(&self) -> f64 {
        self.broods.values().map(|b| b.mass_n).sum()
    }

    pub fn total_p(&self) -> f64 {
        self.broods.values().map(|b| b.mass_p).sum()
    }

    pub fn total_energy(&self) -> f64 {
        self.broods.values().map(|b| b.energy).sum()
    }

    pub fn total_water(&self) -> f64 {
        self.broods.values().map(|b| b.water).sum()
    }

    pub fn state_hash(&self) -> u64 {
        let mut h = cv_core::hash::StableHasher::new().domain("cv.broods.v1");
        h.write_u64(self.next_id);
        h.write_u64(self.broods.len() as u64);
        for b in self.broods.values() {
            b.state_hash(&mut h);
        }
        h.finish()
    }
}
