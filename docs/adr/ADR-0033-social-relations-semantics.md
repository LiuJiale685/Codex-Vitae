# ADR-0033：社会关系语义分离与确定性仲裁

- 状态：已接受（Stage 5A）
- 关联：PRD §5.8/§10.5、机制规格书 §8.4、技术架构 §6.3/§7.2、参数手册 §10、
  `docs/stage-5a-plan.md`、ADR-0031/0034

## 背景

Stage 1–4 只有个体、亲子与观察层，没有社会状态。P2 要求同时表达社会配偶、
实际繁殖、生物学亲子、照料与群体成员关系。若把这些事实塞进同一张表
（例如用 social partner 推导亲代、或用 `FamilyDefinition` 充当群体），
会直接违反「`ParentChildEdge` 是生物学亲子唯一事实源」这一硬约束，
也会让族谱、繁殖统计与 UI 互相污染。

## 决策

1. **五类事实独立存储，互不推断**：
   - `PairBond`：社会伴侣纽带（长期/季节性/短期，一对多由多条记录表示）；
     不证明实际交配，不提供遗传排他（`genetic_exclusivity_modeled=false`）。
   - `ReproductionEvent`：一次实际繁殖批（每批一条），只记录成功产出；
     后代与亲代仍由 `BirthRecord` / `ParentChildEdge` 表达。
   - `CareRelationship`：照料者与受照料者，照料者可以是亲代或非亲代。
   - `SocialUnit` / `SocialMembership`：稳定共同生活单元与带有效期的成员关系；
     与族谱 `FamilyDefinition` 无关，成员可有或没有亲缘。
   - `Aggregation`：临时聚集，不建立家庭。
2. **社会关系是模拟状态**：进入 `full_state_hash`、快照 v6 与分支；
   与 `identity`/`possession`（只读观察元数据、明确排除哈希）相反。
3. **确定性仲裁**：
   - 关系变更三段式：收集候选 → 固定排序（score 降序、双方 ID 升序）→ 单线程提交；
   - 提交前重新校验容量/存活/已有关系，禁止同一窗口内重复突破并发上限；
   - 全部集合使用 `BTreeMap`/`BTreeSet`，不依赖 `HashMap` 迭代顺序；
   - 死亡终止优先级最高，且独立记录 `PartnerDeath` 等终结原因；
   - 状态机带滞回（`dissolve < weaken < recover`），避免逐 Tick 抖动。
4. **随机性边界**：社会性状继承使用新增的固定子流 `RngStreamId::Social`；
   纽带形成、照料选择、共居晋升、成员离群完全确定性，不抽取随机数。
5. **成本边界**：只有照料会改变能量流（内部转移 + 耗散入能量账）；
   其余社会关系不产生任何资源或保护加成（`resource_effect=none_except_care`）。
6. **窗口统计**：所有统计按窗口提交，带 `samples / individuals_sampled / live_count /
   coverage_state`，禁止只给单点数字；关系历史保留有效期，不删除。
   其中 `samples` 为个体评估次数（累加），`individuals_sampled` 为窗口内被评估过的
   **去重个体数**，覆盖率按后者与 `live_count` 比较；二者不可互替代。

## 后果

- 社会关系可被哈希、快照、分支与查询直接验证（SOC-01~06、TEST-013~017）；
- 繁殖计数存在三种口径（每子代 / 每批 / 每尝试），报告与 DTO 必须携带
  `count_basis`，禁止相加；
- 照料成本会让 Stage 5A 的生态曲线与 Stage 4 不可直接比较，这是预期语义变化；
- `migration_tendency` / `following_tendency` 只保留 schema 字段并标 `unsupported`，
  Stage 5B 前不得读取。
