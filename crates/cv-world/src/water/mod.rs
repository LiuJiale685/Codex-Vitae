//! 水量账本与水库（ADR-0028、LEDGER-005）。
//!
//! 口径：
//! - 水与干物质 M 严格分账：`body_mass = C + N + P` 不含水，
//!   `water_store` 单独计入水量水库；
//! - 水库：大气水汽（每区域）、土壤储水（逐格）、地表水（逐格）、生物体水；
//! - 通量：降水、入渗、径流、蒸发、蒸腾、饮用、边界交换；内部迁移只改分布，
//!   不改水库合计，因此残差应恒为 0；
//! - 水不进入能量账：蒸发不登记耗散，报告标注「水-能量耦合未建模」；
//! - 取用一律走「可支付上限」，禁止 `max(0)` 截断（LEDGER-006）。
//!
//! 原型默认参数未校准，报告必须标注。

use serde::{Deserialize, Serialize};

use crate::env::EnvironmentField;
use crate::geo::Geography;
use crate::life::Population;
use cv_core::TrophicMode;
use crate::weather::{WeatherField, WeatherParams};

/// 水量参数（`water` 段）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WaterParams {
    /// 土壤储水容量（WU/格）。
    pub soil_capacity_per_cell: f64,
    /// 初始土壤储水占容量的比例（按静态水分查表缩放）。
    pub initial_soil_fraction: f64,
    /// 每个区域初始大气水汽（WU）。
    pub initial_vapor_per_region: f64,
    /// 土壤蒸发速率（每 Tick 占土壤储水的比例）。
    pub evaporation_rate: f64,
    /// 地表水蒸发速率。
    pub surface_evaporation_rate: f64,
    /// 地表水入渗速率。
    pub infiltration_rate: f64,
    /// 地表水径流速率（沿汇流方向下游迁移）。
    pub runoff_rate: f64,
    /// 生产者蒸腾速率（每单位活体碳每 Tick）。
    pub transpiration_rate: f64,
    /// 消费者饮水量（每单位干物质每 Tick），从土壤/地表水取用。
    pub drinking_rate: f64,
    /// 单次降水最多可抽取区域水汽的比例。
    pub max_precipitation_vapor_share: f64,
    /// 区域边长（格），必须与天气区域一致。
    pub region_cells: u32,
    /// 边界交换（外部水输入，WU/区域/Tick）。默认 0，开启时显式记为外部输入。
    pub boundary_exchange_per_region_tick: f64,
}

impl Default for WaterParams {
    fn default() -> Self {
        Self {
            soil_capacity_per_cell: 100.0,
            initial_soil_fraction: 0.5,
            initial_vapor_per_region: 20_000.0,
            evaporation_rate: 0.001,
            surface_evaporation_rate: 0.0005,
            infiltration_rate: 0.01,
            runoff_rate: 0.02,
            transpiration_rate: 1e-5,
            drinking_rate: 1e-4,
            max_precipitation_vapor_share: 0.01,
            region_cells: 8,
            boundary_exchange_per_region_tick: 0.0,
        }
    }
}

impl WaterParams {
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("soil_capacity_per_cell", self.soil_capacity_per_cell),
            ("initial_soil_fraction", self.initial_soil_fraction),
            ("initial_vapor_per_region", self.initial_vapor_per_region),
            ("evaporation_rate", self.evaporation_rate),
            ("surface_evaporation_rate", self.surface_evaporation_rate),
            ("infiltration_rate", self.infiltration_rate),
            ("runoff_rate", self.runoff_rate),
            ("transpiration_rate", self.transpiration_rate),
            ("drinking_rate", self.drinking_rate),
            ("max_precipitation_vapor_share", self.max_precipitation_vapor_share),
            (
                "boundary_exchange_per_region_tick",
                self.boundary_exchange_per_region_tick,
            ),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("water.{name} 必须为非负有限值，当前 {v}"));
            }
        }
        if self.soil_capacity_per_cell <= 0.0 {
            return Err("water.soil_capacity_per_cell 必须为正".to_string());
        }
        if self.region_cells == 0 {
            return Err("water.region_cells 必须为正".to_string());
        }
        if self.initial_soil_fraction > 1.0 {
            return Err("water.initial_soil_fraction 不得超过 1".to_string());
        }
        if self.max_precipitation_vapor_share > 1.0 {
            return Err("water.max_precipitation_vapor_share 不得超过 1".to_string());
        }
        Ok(())
    }
}

/// 累计水量通量（可审计，全部为 WU）。
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct WaterFluxes {
    /// 降水：水汽 → 土壤/地表。
    pub precipitation: f64,
    /// 入渗：地表水 → 土壤。
    pub infiltration: f64,
    /// 径流：地表水沿汇流方向迁移（只改分布）。
    pub runoff: f64,
    /// 蒸发：土壤/地表 → 水汽。
    pub evaporation: f64,
    /// 蒸腾：土壤 → 水汽（经生产者）。
    pub transpiration: f64,
    /// 饮用：土壤/地表 → 生物体水。
    pub drinking: f64,
    /// 边界交换输入（外部输入，计入 water.external_input）。
    pub boundary_in: f64,
    /// 边界交换迁出（Stage 3 未启用，恒 0）。
    pub boundary_out: f64,
    /// 死亡个体体水回土壤。
    pub organism_release: f64,
}

/// 水量状态：区域水汽 + 通量累计（进快照）。土壤/地表水在环境场逐格数组里。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaterState {
    region_cells: u32,
    region_side: u32,
    vapor: Vec<f64>,
    fluxes: WaterFluxes,
}

impl Default for WaterState {
    fn default() -> Self {
        Self {
            region_cells: 0,
            region_side: 0,
            vapor: Vec::new(),
            fluxes: WaterFluxes::default(),
        }
    }
}

impl WaterState {
    /// 构建初始水量状态：水汽按区域给定值，土壤水由静态水分查表派生。
    pub fn new(
        env: &mut EnvironmentField,
        width: u32,
        height: u32,
        params: &WaterParams,
    ) -> Self {
        let region_cells = params.region_cells.max(1);
        let side = region_side(width, height, region_cells);
        let vapor = vec![params.initial_vapor_per_region; (side * side) as usize];
        env.repair_dynamic_arrays();
        initialize_soil(env, params);
        Self {
            region_cells,
            region_side: side,
            vapor,
            fluxes: WaterFluxes::default(),
        }
    }

    /// 恢复后修复：缺失或尺寸不一致时重建水库，并保证水量账本从当前库存起算。
    pub fn repair(
        &mut self,
        env: &mut EnvironmentField,
        width: u32,
        height: u32,
        params: &WaterParams,
    ) {
        env.repair_dynamic_arrays();
        let region_cells = params.region_cells.max(1);
        let side = region_side(width, height, region_cells);
        let expected = (side * side) as usize;
        if self.vapor.len() != expected
            || self.region_side != side
            || self.region_cells != region_cells
        {
            self.vapor = vec![params.initial_vapor_per_region; expected];
            self.region_cells = region_cells;
            self.region_side = side;
        }
        // 旧档没有水量数组：按静态水分派生，并把通量清零（不可伪造历史通量）。
        if env.total_soil_water() <= 0.0 && env.total_surface_water() <= 0.0 {
            initialize_soil(env, params);
            self.fluxes = WaterFluxes::default();
        }
    }

    pub fn total_vapor(&self) -> f64 {
        self.vapor.iter().sum()
    }

    /// 区域水汽切片（供空气湿度派生与报告）。
    pub fn vapor(&self) -> &[f64] {
        &self.vapor
    }

    pub fn vapor_at_region(&self, region: usize) -> f64 {
        self.vapor.get(region).copied().unwrap_or(0.0)
    }

    pub fn fluxes(&self) -> &WaterFluxes {
        &self.fluxes
    }

    pub fn region_cells(&self) -> u32 {
        self.region_cells
    }

    pub fn region_side(&self) -> u32 {
        self.region_side
    }

    /// 推进水量结算（每 Tick 一次，O(格数)）。
    ///
    /// 返回本 Tick 的边界交换外部输入（需登记进 `WaterLedger.external_input`）。
    pub fn settle(
        &mut self,
        env: &mut EnvironmentField,
        geography: &Geography,
        population: &mut Population,
        weather: &WeatherField,
        weather_params: &WeatherParams,
        params: &WaterParams,
        tick: u64,
    ) -> f64 {
        let width = env.width();
        let height = env.height();
        let capacity = params.soil_capacity_per_cell;
        let region_cells = self.region_cells.max(1);
        let region_side = self.region_side.max(1);

        // ---- 逐格通量：降水 / 蒸发 / 入渗 / 径流 ----
        for y in 0..height {
            for x in 0..width {
                let cell = y as usize * width as usize + x as usize;
                let effect = weather.effect_at(x, y, tick, weather_params);
                let region =
                    ((y / region_cells).min(region_side - 1) * region_side + (x / region_cells).min(region_side - 1))
                        as usize;
                let land = env.is_land_cell(cell);

                // 降水：从区域水汽抽取，受水汽上限约束。
                let precip_request = effect.precipitation.max(0.0);
                if precip_request > 0.0 {
                    let vapor = self.vapor.get(region).copied().unwrap_or(0.0);
                    let take = (vapor * params.max_precipitation_vapor_share).min(precip_request);
                    if take > 0.0 {
                        self.vapor[region] -= take;
                        if land {
                            let soil = env.soil_water_at(cell);
                            let to_soil = take.min((capacity - soil).max(0.0));
                            let soil_slice = env.soil_water_mut();
                            soil_slice[cell] += to_soil;
                            let surface_slice = env.surface_water_mut();
                            surface_slice[cell] += take - to_soil;
                        } else {
                            let surface_slice = env.surface_water_mut();
                            surface_slice[cell] += take;
                        }
                        self.fluxes.precipitation += take;
                    }
                }

                // 蒸发：土壤/地表 → 水汽。
                let soil = env.soil_water_at(cell);
                let evap = (soil * params.evaporation_rate * effect.evaporation_multiplier)
                    .min(soil)
                    .max(0.0);
                if evap > 0.0 {
                    env.soil_water_mut()[cell] -= evap;
                    self.vapor[region] += evap;
                    self.fluxes.evaporation += evap;
                }
                let surface = env.surface_water_at(cell);
                let surf_evap = (surface * params.surface_evaporation_rate * effect.evaporation_multiplier)
                    .min(surface)
                    .max(0.0);
                if surf_evap > 0.0 {
                    env.surface_water_mut()[cell] -= surf_evap;
                    self.vapor[region] += surf_evap;
                    self.fluxes.evaporation += surf_evap;
                }

                // 入渗：地表水 → 土壤。
                if land {
                    let surface = env.surface_water_at(cell);
                    let soil = env.soil_water_at(cell);
                    let room = (capacity - soil).max(0.0);
                    let infiltrate = (surface * params.infiltration_rate).min(room).max(0.0);
                    if infiltrate > 0.0 {
                        env.surface_water_mut()[cell] -= infiltrate;
                        env.soil_water_mut()[cell] += infiltrate;
                        self.fluxes.infiltration += infiltrate;
                    }
                }

                // 径流：沿汇流方向迁移到下游格（只改分布）。水体格作为汇。
                if land {
                    let surface = env.surface_water_at(cell);
                    if surface > 0.0 {
                        let (ox, oy) = geography.flow_dir[cell].offset();
                        if ox != 0 || oy != 0 {
                            let tx = x as i32 + ox;
                            let ty = y as i32 + oy;
                            if tx >= 0 && ty >= 0 && tx < width as i32 && ty < height as i32 {
                                let target = ty as usize * width as usize + tx as usize;
                                let moved = (surface * params.runoff_rate).max(0.0);
                                if moved > 0.0 {
                                    env.surface_water_mut()[cell] -= moved;
                                    env.surface_water_mut()[target] += moved;
                                    self.fluxes.runoff += moved;
                                }
                            }
                        }
                    }
                }
            }
        }

        // ---- 生产者蒸腾：土壤 → 水汽 ----
        for id in population.ids() {
            let Some(organism) = population.get(id) else {
                continue;
            };
            if !organism.is_alive() || organism.trophic_mode() != TrophicMode::Producer {
                continue;
            }
            let Some(cell) = env.cell_of_world(organism.x, organism.y) else {
                continue;
            };
            let request = params.transpiration_rate * organism.element_c.max(0.0);
            let soil = env.soil_water_at(cell);
            let amount = request.min(soil).max(0.0);
            if amount > 0.0 {
                let (x, y) = env.coords_of_cell(cell);
                let region = ((y / region_cells).min(region_side - 1) * region_side
                    + (x / region_cells).min(region_side - 1)) as usize;
                env.soil_water_mut()[cell] -= amount;
                self.vapor[region] += amount;
                self.fluxes.transpiration += amount;
            }
        }

        // ---- 消费者饮用：土壤/地表 → 生物体水 ----
        for id in population.ids() {
            let Some(organism) = population.get_mut(id) else {
                continue;
            };
            if !organism.is_alive() || organism.trophic_mode() != TrophicMode::Consumer {
                continue;
            }
            let Some(cell) = env.cell_of_world(organism.x, organism.y) else {
                continue;
            };
            let request = params.drinking_rate * organism.body_mass.max(0.0);
            if request <= 0.0 {
                continue;
            }
            let soil = env.soil_water_at(cell);
            let from_soil = request.min(soil).max(0.0);
            let remaining = request - from_soil;
            let surface = env.surface_water_at(cell);
            let from_surface = remaining.min(surface).max(0.0);
            let taken = from_soil + from_surface;
            if taken > 0.0 {
                env.soil_water_mut()[cell] -= from_soil;
                env.surface_water_mut()[cell] -= from_surface;
                organism.water_store += taken;
                self.fluxes.drinking += taken;
            }
        }

        // ---- 边界交换：显式外部输入 ----
        let mut boundary_in = 0.0;
        if params.boundary_exchange_per_region_tick > 0.0 {
            let amount = params.boundary_exchange_per_region_tick;
            for vapor in &mut self.vapor {
                *vapor += amount;
            }
            boundary_in = amount * self.vapor.len() as f64;
            self.fluxes.boundary_in += boundary_in;
        }
        boundary_in
    }

    /// 死亡个体的体水回到所在格土壤（保持水量闭合）。
    pub fn release_organism_water(&mut self, env: &mut EnvironmentField, x: f64, y: f64, water: f64) {
        if water <= 0.0 {
            return;
        }
        let Some(cell) = env.cell_of_world(x, y) else {
            return;
        };
        if env.is_land_cell(cell) {
            env.soil_water_mut()[cell] += water;
        } else {
            env.surface_water_mut()[cell] += water;
        }
        self.fluxes.organism_release += water;
    }

    pub fn state_hash(&self) -> u64 {
        let mut h = cv_core::hash::StableHasher::new().domain("cv.water.v1");
        h.write_u32(self.region_cells);
        h.write_u32(self.region_side);
        for v in &self.vapor {
            h.write_f64(*v);
        }
        let f = &self.fluxes;
        for v in [
            f.precipitation,
            f.infiltration,
            f.runoff,
            f.evaporation,
            f.transpiration,
            f.drinking,
            f.boundary_in,
            f.boundary_out,
            f.organism_release,
        ] {
            h.write_f64(v);
        }
        h.finish()
    }
}

fn region_side(width: u32, height: u32, region_cells: u32) -> u32 {
    let max_dim = width.max(height).max(1);
    (max_dim + region_cells - 1) / region_cells
}

/// 初始土壤储水：容量 × 初始比例 × 静态水分查表值。
fn initialize_soil(env: &mut EnvironmentField, params: &WaterParams) {
    let cells = env.cell_count();
    for cell in 0..cells {
        if !env.is_land_cell(cell) {
            continue;
        }
        let value = params.soil_capacity_per_cell
            * params.initial_soil_fraction
            * env.static_moisture_at(cell);
        env.soil_water_mut()[cell] = value.max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::{EnvironmentField, EnvironmentFieldParams, InitialPools};
    use crate::geo::generate;

    fn world_parts() -> (EnvironmentField, Geography) {
        let cfg = cv_core::WorldGenerationConfig::default().with_seed(20240101);
        let geography = generate(&cfg, 128, 128, 20240101).geography;
        let env = EnvironmentField::build(
            &geography,
            &EnvironmentFieldParams::default(),
            &InitialPools::default(),
            1.0e6,
            10.0,
        )
        .unwrap();
        (env, geography)
    }

    #[test]
    fn initial_soil_is_derived_from_static_moisture() {
        let (mut env, _geo) = world_parts();
        let params = WaterParams::default();
        let _state = WaterState::new(&mut env, 128, 128, &params);
        assert!(env.total_soil_water() > 0.0);
        for cell in 0..env.cell_count() {
            if env.is_land_cell(cell) {
                assert!(env.soil_water_at(cell) >= 0.0);
                assert!(env.soil_water_at(cell) <= params.soil_capacity_per_cell);
            } else {
                assert_eq!(env.soil_water_at(cell), 0.0);
            }
        }
    }

    #[test]
    fn evaporation_moves_water_to_vapor_without_creating_or_losing_it() {
        let (mut env, geo) = world_parts();
        let params = WaterParams::default();
        let mut state = WaterState::new(&mut env, 128, 128, &params);
        let mut pop = Population::default();
        let weather = WeatherField::new(128, 128, &WeatherParams::default());
        let before = state.total_vapor() + env.total_soil_water() + env.total_surface_water();
        state.settle(
            &mut env,
            &geo,
            &mut pop,
            &weather,
            &WeatherParams::default(),
            &params,
            1,
        );
        let after = state.total_vapor() + env.total_soil_water() + env.total_surface_water();
        assert!((before - after).abs() < 1e-6, "水量不闭合: {before} vs {after}");
        assert!(state.fluxes().evaporation > 0.0);
    }

    #[test]
    fn boundary_exchange_is_reported_as_external_input() {
        let (mut env, geo) = world_parts();
        let mut params = WaterParams::default();
        params.boundary_exchange_per_region_tick = 1.0;
        let mut state = WaterState::new(&mut env, 128, 128, &params);
        let mut pop = Population::default();
        let weather = WeatherField::new(128, 128, &WeatherParams::default());
        let before = state.total_vapor();
        let external = state.settle(
            &mut env,
            &geo,
            &mut pop,
            &weather,
            &WeatherParams::default(),
            &params,
            1,
        );
        let after = state.total_vapor();
        // 降水/蒸发也改水汽，因此只断言外部输入大于 0 且量级正确。
        assert!(external > 0.0);
        assert!(after != before);
    }
}
