//! 区域灾害：洪水 / 热浪 / 寒潮 / 野火（Stage 3）。
//!
//! 状态机：`Idle → Precursor → Active → Receding → Recovering → Idle`。
//! 每 `eval_interval_ticks` 评估一次；实例绑定一个天气区域，因此影响只落在
//! 该区域格集合内。阶段切换由世界写 `EventKind::DisasterPhase` 事件，
//! 播报层按 `(event_id, phase)` 幂等派生。
//!
//! 数值全部为原型默认，未校准。

use serde::{Deserialize, Serialize};

use cv_core::RngStream;

/// 灾害类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisasterKind {
    Flood,
    Heatwave,
    Coldwave,
    Wildfire,
}

impl DisasterKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DisasterKind::Flood => "flood",
            DisasterKind::Heatwave => "heatwave",
            DisasterKind::Coldwave => "coldwave",
            DisasterKind::Wildfire => "wildfire",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            DisasterKind::Flood => 0,
            DisasterKind::Heatwave => 1,
            DisasterKind::Coldwave => 2,
            DisasterKind::Wildfire => 3,
        }
    }
}

/// 灾害阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisasterPhase {
    Idle,
    Precursor,
    Active,
    Receding,
    Recovering,
}

impl DisasterPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            DisasterPhase::Idle => "idle",
            DisasterPhase::Precursor => "precursor",
            DisasterPhase::Active => "active",
            DisasterPhase::Receding => "receding",
            DisasterPhase::Recovering => "recovering",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            DisasterPhase::Idle => 0,
            DisasterPhase::Precursor => 1,
            DisasterPhase::Active => 2,
            DisasterPhase::Receding => 3,
            DisasterPhase::Recovering => 4,
        }
    }
}

/// 灾害参数（`disaster` 段）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DisasterParams {
    pub enabled: bool,
    /// 评估间隔（Tick）。
    pub eval_interval_ticks: u64,
    /// 单次灾害最小持续（Active 阶段）。
    pub min_duration_ticks: u64,
    pub precursor_ticks: u64,
    pub receding_ticks: u64,
    pub recovering_ticks: u64,
    /// 同时活跃的灾害上限。
    pub max_active: u32,
    /// 每次评估触发灾害的概率（原型默认）。
    pub trigger_probability: f64,
    /// 热浪温度偏移。
    pub heatwave_temperature_offset: f64,
    /// 寒潮温度偏移。
    pub coldwave_temperature_offset: f64,
    /// 洪水水分偏移。
    pub flood_moisture_offset: f64,
    /// 野火光照乘子。
    pub wildfire_light_multiplier: f64,
    /// 野火每 Tick 燃烧碎屑碳的比例。
    pub wildfire_burn_fraction: f64,
}

impl Default for DisasterParams {
    fn default() -> Self {
        Self {
            enabled: false,
            eval_interval_ticks: 120,
            min_duration_ticks: 720,
            precursor_ticks: 60,
            receding_ticks: 60,
            recovering_ticks: 60,
            max_active: 2,
            trigger_probability: 0.02,
            heatwave_temperature_offset: 0.35,
            coldwave_temperature_offset: -0.35,
            flood_moisture_offset: 0.35,
            wildfire_light_multiplier: 0.55,
            wildfire_burn_fraction: 0.05,
        }
    }
}

impl DisasterParams {
    pub fn validate(&self) -> Result<(), String> {
        if self.eval_interval_ticks == 0 {
            return Err("disaster.eval_interval_ticks 必须为正".to_string());
        }
        if self.min_duration_ticks == 0 {
            return Err("disaster.min_duration_ticks 必须为正".to_string());
        }
        if self.precursor_ticks == 0 || self.receding_ticks == 0 || self.recovering_ticks == 0 {
            return Err("disaster 各阶段时长必须为正".to_string());
        }
        if self.max_active == 0 {
            return Err("disaster.max_active 必须 ≥ 1".to_string());
        }
        if !(0.0..=1.0).contains(&self.trigger_probability) {
            return Err("disaster.trigger_probability 必须在 0–1".to_string());
        }
        for (name, v) in [
            ("heatwave_temperature_offset", self.heatwave_temperature_offset),
            ("coldwave_temperature_offset", self.coldwave_temperature_offset),
            ("flood_moisture_offset", self.flood_moisture_offset),
            ("wildfire_light_multiplier", self.wildfire_light_multiplier),
            ("wildfire_burn_fraction", self.wildfire_burn_fraction),
        ] {
            if !v.is_finite() {
                return Err(format!("disaster.{name} 必须为有限值"));
            }
        }
        if !(0.0..=1.0).contains(&self.wildfire_light_multiplier) {
            return Err("disaster.wildfire_light_multiplier 必须在 0–1".to_string());
        }
        if !(0.0..=1.0).contains(&self.wildfire_burn_fraction) {
            return Err("disaster.wildfire_burn_fraction 必须在 0–1".to_string());
        }
        Ok(())
    }
}

/// 一个灾害实例。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisasterInstance {
    pub instance_id: u64,
    pub kind: DisasterKind,
    /// 区域索引（天气区域网格）。
    pub region: u32,
    pub region_cells: u32,
    pub region_side: u32,
    pub phase: DisasterPhase,
    pub phase_start_tick: u64,
    pub phase_end_tick: u64,
    pub intensity: f64,
}

/// 阶段切换记录（世界据此写事件）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisasterPhaseChange {
    pub instance_id: u64,
    pub kind: DisasterKind,
    pub region: u32,
    pub phase: DisasterPhase,
    pub tick: u64,
}

/// 灾害总状态（进快照）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisasterState {
    next_instance_id: u64,
    last_eval_tick: u64,
    instances: Vec<DisasterInstance>,
}

impl Default for DisasterState {
    fn default() -> Self {
        Self {
            next_instance_id: 1,
            last_eval_tick: 0,
            instances: Vec::new(),
        }
    }
}

impl DisasterState {
    pub fn instances(&self) -> &[DisasterInstance] {
        &self.instances
    }

    /// 推进状态机并返回本 Tick 的阶段切换。
    pub fn advance(
        &mut self,
        tick: u64,
        params: &DisasterParams,
        region_side: u32,
    ) -> Vec<DisasterPhaseChange> {
        let mut changes = Vec::new();
        for inst in &mut self.instances {
            while tick >= inst.phase_end_tick {
                let next = match inst.phase {
                    DisasterPhase::Precursor => DisasterPhase::Active,
                    DisasterPhase::Active => DisasterPhase::Receding,
                    DisasterPhase::Receding => DisasterPhase::Recovering,
                    DisasterPhase::Recovering => DisasterPhase::Idle,
                    DisasterPhase::Idle => DisasterPhase::Idle,
                };
                let duration = match next {
                    DisasterPhase::Active => params.min_duration_ticks,
                    DisasterPhase::Receding => params.receding_ticks,
                    DisasterPhase::Recovering => params.recovering_ticks,
                    _ => 1,
                };
                inst.phase = next;
                inst.phase_start_tick = tick;
                inst.phase_end_tick = tick + duration.max(1);
                changes.push(DisasterPhaseChange {
                    instance_id: inst.instance_id,
                    kind: inst.kind,
                    region: inst.region,
                    phase: next,
                    tick,
                });
                if next == DisasterPhase::Idle {
                    break;
                }
            }
        }
        self.instances.retain(|i| i.phase != DisasterPhase::Idle);
        let _ = region_side;
        changes
    }

    /// 每 `eval_interval_ticks` 触发一次局部灾害。
    pub fn evaluate(
        &mut self,
        tick: u64,
        params: &DisasterParams,
        rng: &mut RngStream,
        region_side: u32,
        temperature_offset: f64,
    ) -> Vec<DisasterPhaseChange> {
        if !params.enabled || rng.next_f64() >= params.trigger_probability {
            self.last_eval_tick = tick;
            return Vec::new();
        }
        if self.instances.len() >= params.max_active as usize || region_side == 0 {
            self.last_eval_tick = tick;
            return Vec::new();
        }
        let kind = if temperature_offset > 0.15 {
            DisasterKind::Heatwave
        } else if temperature_offset < -0.15 {
            DisasterKind::Coldwave
        } else if rng.next_f64() < 0.5 {
            DisasterKind::Flood
        } else {
            DisasterKind::Wildfire
        };
        let region = (rng.next_f64() * (region_side * region_side) as f64) as u32;
        let instance = DisasterInstance {
            instance_id: self.next_instance_id.max(1),
            kind,
            region,
            region_cells: 0,
            region_side,
            phase: DisasterPhase::Precursor,
            phase_start_tick: tick,
            phase_end_tick: tick + params.precursor_ticks.max(1),
            intensity: rng.range_f64(0.3, 1.0),
        };
        self.next_instance_id = instance.instance_id + 1;
        self.last_eval_tick = tick;
        let change = DisasterPhaseChange {
            instance_id: instance.instance_id,
            kind: instance.kind,
            region: instance.region,
            phase: DisasterPhase::Precursor,
            tick,
        };
        self.instances.push(instance);
        vec![change]
    }

    pub fn last_eval_tick(&self) -> u64 {
        self.last_eval_tick
    }

    /// 单元格的灾害效果：返回 (温度偏移, 水分偏移, 光照乘子)。
    pub fn effect_at(&self, x: u32, y: u32, region_cells: u32) -> (f64, f64, f64) {
        let mut temp = 0.0;
        let mut moisture = 0.0;
        let mut light = 1.0;
        for inst in &self.instances {
            if inst.phase != DisasterPhase::Active {
                continue;
            }
            let side = inst.region_side.max(1);
            let rx = (inst.region % side) as u32;
            let ry = (inst.region / side) as u32;
            let cx = x / region_cells.max(1);
            let cy = y / region_cells.max(1);
            if cx != rx || cy != ry {
                continue;
            }
            match inst.kind {
                DisasterKind::Heatwave => {
                    temp += 0.35 * inst.intensity;
                    moisture -= 0.2 * inst.intensity;
                }
                DisasterKind::Coldwave => {
                    temp -= 0.35 * inst.intensity;
                }
                DisasterKind::Flood => {
                    moisture += 0.35 * inst.intensity;
                }
                DisasterKind::Wildfire => {
                    light *= 0.55;
                }
            }
        }
        (temp, moisture, light)
    }

    /// 是否处于野火 Active 阶段（用于燃烧碎屑）。
    pub fn wildfire_active_at(&self, x: u32, y: u32, region_cells: u32) -> bool {
        self.instances.iter().any(|inst| {
            if inst.phase != DisasterPhase::Active || inst.kind != DisasterKind::Wildfire {
                return false;
            }
            let side = inst.region_side.max(1);
            let rx = inst.region % side;
            let ry = inst.region / side;
            x / region_cells.max(1) == rx && y / region_cells.max(1) == ry
        })
    }

    pub fn state_hash(&self) -> u64 {
        let mut h = cv_core::hash::StableHasher::new().domain("cv.disaster.v1");
        h.write_u64(self.next_instance_id);
        h.write_u64(self.last_eval_tick);
        for inst in &self.instances {
            h.write_u64(inst.instance_id);
            h.write_byte(inst.kind.code());
            h.write_u32(inst.region);
            h.write_byte(inst.phase.code());
            h.write_u64(inst.phase_end_tick);
            h.write_f64(inst.intensity);
        }
        h.finish()
    }
}
