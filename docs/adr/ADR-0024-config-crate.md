# ADR-0024：配置解析收敛到 `cv-config`

- 状态：已采纳
- 日期：Stage 2
- 相关：ADR-0019（版本单一事实源）、ADR-0001（workspace 布局）、`config/stage1_baseline.json`、`config/stage2_baseline.json`

## 背景

Stage 1 的基线解析器写在 `cv-headless/src/config.rs`（约 700 行，含 12 项测试），
而 Stage 2 需要桌面应用（`cv-runtime` / `cv-app`）读取同一份参数并追加 UI 段。
若在应用侧再实现一套解析，会出现两个直接风险：

1. **默认值漂移**：同一参数在 CLI 与应用里取到不同默认值，且没有任何门禁能发现；
2. **校验漂移**：嵌套未知键拒绝、版本复述校验只在新解析器里实现或漏实现。

## 决策

1. 新增 `crates/cv-config`，把 Stage 1 解析器**原样迁入**（`lib.rs`），
   `cv-headless` 改为 `use cv_config as config;`，行为与测试全部沿用。
2. `Stage1Baseline::from_json_with_extra(text, extra_root_keys)` 放宽**根键白名单**，
   供 Stage 2 基线在 Stage 1 段之上追加 `ui` / `bridge` / `identity` / `pedigree` /
   `runtime` 五段；Stage 1 段的校验逻辑与错误信息一字未改。
3. `Stage2Baseline`（`cv-config::stage2`）：
   - `stage1` 段复用同一解析器，因此版本复述、缺键/未知键拒绝自动继承；
   - 五个新段各自有 `Default`，并由 `stage2_defaults_match_repository_baseline`
     断言「代码默认值 == 基线文件」；
   - 提供 `validate()` 做区间与相互约束校验（如 `global_cells` 必须等于地图宽度、
     `habitat_cells` 必须在 4–16、`density_bins` 必须整除地图宽度）。
4. `Stage1Baseline::world_options()` 成为「基线 → `WorldBuildOptions`」的唯一装配点，
   避免 Headless 与桌面应用各写一套装配顺序。

## 后果

- 参数只有一个入口，两处消费方不可能读到不同默认值。
- `cv-config` 依赖 `cv-world`（参数类型定义在引擎层），因此 `cv-world` 不得反向依赖
  `cv-config`——这条依赖方向由 crate 图保证。
- 每次新增参数必须同时改：结构体默认值、`stage2.rs` 的解析与白名单、
  `config/stage2_baseline.json`、`config/stage2_baseline.md`，否则默认值一致性测试失败。
