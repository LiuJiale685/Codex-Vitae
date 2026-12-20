//! 环境场与逐格资源池（ADR-0012 静态派生分层、ADR-0011 池清单）。
//!
//! 分两部分：
//! 1. **静态派生层**：温度 / 光照 / 水分由 `Geography`（高程、纬度、地形）确定性
//!    计算，不占独立可变状态，也不逐 Tick 重算。
//! 2. **资源池**：大气碳库（全局单值）、逐格可利用 N/P、逐格碎屑 C/N/P/能量。
//!
//! 所有取用路径统一走「可支付上限」：先 `min(requested, pool)`，再断言结果非负。
//! 禁止 `max(0.0)` 截断——那会让账本残差凭空消失（LEDGER-006）。

use serde::{Deserialize, Serialize};

use crate::geo::{Geography, TerrainType};

pub mod dynamic;

pub use dynamic::{AstronomySample, DielParams, DynamicsParams, SeasonParams};

/// 水分查表（按地形类型）。Stage 1 只用静态查表，不做土壤水分演算。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoistureTable {
    pub ocean: f64,
    pub lake: f64,
    pub river: f64,
    pub beach: f64,
    pub plains: f64,
    pub basin: f64,
    pub hills: f64,
    pub mountains: f64,
}

impl Default for MoistureTable {
    fn default() -> Self {
        Self {
            ocean: 1.0,
            lake: 0.9,
            river: 0.9,
            beach: 0.5,
            plains: 0.6,
            basin: 0.65,
            hills: 0.45,
            mountains: 0.3,
        }
    }
}

impl MoistureTable {
    pub fn for_terrain(&self, terrain: TerrainType) -> f64 {
        match terrain {
            TerrainType::Ocean => self.ocean,
            TerrainType::Lake => self.lake,
            TerrainType::River => self.river,
            TerrainType::Beach => self.beach,
            TerrainType::Plains => self.plains,
            TerrainType::Basin => self.basin,
            TerrainType::Hills => self.hills,
            TerrainType::Mountains => self.mountains,
        }
        .clamp(0.0, 1.0)
    }

    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("ocean", self.ocean),
            ("lake", self.lake),
            ("river", self.river),
            ("beach", self.beach),
            ("plains", self.plains),
            ("basin", self.basin),
            ("hills", self.hills),
            ("mountains", self.mountains),
        ] {
            if !(0.0..=1.0).contains(&v) || !v.is_finite() {
                return Err(format!("水分查表 {name} 必须在 0–1，当前 {v}"));
            }
        }
        Ok(())
    }
}

/// 环境场静态派生参数（`config/stage1_baseline.json` → `ecology.environment_field`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvironmentFieldParams {
    pub base_temperature: f64,
    pub latitude_temperature_gradient: f64,
    pub elevation_lapse_rate: f64,
    pub base_light: f64,
    pub latitude_light_gradient: f64,
    #[serde(default)]
    pub moisture: MoistureTable,
}

impl Default for EnvironmentFieldParams {
    fn default() -> Self {
        Self {
            base_temperature: 1.0,
            latitude_temperature_gradient: 0.6,
            elevation_lapse_rate: 0.4,
            base_light: 1.0,
            latitude_light_gradient: 0.5,
            moisture: MoistureTable::default(),
        }
    }
}

impl EnvironmentFieldParams {
    pub fn validate(&self) -> Result<(), String> {
        if !self.base_temperature.is_finite() || !self.base_light.is_finite() {
            return Err("环境场基准温度/光照必须为有限值".to_string());
        }
        if !(0.0..=1.0).contains(&self.latitude_light_gradient) {
            return Err("latitude_light_gradient 必须在 0–1".to_string());
        }
        if self.elevation_lapse_rate < 0.0 || !self.elevation_lapse_rate.is_finite() {
            return Err("elevation_lapse_rate 不得为负".to_string());
        }
        self.moisture.validate()
    }
}

/// 世界初始资源池（逐陆地格）。
///
/// 只作用于陆地格：水体格的可利用 N/P 与碎屑池初值为 0，
/// 避免「水下凭空长出养分」这种无法在账本里解释的初始量。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InitialPools {
    pub available_n_per_land_cell: f64,
    pub available_p_per_land_cell: f64,
    pub detritus_c_per_land_cell: f64,
    pub detritus_n_per_land_cell: f64,
    pub detritus_p_per_land_cell: f64,
    pub detritus_energy_per_land_cell: f64,
}

impl Default for InitialPools {
    fn default() -> Self {
        Self {
            available_n_per_land_cell: 20.0,
            available_p_per_land_cell: 4.0,
            detritus_c_per_land_cell: 0.0,
            detritus_n_per_land_cell: 0.0,
            detritus_p_per_land_cell: 0.0,
            detritus_energy_per_land_cell: 0.0,
        }
    }
}

impl InitialPools {
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("available_n_per_land_cell", self.available_n_per_land_cell),
            ("available_p_per_land_cell", self.available_p_per_land_cell),
            ("detritus_c_per_land_cell", self.detritus_c_per_land_cell),
            ("detritus_n_per_land_cell", self.detritus_n_per_land_cell),
            ("detritus_p_per_land_cell", self.detritus_p_per_land_cell),
            (
                "detritus_energy_per_land_cell",
                self.detritus_energy_per_land_cell,
            ),
        ] {
            if v < 0.0 || !v.is_finite() {
                return Err(format!("初始池 {name} 必须为非负有限值，当前 {v}"));
            }
        }
        Ok(())
    }
}

/// 外部背景补给（安全网，机制规格 §3.3、TEST-009）。
///
/// 语义严格限定为「可审计的低速率外部输入」：
/// - 每 Tick 向**每个陆地格**的碎屑池投放固定的 C/N/P；
/// - 全部投放量登记进 `Ledger::elements.external_input`，账本残差因此仍然闭合；
/// - 只投放元素，不附赠能量（风化输入不带可用能量，避免凭空造能量）；
/// - `enabled = false` 时完全不投放，允许生态因资源耗尽而崩溃。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SafetyNetParams {
    pub enabled: bool,
    pub c_deposition_per_land_cell_tick: f64,
    pub n_deposition_per_land_cell_tick: f64,
    pub p_deposition_per_land_cell_tick: f64,
}

impl Default for SafetyNetParams {
    fn default() -> Self {
        // 默认关闭：未显式开启就不得暗中补资源。
        Self {
            enabled: false,
            c_deposition_per_land_cell_tick: 0.0,
            n_deposition_per_land_cell_tick: 0.0,
            p_deposition_per_land_cell_tick: 0.0,
        }
    }
}

impl SafetyNetParams {
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("c_deposition_per_land_cell_tick", self.c_deposition_per_land_cell_tick),
            ("n_deposition_per_land_cell_tick", self.n_deposition_per_land_cell_tick),
            ("p_deposition_per_land_cell_tick", self.p_deposition_per_land_cell_tick),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("安全网 {name} 必须为非负有限值，当前 {v}"));
            }
        }
        if !self.enabled
            && (self.c_deposition_per_land_cell_tick != 0.0
                || self.n_deposition_per_land_cell_tick != 0.0
                || self.p_deposition_per_land_cell_tick != 0.0)
        {
            return Err("安全网已关闭，但投放速率不为 0；请明确二选一".to_string());
        }
        Ok(())
    }
}

/// 环境场：静态派生量 + 全部逐格资源池。
///
/// 不包含生物体；生物体的记账在 `crate::life`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvironmentField {
    width: u32,
    height: u32,
    sbl_per_cell: f64,
    /// 归一化模拟温度（不映射摄氏度）。
    temperature: Vec<f64>,
    /// 归一化光照 [0,1]。
    light: Vec<f64>,
    /// 归一化水分 [0,1]。
    moisture: Vec<f64>,
    /// 大气 CO2 碳库（全局单值）。
    atmosphere_co2_c: f64,
    /// 逐格可利用氮。
    available_n: Vec<f64>,
    /// 逐格可利用磷。
    available_p: Vec<f64>,
    /// 逐格碎屑碳/氮/磷/能量。
    detritus_c: Vec<f64>,
    detritus_n: Vec<f64>,
    detritus_p: Vec<f64>,
    detritus_energy: Vec<f64>,
    /// 逐格是否陆地。用于繁殖落点与个体出生位置校验。
    land: Vec<bool>,
    // ----- 动态层（Stage 3，ADR-0026/0027/0028）-----
    /// 逐格动态温度（静态基准 + 昼夜季节 + 天气偏移）。
    #[serde(default)]
    ambient_temperature: Vec<f64>,
    /// 逐格动态光照（静态基准 × 昼夜季节 × 天气乘子）。
    #[serde(default)]
    ambient_light: Vec<f64>,
    /// 逐格动态水分指数 [0,1]（由土壤储水派生，供适宜度使用）。
    #[serde(default)]
    ambient_moisture: Vec<f64>,
    /// 逐格空气湿度指数 [0,1]（由区域水汽 + 温度派生）。
    #[serde(default)]
    air_humidity: Vec<f64>,
    /// 逐格土壤储水（水量单位 WU）。
    #[serde(default)]
    soil_water: Vec<f64>,
    /// 逐格地表水（河/湖/海，水量单位 WU）。
    #[serde(default)]
    surface_water: Vec<f64>,
}

impl EnvironmentField {
    /// 由地理数据构建环境场。结果对「同 Geography + 同参数」位相同。
    pub fn build(
        geography: &Geography,
        params: &EnvironmentFieldParams,
        initial: &InitialPools,
        atmosphere_co2_c: f64,
        sbl_per_cell: f64,
    ) -> Result<Self, String> {
        params.validate()?;
        initial.validate()?;
        if atmosphere_co2_c < 0.0 || !atmosphere_co2_c.is_finite() {
            return Err(format!("大气碳库初值非法: {atmosphere_co2_c}"));
        }

        let width = geography.width;
        let height = geography.height;
        let n = width as usize * height as usize;
        let mut temperature = vec![0.0f64; n];
        let mut light = vec![0.0f64; n];
        let mut moisture = vec![0.0f64; n];
        let mut available_n = vec![0.0f64; n];
        let mut available_p = vec![0.0f64; n];
        let mut detritus_c = vec![0.0f64; n];
        let mut detritus_n = vec![0.0f64; n];
        let mut detritus_p = vec![0.0f64; n];
        let mut detritus_energy = vec![0.0f64; n];
        let mut land = vec![false; n];

        for y in 0..height {
            // 归一化纬度项：0 = 赤道，1 = 极地。
            let lat = ((2.0 * (y as f64 + 0.5) / height as f64) - 1.0).abs();
            for x in 0..width {
                let index = geography.idx(x, y);
                let elevation = geography.elevation[index];
                let terrain = geography.terrain[index];

                temperature[index] = params.base_temperature
                    + params.latitude_temperature_gradient * (1.0 - lat)
                    - params.elevation_lapse_rate * elevation;
                light[index] = (params.base_light * (1.0 - params.latitude_light_gradient * lat))
                    .clamp(0.0, 1.0);
                moisture[index] = params.moisture.for_terrain(terrain);

                if geography.land_mask[index] {
                    land[index] = true;
                    available_n[index] = initial.available_n_per_land_cell;
                    available_p[index] = initial.available_p_per_land_cell;
                    detritus_c[index] = initial.detritus_c_per_land_cell;
                    detritus_n[index] = initial.detritus_n_per_land_cell;
                    detritus_p[index] = initial.detritus_p_per_land_cell;
                    detritus_energy[index] = initial.detritus_energy_per_land_cell;
                }
            }
        }

        Ok(Self {
            width,
            height,
            sbl_per_cell,
            ambient_temperature: temperature.clone(),
            ambient_light: light.clone(),
            ambient_moisture: moisture.clone(),
            air_humidity: moisture.clone(),
            soil_water: vec![0.0; n],
            surface_water: vec![0.0; n],
            temperature,
            light,
            moisture,
            atmosphere_co2_c,
            available_n,
            available_p,
            detritus_c,
            detritus_n,
            detritus_p,
            detritus_energy,
            land,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn cell_count(&self) -> usize {
        self.temperature.len()
    }

    /// 把世界坐标换算为格索引。越界返回 `None`。
    pub fn cell_of_world(&self, x_sbl: f64, y_sbl: f64) -> Option<usize> {
        if !x_sbl.is_finite() || !y_sbl.is_finite() || x_sbl < 0.0 || y_sbl < 0.0 {
            return None;
        }
        let cx = (x_sbl / self.sbl_per_cell).floor();
        let cy = (y_sbl / self.sbl_per_cell).floor();
        if cx >= self.width as f64 || cy >= self.height as f64 {
            return None;
        }
        Some(cy as usize * self.width as usize + cx as usize)
    }

    /// 格索引换算为格坐标。
    pub fn coords_of_cell(&self, cell: usize) -> (u32, u32) {
        let w = self.width as usize;
        ((cell % w) as u32, (cell / w) as u32)
    }

    pub fn temperature_at(&self, cell: usize) -> f64 {
        self.temperature[cell]
    }

    pub fn light_at(&self, cell: usize) -> f64 {
        self.light[cell]
    }

    pub fn moisture_at(&self, cell: usize) -> f64 {
        self.moisture[cell]
    }

    /// 动态温度：静态基准 + 昼夜季节 + 天气偏移（ADR-0026/0027）。
    pub fn ambient_temperature_at(&self, cell: usize) -> f64 {
        self.ambient_temperature
            .get(cell)
            .copied()
            .unwrap_or(self.temperature[cell])
    }

    /// 动态光照：静态基准 × 昼夜季节 × 天气乘子。
    pub fn ambient_light_at(&self, cell: usize) -> f64 {
        self.ambient_light
            .get(cell)
            .copied()
            .unwrap_or(self.light[cell])
    }

    /// 动态水分指数 [0,1]（土壤储水派生）。
    pub fn ambient_moisture_at(&self, cell: usize) -> f64 {
        self.ambient_moisture
            .get(cell)
            .copied()
            .unwrap_or(self.moisture[cell])
    }

    /// 空气湿度指数 [0,1]（由区域水汽与温度派生，非土壤水分）。
    pub fn air_humidity_at(&self, cell: usize) -> f64 {
        self.air_humidity
            .get(cell)
            .copied()
            .unwrap_or(self.moisture[cell])
    }

    /// 土壤储水（WU）。
    pub fn soil_water_at(&self, cell: usize) -> f64 {
        self.soil_water.get(cell).copied().unwrap_or(0.0)
    }

    /// 地表水（WU）。
    pub fn surface_water_at(&self, cell: usize) -> f64 {
        self.surface_water.get(cell).copied().unwrap_or(0.0)
    }

    pub fn ambient_temperature_mut(&mut self) -> &mut [f64] {
        &mut self.ambient_temperature
    }

    pub fn ambient_light_mut(&mut self) -> &mut [f64] {
        &mut self.ambient_light
    }

    pub fn ambient_moisture_mut(&mut self) -> &mut [f64] {
        &mut self.ambient_moisture
    }

    pub fn air_humidity_mut(&mut self) -> &mut [f64] {
        &mut self.air_humidity
    }

    pub fn soil_water_mut(&mut self) -> &mut [f64] {
        &mut self.soil_water
    }

    pub fn surface_water_mut(&mut self) -> &mut [f64] {
        &mut self.surface_water
    }

    /// 静态水分指数（构建时查表值），用于水量初始化与迁移。
    pub fn static_moisture_at(&self, cell: usize) -> f64 {
        self.moisture[cell]
    }

    /// 旧快照/首次运行后修复动态层长度。缺失时用静态派生量补齐。
    pub fn repair_dynamic_arrays(&mut self) {        let n = self.cell_count();
        if self.ambient_temperature.len() != n {
            self.ambient_temperature = self.temperature.clone();
        }
        if self.ambient_light.len() != n {
            self.ambient_light = self.light.clone();
        }
        if self.ambient_moisture.len() != n {
            self.ambient_moisture = self.moisture.clone();
        }
        if self.air_humidity.len() != n {
            self.air_humidity = self.moisture.clone();
        }
        if self.soil_water.len() != n {
            self.soil_water = vec![0.0; n];
        }
        if self.surface_water.len() != n {
            self.surface_water = vec![0.0; n];
        }
    }

    pub fn total_soil_water(&self) -> f64 {
        self.soil_water.iter().sum()
    }

    pub fn total_surface_water(&self) -> f64 {
        self.surface_water.iter().sum()
    }

    /// 昼夜季节与天气：把乘子/偏移写入动态层（不修改静态基准）。
    pub fn apply_weather_astronomy(
        &mut self,
        tick: u64,
        astro: &AstronomySample,
        weather: &crate::weather::WeatherField,
        weather_params: &crate::weather::WeatherParams,
    ) {
        let width = self.width;
        let height = self.height;
        for y in 0..height {
            for x in 0..width {
                let cell = y as usize * width as usize + x as usize;
                let effect = weather.effect_at(x, y, tick, weather_params);
                let temperature =
                    self.temperature[cell] + astro.temperature_offset + effect.temperature_offset;
                let light =
                    (self.light[cell] * astro.light_multiplier * effect.light_multiplier)
                        .clamp(0.0, 1.0);
                self.ambient_temperature[cell] = temperature;
                self.ambient_light[cell] = light;
            }
        }
    }

    /// 叠加区域灾害效果（只改动态层，不改静态基准与物质库存）。
    pub fn apply_disaster_effects(
        &mut self,
        disaster: &crate::disaster::DisasterState,
        region_cells: u32,
    ) {
        for y in 0..self.height {
            for x in 0..self.width {
                let cell = y as usize * self.width as usize + x as usize;
                let (temp_offset, moisture_offset, light_mult) =
                    disaster.effect_at(x, y, region_cells);
                if temp_offset != 0.0 {
                    self.ambient_temperature[cell] += temp_offset;
                }
                if light_mult != 1.0 {
                    self.ambient_light[cell] =
                        (self.ambient_light[cell] * light_mult).clamp(0.0, 1.0);
                }
                if moisture_offset != 0.0 {
                    self.ambient_moisture[cell] =
                        (self.ambient_moisture[cell] + moisture_offset).clamp(0.0, 1.0);
                }
            }
        }
    }

    /// 派生空气湿度与水分指数（由区域水汽与土壤储水计算）。
    pub fn update_humidity_and_moisture(
        &mut self,
        tick: u64,
        vapor: &[f64],
        params: &crate::water::WaterParams,
        weather: &crate::weather::WeatherField,
        weather_params: &crate::weather::WeatherParams,
    ) {
        let width = self.width;
        let height = self.height;
        let region_cells = params.region_cells.max(1);
        let region_side = weather.region_side().max(1);
        let initial_vapor = params.initial_vapor_per_region.max(1.0);
        for y in 0..height {
            for x in 0..width {
                let cell = y as usize * width as usize + x as usize;
                let region = ((y / region_cells).min(region_side - 1) * region_side
                    + (x / region_cells).min(region_side - 1)) as usize;
                let vapor_ratio = (vapor.get(region).copied().unwrap_or(0.0) / initial_vapor)
                    .clamp(0.0, 1.0);
                let effect = weather.effect_at(x, y, tick, weather_params);
                let temperature = self.ambient_temperature[cell].clamp(0.0, 2.0) / 2.0;
                let humidity = (0.25 + 0.35 * vapor_ratio + 0.25 * temperature
                    + effect.humidity_bias)
                    .clamp(0.0, 1.0);
                self.air_humidity[cell] = humidity;
                let moisture = if self.land[cell] {
                    (self.soil_water[cell] / params.soil_capacity_per_cell.max(1e-9))
                        .clamp(0.0, 1.0)
                } else {
                    1.0
                };
                self.ambient_moisture[cell] = moisture;
            }
        }
    }

    /// 动态层（温度/光照/水分/空气湿度/土壤与地表水）指纹。
    pub fn dynamic_hash(&self) -> u64 {
        use cv_core::hash::StableHasher;
        let mut h = StableHasher::new().domain("cv.env.dynamic");
        for v in &self.ambient_temperature {
            h.write_f64(*v);
        }
        for v in &self.ambient_light {
            h.write_f64(*v);
        }
        for v in &self.ambient_moisture {
            h.write_f64(*v);
        }
        for v in &self.air_humidity {
            h.write_f64(*v);
        }
        for v in &self.soil_water {
            h.write_f64(*v);
        }
        for v in &self.surface_water {
            h.write_f64(*v);
        }
        h.finish()
    }

    pub fn atmosphere_co2_c(&self) -> f64 {
        self.atmosphere_co2_c
    }

    pub fn available_n_at(&self, cell: usize) -> f64 {
        self.available_n[cell]
    }

    pub fn available_p_at(&self, cell: usize) -> f64 {
        self.available_p[cell]
    }

    pub fn detritus_c_at(&self, cell: usize) -> f64 {
        self.detritus_c[cell]
    }

    pub fn detritus_n_at(&self, cell: usize) -> f64 {
        self.detritus_n[cell]
    }

    pub fn detritus_p_at(&self, cell: usize) -> f64 {
        self.detritus_p[cell]
    }

    pub fn detritus_energy_at(&self, cell: usize) -> f64 {
        self.detritus_energy[cell]
    }

    // ----- 可支付上限取用（LEDGER-006） -----

    /// 从某格取走可利用氮。返回实际取走量（`<= requested`）。
    pub fn take_available_n(&mut self, cell: usize, requested: f64) -> f64 {
        take(&mut self.available_n[cell], requested, "available_n")
    }

    pub fn take_available_p(&mut self, cell: usize, requested: f64) -> f64 {
        take(&mut self.available_p[cell], requested, "available_p")
    }

    /// 从大气碳库取走碳。返回实际取走量。
    pub fn take_atmosphere_c(&mut self, requested: f64) -> f64 {
        take(&mut self.atmosphere_co2_c, requested, "atmosphere_co2_c")
    }

    /// 把碳释放回大气碳库（呼吸）。
    pub fn release_atmosphere_c(&mut self, amount: f64) {
        debug_assert!(amount >= 0.0 && amount.is_finite());
        self.atmosphere_co2_c += amount;
    }

    /// 向某格补充可利用氮。
    pub fn add_available_n(&mut self, cell: usize, amount: f64) {
        debug_assert!(amount >= 0.0 && amount.is_finite());
        self.available_n[cell] += amount;
    }

    pub fn add_available_p(&mut self, cell: usize, amount: f64) {
        debug_assert!(amount >= 0.0 && amount.is_finite());
        self.available_p[cell] += amount;
    }

    /// 向某格加入碎屑（C/N/P 与能量一起登记，避免能量凭空产生）。
    pub fn add_detritus(&mut self, cell: usize, c: f64, n: f64, p: f64, energy: f64) {
        debug_assert!(c >= 0.0 && n >= 0.0 && p >= 0.0 && energy >= 0.0);
        debug_assert!(c.is_finite() && n.is_finite() && p.is_finite() && energy.is_finite());
        self.detritus_c[cell] += c;
        self.detritus_n[cell] += n;
        self.detritus_p[cell] += p;
        self.detritus_energy[cell] += energy;
    }

    /// 从某格取走碎屑。请求量按 `fraction` 折算，并分别受各池余额限制。
    ///
    /// 返回 `(c, n, p, energy)` 四元组，均为实际取走量。
    ///
    /// 三元素与能量按**同一比例**扣减，保证「取走一份碎屑」时化学计量不被破坏：
    /// 否则分解者可以只挑碳不拿氮，等于凭空造出 N/P。
    pub fn take_detritus(
        &mut self,
        cell: usize,
        fraction: f64,
        min_mass: f64,
    ) -> (f64, f64, f64, f64) {
        let c_available = self.detritus_c[cell];
        if !(fraction > 0.0) || c_available < min_mass {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let take_c = (c_available * fraction).min(c_available);
        if take_c <= 0.0 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let share = take_c / c_available;
        let take_n = self.detritus_n[cell] * share;
        let take_p = self.detritus_p[cell] * share;
        let take_energy = self.detritus_energy[cell] * share;
        self.detritus_c[cell] -= take_c;
        self.detritus_n[cell] -= take_n;
        self.detritus_p[cell] -= take_p;
        self.detritus_energy[cell] -= take_energy;
        // 浮点减法可能留下 1e-18 量级的负零残留，按绝对值截断而非 max(0.0)。
        debug_assert!(self.detritus_c[cell] >= -1e-12);
        debug_assert!(self.detritus_n[cell] >= -1e-12);
        debug_assert!(self.detritus_p[cell] >= -1e-12);
        debug_assert!(self.detritus_energy[cell] >= -1e-12);
        if self.detritus_c[cell] < 0.0 {
            self.detritus_c[cell] = 0.0;
        }
        if self.detritus_n[cell] < 0.0 {
            self.detritus_n[cell] = 0.0;
        }
        if self.detritus_p[cell] < 0.0 {
            self.detritus_p[cell] = 0.0;
        }
        if self.detritus_energy[cell] < 0.0 {
            self.detritus_energy[cell] = 0.0;
        }
        (take_c, take_n, take_p, take_energy)
    }

    /// 按安全网参数向每个陆地格的碎屑池投放背景补给。
    ///
    /// `detritus_energy_per_c` 为碎屑能量密度：投放的碳必须按同一密度陪送能量，
    /// 否则分解者会把「零能量碳」同化成带结构能的活体组织，凭空造出能量。
    ///
    /// 返回实际投放的 `(c, n, p, energy)`，调用方必须原样登记进
    /// `Ledger::elements.external_input` 与 `Ledger::energy.external_input`。
    pub fn deposit_safety_net(
        &mut self,
        params: &SafetyNetParams,
        detritus_energy_per_c: f64,
    ) -> (f64, f64, f64, f64) {
        if !params.enabled {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let mut land_cells = 0u64;
        for cell in 0..self.land.len() {
            if !self.land[cell] {
                continue;
            }
            land_cells += 1;
            self.detritus_c[cell] += params.c_deposition_per_land_cell_tick;
            self.detritus_n[cell] += params.n_deposition_per_land_cell_tick;
            self.detritus_p[cell] += params.p_deposition_per_land_cell_tick;
            self.detritus_energy[cell] +=
                params.c_deposition_per_land_cell_tick * detritus_energy_per_c;
        }
        let count = land_cells as f64;
        let c = params.c_deposition_per_land_cell_tick * count;
        (
            c,
            params.n_deposition_per_land_cell_tick * count,
            params.p_deposition_per_land_cell_tick * count,
            c * detritus_energy_per_c,
        )
    }

    // ----- 全局汇总（供账本结算） -----

    pub fn total_available_n(&self) -> f64 {
        self.available_n.iter().sum()
    }

    pub fn total_available_p(&self) -> f64 {
        self.available_p.iter().sum()
    }

    pub fn total_detritus_c(&self) -> f64 {
        self.detritus_c.iter().sum()
    }

    pub fn total_detritus_n(&self) -> f64 {
        self.detritus_n.iter().sum()
    }

    pub fn total_detritus_p(&self) -> f64 {
        self.detritus_p.iter().sum()
    }

    pub fn total_detritus_energy(&self) -> f64 {
        self.detritus_energy.iter().sum()
    }

    /// 任一池出现负值的次数（LEDGER-006 判据）。
    pub fn negative_pool_count(&self) -> usize {
        let mut count = 0usize;
        if self.atmosphere_co2_c < 0.0 {
            count += 1;
        }
        for v in &self.available_n {
            if *v < 0.0 {
                count += 1;
            }
        }
        for v in &self.available_p {
            if *v < 0.0 {
                count += 1;
            }
        }
        for v in &self.detritus_c {
            if *v < 0.0 {
                count += 1;
            }
        }
        for v in &self.detritus_n {
            if *v < 0.0 {
                count += 1;
            }
        }
        for v in &self.detritus_p {
            if *v < 0.0 {
                count += 1;
            }
        }
        for v in &self.detritus_energy {
            if *v < 0.0 {
                count += 1;
            }
        }
        for v in &self.soil_water {
            if *v < 0.0 {
                count += 1;
            }
        }
        for v in &self.surface_water {
            if *v < 0.0 {
                count += 1;
            }
        }
        count
    }

    /// 逐格资源池的原始视图，用于快照序列化。
    pub fn raw_pools(&self) -> RawPools<'_> {
        RawPools {
            atmosphere_co2_c: self.atmosphere_co2_c,
            available_n: &self.available_n,
            available_p: &self.available_p,
            detritus_c: &self.detritus_c,
            detritus_n: &self.detritus_n,
            detritus_p: &self.detritus_p,
            detritus_energy: &self.detritus_energy,
        }
    }

    /// 由静态派生量 + 已保存池重建环境场（快照恢复用）。
    ///
    /// 静态派生量可由 `Geography` 重算，因此快照只存池；
    /// 这里同时接收重算后的温度/光照/水分。
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        width: u32,
        height: u32,
        sbl_per_cell: f64,
        temperature: Vec<f64>,
        light: Vec<f64>,
        moisture: Vec<f64>,
        atmosphere_co2_c: f64,
        available_n: Vec<f64>,
        available_p: Vec<f64>,
        detritus_c: Vec<f64>,
        detritus_n: Vec<f64>,
        detritus_p: Vec<f64>,
        detritus_energy: Vec<f64>,
        land: Vec<bool>,
    ) -> Result<Self, String> {
        let n = width as usize * height as usize;
        let lengths = [
            temperature.len(),
            light.len(),
            moisture.len(),
            available_n.len(),
            available_p.len(),
            detritus_c.len(),
            detritus_n.len(),
            detritus_p.len(),
            detritus_energy.len(),
            land.len(),
        ];
        if lengths.iter().any(|l| *l != n) {
            return Err(format!(
                "环境场数组长度不一致：期望 {n}，实际 {lengths:?}"
            ));
        }
        let field = Self {
            width,
            height,
            sbl_per_cell,
            ambient_temperature: temperature.clone(),
            ambient_light: light.clone(),
            ambient_moisture: moisture.clone(),
            air_humidity: moisture.clone(),
            soil_water: vec![0.0; n],
            surface_water: vec![0.0; n],
            temperature,
            light,
            moisture,
            atmosphere_co2_c,
            available_n,
            available_p,
            detritus_c,
            detritus_n,
            detritus_p,
            detritus_energy,
            land,
        };
        Ok(field)
    }

    /// 某格是否为陆地。
    pub fn is_land_cell(&self, cell: usize) -> bool {
        self.land.get(cell).copied().unwrap_or(false)
    }

    /// 静态派生量（温度/光照/水分）的指纹，用于状态哈希。
    pub fn static_field_hash(&self) -> u64 {
        use cv_core::hash::StableHasher;
        let mut h = StableHasher::new().domain("cv.env.static");
        h.write_u32(self.width);
        h.write_u32(self.height);
        for v in &self.temperature {
            h.write_f64(*v);
        }
        for v in &self.light {
            h.write_f64(*v);
        }
        for v in &self.moisture {
            h.write_f64(*v);
        }
        h.finish()
    }

    /// 全部资源池的指纹，用于状态哈希。
    pub fn pools_hash(&self) -> u64 {
        use cv_core::hash::StableHasher;
        let mut h = StableHasher::new().domain("cv.env.pools");
        h.write_f64(self.atmosphere_co2_c);
        for v in &self.available_n {
            h.write_f64(*v);
        }
        for v in &self.available_p {
            h.write_f64(*v);
        }
        for v in &self.detritus_c {
            h.write_f64(*v);
        }
        for v in &self.detritus_n {
            h.write_f64(*v);
        }
        for v in &self.detritus_p {
            h.write_f64(*v);
        }
        for v in &self.detritus_energy {
            h.write_f64(*v);
        }
        h.finish()
    }
}

/// 资源池的借用视图（快照序列化用）。
#[derive(Debug, Clone, Copy)]
pub struct RawPools<'a> {
    pub atmosphere_co2_c: f64,
    pub available_n: &'a [f64],
    pub available_p: &'a [f64],
    pub detritus_c: &'a [f64],
    pub detritus_n: &'a [f64],
    pub detritus_p: &'a [f64],
    pub detritus_energy: &'a [f64],
}

/// 可支付上限取用。返回实际取走量，绝不产生负库存。
fn take(pool: &mut f64, requested: f64, name: &str) -> f64 {
    debug_assert!(requested >= 0.0 && requested.is_finite(), "{name} 请求量非法: {requested}");
    debug_assert!(*pool >= 0.0, "{name} 取用前已为负: {pool}");
    let taken = requested.min(*pool);
    *pool -= taken;
    debug_assert!(*pool >= -1e-12, "{name} 取用后为负: {pool}");
    if *pool < 0.0 {
        *pool = 0.0;
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::generate;

    fn field() -> EnvironmentField {
        let cfg = cv_core::WorldGenerationConfig::default().with_seed(20240101);
        let geography = generate(&cfg, 128, 128, 20240101).geography;
        EnvironmentField::build(
            &geography,
            &EnvironmentFieldParams::default(),
            &InitialPools::default(),
            1.0e6,
            10.0,
        )
        .unwrap()
    }

    #[test]
    fn dry_land_gets_initial_pools_water_gets_zero() {
        let cfg = cv_core::WorldGenerationConfig::default().with_seed(20240101);
        let geography = generate(&cfg, 128, 128, 20240101).geography;
        let field = field();
        let mut land_cells = 0;
        let mut water_cells = 0;
        for i in 0..geography.elevation.len() {
            if geography.land_mask[i] {
                land_cells += 1;
                assert!((field.available_n_at(i) - 20.0).abs() < 1e-12);
            } else {
                water_cells += 1;
                assert_eq!(field.available_n_at(i), 0.0);
            }
        }
        assert!(land_cells > 0 && water_cells > 0);
    }

    #[test]
    fn take_never_goes_negative() {
        let mut field = field();
        let cell = field.cell_count() / 2;
        field.add_available_n(cell, 5.0);
        let before = field.available_n_at(cell);
        let taken = field.take_available_n(cell, before + 1000.0);
        assert!((taken - before).abs() < 1e-12);
        assert_eq!(field.available_n_at(cell), 0.0);
        assert_eq!(field.negative_pool_count(), 0);
    }

    #[test]
    fn detritus_take_preserves_stoichiometry() {
        let mut field = field();
        let cell = field.cell_count() / 2;
        field.add_detritus(cell, 100.0, 15.0, 2.0, 3500.0);
        let (c, n, p, e) = field.take_detritus(cell, 0.5, 0.0);
        assert!((c - 50.0).abs() < 1e-9);
        assert!((n - 7.5).abs() < 1e-9);
        assert!((p - 1.0).abs() < 1e-9);
        assert!((e - 1750.0).abs() < 1e-9);
        // 剩余比例保持不变。
        let remaining_c = field.detritus_c_at(cell);
        assert!((remaining_c - 50.0).abs() < 1e-9);
        assert!((field.detritus_n_at(cell) / remaining_c - 0.15).abs() < 1e-9);
    }

    #[test]
    fn detritus_below_min_mass_not_taken() {
        let mut field = field();
        let cell = field.cell_count() / 2;
        field.add_detritus(cell, 0.0001, 0.00001, 0.000001, 0.0035);
        let (c, _, _, _) = field.take_detritus(cell, 1.0, 0.001);
        assert_eq!(c, 0.0);
    }

    #[test]
    fn deterministic_build() {
        let a = field();
        let b = field();
        assert_eq!(a.static_field_hash(), b.static_field_hash());
        assert_eq!(a.pools_hash(), b.pools_hash());
    }

    #[test]
    fn atmosphere_take_bounded() {
        let mut field = field();
        let taken = field.take_atmosphere_c(1.0e9);
        assert!((taken - 1.0e6).abs() < 1e-6);
        assert_eq!(field.atmosphere_co2_c(), 0.0);
        field.release_atmosphere_c(123.0);
        assert!((field.atmosphere_co2_c() - 123.0).abs() < 1e-9);
    }
}