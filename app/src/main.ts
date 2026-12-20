// Stage 2 观察 UI 主程序：拉帧、渲染、面板、命令与证据采集。
//
// 只读原则：所有模拟写入都必须通过 `submit(CommandEnvelope)`；
// 前端从不持有任何引擎状态副本用于回写，只展示后端发布的 DTO。

import { invoke } from "@tauri-apps/api/core";
import { WorldMap, type LayerFrame, type SpriteDto } from "./worldmap";

type Json = Record<string, unknown>;

interface UiConfig {
  refresh_hz: number;
  layer_refresh_hz: number;
  initial_zoom: "global" | "region" | "habitat" | "organism";
  event_page_size: number;
  zoom: {
    global_cells: number;
    region_cells: number;
    habitat_cells: number;
    organism_perception_factor: number;
  };
}

interface LaunchInfo {
  world_size_sbl: number;
  grid_size: number;
  evidence: boolean;
  evidence_out: string | null;
  snapshot_loaded: string | null;
  config_path: string;
  ui?: UiConfig;
  stage3?: Json;
  observation?: ObservationConfig;
  browser_only: boolean;
}

/** Stage 4 观察参数（来自 `config/stage4_baseline.json`，前端禁止硬编码）。 */
interface ObservationConfig {
  possession: { enabled: boolean; evidence_capacity: number; max_observed: number };
  auto_slowdown: boolean;
  slowdown_speed: number;
  slowdown_warn_speed: number;
  follow_camera: boolean;
  query_interval_ms: number;
  history_limit: number;
}

const DEFAULT_OBSERVATION: ObservationConfig = {
  possession: { enabled: true, evidence_capacity: 512, max_observed: 1 },
  auto_slowdown: false,
  slowdown_speed: 10,
  slowdown_warn_speed: 10,
  follow_camera: true,
  query_interval_ms: 250,
  history_limit: 128,
};

/** 基线缺省值（`config/stage2_baseline.json` 的 `ui`/`bridge` 段）。 */
const DEFAULT_UI: UiConfig = {
  refresh_hz: 10,
  layer_refresh_hz: 1,
  initial_zoom: "global",
  event_page_size: 50,
  zoom: {
    global_cells: 128,
    region_cells: 32,
    habitat_cells: 12,
    organism_perception_factor: 2,
  },
};

interface StatusDto {
  tick: number;
  paused: boolean;
  target_speed: number;
  actual_ticks_per_sec: number;
  tick_p50_ms: number;
  tick_p95_ms: number;
  render_fps: number;
  speed_saturated: boolean;
  population: number;
  branch_id: string;
  last_command_seq: number;
  queued_commands: number;
  autosave_path: string | null;
  autosave_error: string | null;
  fatal_error: string | null;
}

interface StageDto {
  age_display: string;
  origin_label: string;
  era_status: string;
  era_note: string;
  founders: number;
  offspring: number;
  sim_year_status: string;
}

interface StatsDto {
  tick: number;
  population_total: number;
  producers: number;
  consumers: number;
  decomposers: number;
  births_total: number;
  deaths_total: number;
  birth_rate_per_ktick: number;
  death_rate_per_ktick: number;
  mean_traits: {
    body_scale: number;
    maintenance_rate: number;
    perception_range: number;
    thermal_optimum: number | null;
  };
  resources: {
    atmosphere_c: number;
    available_n: number;
    available_p: number;
    detritus_c: number;
    living_c: number;
  };
  ledger: {
    energy_residual: number;
    carbon_residual: number;
    nitrogen_residual: number;
    phosphorus_residual: number;
    negative_pool_events: number;
    measured: boolean;
  };
  archive: { births: number; deaths: number; edges: number; max_generation: number };
  identity: { renamed: number; watched: number; favorites: number; identity_schema_version: number };
  events: { total_recorded: number; buffered: number; buffer_capacity: number };
  trends: Array<{
    tick: number;
    population: number;
    atmosphere_c: number;
    available_n: number;
    available_p: number;
  }>;
}

interface PublishedDto {
  publish_seq: number;
  status: StatusDto;
  stats: StatsDto;
  stage: StageDto;
  layer_versions: Array<[string, number, string]>;
  last_result: CommandResult | null;
  last_query_ms: number;
  last_commit_ms: number;
}

interface CommandResult {
  seq: number;
  kind: string;
  accepted: boolean;
  code: string;
  message: string;
  applied_at_tick: number;
}

interface IndividualDto {
  id: string;
  name: string;
  watched: boolean;
  favorite: boolean;
  alive: boolean;
  trophic_mode: string;
  birth_tick: number;
  death_tick: number | null;
  death_cause: string | null;
  origin_type: string;
  parents: Array<{ id: string; name: string }>;
  children_count: number;
  name_history: Array<{ name: string; from_tick: number; to_tick: number | null; source: string }>;
  position: [number, number] | null;
  age_ticks: number;
  age_sim_days: number;
  body_mass: number | null;
  health: number | null;
  energy_reserve: number | null;
  genome: {
    body_scale: number;
    maintenance_rate: number;
    activity_power: number;
    perception_range: number;
    thermal_optimum: number | null;
    reproductive_investment: number;
    trophic_mode: string;
  } | null;
  perception_radius_sbl: number | null;
  perception_radius_cells: number | null;
  behavior: {
    status: string;
    note: string;
    intent?: string | null;
    target_kind?: string | null;
    target_cell?: number | null;
    target_entity?: string | null;
    reason?: string | null;
    last_failure?: string | null;
    cooldown_until_tick?: number | null;
    consecutive_failures?: number | null;
    decision_tick?: number | null;
    executor?: string | null;
    evidence_coverage?: string | null;
  };
  taxon_status: string;
}

interface EvidenceInputsDto {
  energy_reserve: number;
  water_store: number;
  health: number;
  maintenance_e: number;
  age_ticks: number;
  maturity_ticks: number;
  sexual_reproduction: boolean;
  motile: boolean;
  thermal_factor: number;
  cell: number | null;
  environment_ok: boolean;
  perception_sbl: number;
}

interface DecisionEvidenceDto {
  tick: number;
  organism_id: string;
  intent: string;
  target_kind: string;
  target_cell: number | null;
  target_entity: string | null;
  reason: string;
  candidate_reason: string | null;
  inputs: EvidenceInputsDto;
  score: {
    need: number;
    gain: number;
    distance: number;
    env_penalty: number;
    risk: number | null;
    total: number;
    risk_note: string;
  } | null;
  candidate_score: {
    need: number;
    gain: number;
    distance: number;
    env_penalty: number;
    risk: number | null;
    total: number;
    risk_note: string;
  } | null;
  last_failure: string | null;
  cooldown_until_tick: number;
  consecutive_failures: number;
  decision_tick: number;
  locked_until_tick: number;
  executor: string;
  executor_note: string;
}

interface TargetResolutionDto {
  target_kind: string;
  target_cell: number | null;
  target_entity: string | null;
  position: [number, number] | null;
  distance_sbl: number | null;
  within_perception: boolean | null;
  target_state: string;
}

interface PossessionView {
  status: string;
  note: string;
  subject: {
    id: string;
    name: string;
    alive: boolean;
    trophic_mode: string;
    position: [number, number] | null;
    perception_sbl: number | null;
    perception_cells: number | null;
    energy_reserve: number | null;
    water_store: number | null;
    health: number | null;
  } | null;
  current: DecisionEvidenceDto | null;
  history: DecisionEvidenceDto[];
  target: TargetResolutionDto | null;
  failure_classes: Array<{ class: string; supported: boolean; count_in_buffer: number; note: string }>;
  observation: {
    behavior_enabled: boolean;
    evidence_records: number;
    capacity: number;
    dropped: number;
    coverage: string;
    last_decision_tick: number | null;
    executor: string | null;
  };
}

interface EnvCellDto {
  x: number;
  y: number;
  terrain: string;
  is_land: boolean;
  temperature: number;
  light: number;
  soil_moisture: number;
  humidity_status: string;
  air_humidity?: number | null;
  soil_water?: number;
  weather?: string;
  available_n: number;
  available_p: number;
  detritus_c: number;
  atmosphere_c: number;
  organisms: number;
}

interface EventDto {
  event_id: number;
  tick: number;
  kind: string;
  cell: [number, number] | null;
  entities: string[];
  observed: Array<{ label: string; value: string }>;
  associated: Array<{ label: string; value: string }>;
  hypotheses: Array<{ statement: string; required_experiment: string }>;
}

interface EventPage {
  events: EventDto[];
  total_recorded: number;
  buffered: number;
  buffer_capacity: number;
  history_truncated: boolean;
}

interface PedigreeView {
  focus: { id: string; name: string; alive: boolean };
  direct_parents: Array<{ id: string; name: string; alive: boolean }>;
  direct_children: Array<{ id: string; name: string; alive: boolean }>;
  direct_children_total: number;
  family_status: string;
  relation_source: string;
  ancestors: PedigreeSection | null;
  descendants: PedigreeSection | null;
}

interface PedigreeSection {
  direction: string;
  max_generations: number;
  groups: Array<{
    generation: number;
    nodes: Array<{ id: string; name: string; alive: boolean; trophic_mode: string; generation: number }>;
  }>;
  returned: number;
  truncated: boolean;
  depth_limited: boolean;
  next_offset: number | null;
}

interface LayerCatalogueItem {
  id: string;
  ui_layer: number;
  status: string;
  source: string;
  unit: string;
}

const state = {
  launch: null as LaunchInfo | null,
  map: null as WorldMap | null,
  seq: 0,
  published: null as PublishedDto | null,
  selectedId: null as string | null,
  selectedIndividual: null as IndividualDto | null,
  envCell: null as EnvCellDto | null,
  activeLayer: "terrain",
  activeDensity: "producer_density",
  contourVisible: false,
  zoom: "global" as "global" | "region" | "habitat" | "organism",
  eventPage: null as EventPage | null,
  pedigree: null as PedigreeView | null,
  pedigreeGenerations: 3,
  pedigreeOffsets: { ancestors: 0, descendants: 0 },
  selectedCell: null as [number, number] | null,
  lastLayerId: "",
  layerCatalogue: [] as LayerCatalogueItem[],
  layerTimer: 0,
  fps: 0,
  frames: 0,
  lastFrameAt: performance.now(),
  evidenceLayers: [] as Json[],
  possessedId: null as string | null,
  possession: null as PossessionView | null,
  autoSlowed: false,
  followLost: false,
};

const $ = <T extends HTMLElement>(id: string): T => document.getElementById(id) as T;

// ---------------------------------------------------------------- 解码

function decodeFrame(buf: ArrayBuffer): { sprites: SpriteDto[]; header: Json } {
  const view = new DataView(buf);
  let off = 0;
  const magic = String.fromCharCode(
    view.getUint8(0),
    view.getUint8(1),
    view.getUint8(2),
    view.getUint8(3)
  );
  if (magic !== "CVFR") {
    throw new Error(`帧 magic 不匹配: ${magic}`);
  }
  off = 4;
  const version = view.getUint32(off, true);
  off += 4;
  if (version !== 1) {
    throw new Error(`帧版本 ${version} 不受支持`);
  }
  const tick = Number(view.getBigUint64(off, true));
  off += 8;
  const population = view.getUint32(off, true);
  off += 4;
  const producers = view.getUint32(off, true);
  off += 4;
  const consumers = view.getUint32(off, true);
  off += 4;
  const decomposers = view.getUint32(off, true);
  off += 4;
  const births = Number(view.getBigUint64(off, true));
  off += 8;
  const deaths = Number(view.getBigUint64(off, true));
  off += 8;
  const tps = view.getFloat64(off, true);
  off += 8;
  const p50 = view.getFloat64(off, true);
  off += 8;
  const p95 = view.getFloat64(off, true);
  off += 8;
  const count = view.getUint32(off, true);
  off += 4;
  const sprites: SpriteDto[] = new Array(count);
  for (let i = 0; i < count; i += 1) {
    const id = view.getBigUint64(off, true);
    off += 8;
    const x = view.getFloat32(off, true);
    off += 4;
    const y = view.getFloat32(off, true);
    off += 4;
    const mode = view.getUint8(off);
    off += 1;
    const mass = view.getFloat32(off, true);
    off += 4;
    const health = view.getFloat32(off, true);
    off += 4;
    const age = view.getUint32(off, true);
    off += 4;
    sprites[i] = { id, x, y, mode, mass, health, age };
  }
  return {
    sprites,
    header: { tick, population, producers, consumers, decomposers, births, deaths, tps, p50, p95 },
  };
}

function decodeLayer(buf: ArrayBuffer): LayerFrame {
  const view = new DataView(buf);
  const magic = String.fromCharCode(view.getUint8(0), view.getUint8(1), view.getUint8(2), view.getUint8(3));
  if (magic !== "CVLY") {
    throw new Error(`图层 magic 不匹配: ${magic}`);
  }
  let off = 4;
  const version = view.getUint32(off, true);
  off += 4;
  if (version !== 1) {
    throw new Error(`图层版本 ${version} 不受支持`);
  }
  const flags = view.getUint32(off, true);
  off += 4;
  const idLen = view.getUint32(off, true);
  off += 4;
  const idBytes = new Uint8Array(buf, off, idLen);
  const id = new TextDecoder().decode(idBytes);
  off += idLen;
  const dataVersion = view.getBigUint64(off, true);
  off += 8;
  const min = view.getFloat32(off, true);
  off += 4;
  const max = view.getFloat32(off, true);
  off += 4;
  const width = view.getUint32(off, true);
  off += 4;
  const height = view.getUint32(off, true);
  off += 4;
  const count = view.getUint32(off, true);
  off += 4;
  if (flags === 0) {
    const values = new Uint16Array(count);
    for (let i = 0; i < count; i += 1) {
      values[i] = view.getUint16(off, true);
      off += 2;
    }
    return { id, full: true, width, height, min, max, dataVersion, values };
  }
  const changes: Array<[number, number]> = new Array(count);
  for (let i = 0; i < count; i += 1) {
    const cell = view.getUint32(off, true);
    off += 4;
    const value = view.getUint16(off, true);
    off += 2;
    changes[i] = [cell, value];
  }
  return { id, full: false, width, height, min, max, dataVersion, changes };
}

function quantToValue(q: number, min: number, max: number): number {
  return min + (q / 65535) * (max - min);
}

/** 名称/事件事实来自玩家输入或快照，写入 innerHTML 前必须转义。 */
function escapeHtml(text: unknown): string {
  return String(text).replace(/[&<>"']/g, (ch) => {
    switch (ch) {
      case "&":
        return "&amp;";
      case "<":
        return "&lt;";
      case ">":
        return "&gt;";
      case '"':
        return "&quot;";
      default:
        return "&#39;";
    }
  });
}

// ---------------------------------------------------------------- 后端调用

async function loadLaunch(): Promise<void> {
  const info = (await invoke("launch_info")) as LaunchInfo;
  state.launch = info;
}

async function submit(command: Json): Promise<CommandResult> {
  state.seq += 1;
  const envelope = {
    seq: state.seq,
    branch_id: "main",
    target_tick: null,
    command,
  };
  const result = (await invoke("submit", { envelope })) as CommandResult;
  renderCommandResult(result);
  return result;
}

async function query(request: Json): Promise<Json> {
  const res = (await invoke("query", { request })) as Json;
  // 后端用正常 IPC 返回值携带错误：必须在这里统一抛错，
  // 否则错误对象会被强转成 DTO，面板出现 undefined 异常而不是错误信息。
  if (res && res.kind === "error") {
    const message = (res.value as Json | null)?.message ?? "查询失败";
    throw new Error(String(message));
  }
  return res;
}

/** 把查询错误写进指定面板，而不是让异常冒泡成未处理拒绝。 */
function showQueryError(elementId: string, err: unknown): void {
  const message = err instanceof Error ? err.message : String(err);
  $(elementId).textContent = `查询失败：${message}`;
  logLine(`ERR query ${elementId}: ${message}`);
}

/** 诊断日志：写入 reports/stage-2/artifacts/ui-run.log（不参与模拟）。 */
function logLine(message: string): void {
  const line = `[${new Date().toISOString()}] ${message}`;
  if (message.startsWith("ERR")) {
    console.error(line);
  } else {
    console.log(line);
  }
  void invoke("log", { message: line }).catch(() => undefined);
}

async function fetchLayer(id: string, forceFull = false): Promise<LayerFrame | null> {
  try {
    const buf = (await invoke("layer", { id, full: forceFull })) as ArrayBuffer;
    return decodeLayer(buf);
  } catch (err) {
    console.warn("图层拉取失败", id, err);
    return null;
  }
}

// ---------------------------------------------------------------- 渲染

function renderPublished(pub: PublishedDto): void {
  state.published = pub;
  const s = pub.status;
  const st = pub.stage;
  $("stage-age").textContent = `世界年龄：${st.age_display}`;
  $("stage-origin").textContent = `起点：${st.origin_label}（founder ${st.founders} / 后代 ${st.offspring}）`;
  $("stage-era").textContent = `纪元：${st.era_status}`;
  $("stage-tick").textContent = `TICK ${s.tick.toLocaleString()}`;
  $("stage-branch").textContent = `分支 ${s.branch_id}`;

  $("metric-target").textContent = `目标倍率 ${s.target_speed}x`;
  const actual = $("metric-actual");
  actual.textContent = `实际 ${s.actual_ticks_per_sec.toFixed(0)} Tick/s`;
  actual.classList.toggle("slow", !s.paused && !s.speed_saturated);
  $("metric-fps").textContent = `渲染 ${state.fps.toFixed(0)} FPS`;
  $("metric-latency").textContent = `p50 ${s.tick_p50_ms.toFixed(2)} ms / p95 ${s.tick_p95_ms.toFixed(2)} ms`;

  const pauseBtn = $("btn-pause") as HTMLButtonElement;
  pauseBtn.classList.toggle("active", s.paused);

  if (s.fatal_error) {
    const el = $("cmd-stat");
    el.textContent = `模拟已停止：${s.fatal_error}`;
    el.classList.add("warn");
  } else if (s.autosave_error) {
    const el = $("cmd-stat");
    el.textContent = `自动快照失败：${s.autosave_error}`;
    el.classList.add("warn");
  }

  renderStats(pub.stats);
  drawTrend(pub.stats);
  updatePossessionBanner();
  $("events-count").textContent = `累计 ${pub.stats.events.total_recorded} / 缓冲 ${pub.stats.events.buffered}`;
}

function renderStats(stats: StatsDto): void {
  const t = stats.mean_traits;
  const r = stats.resources;
  const l = stats.ledger;
  const html = [
    ["个体总数", stats.population_total],
    ["生产者", stats.producers],
    ["消费者", stats.consumers],
    ["分解者", stats.decomposers],
    ["出生档案 / 死亡", `${stats.births_total} / ${stats.deaths_total}`],
    ["出生/千Tick", stats.birth_rate_per_ktick.toFixed(2)],
    ["死亡/千Tick", stats.death_rate_per_ktick.toFixed(2)],
    ["平均体型", t.body_scale.toFixed(3)],
    ["平均维持代谢", t.maintenance_rate.toFixed(3)],
    ["平均感知(SBL)", t.perception_range.toFixed(2)],
    ["大气碳库", r.atmosphere_c.toFixed(2)],
    ["可利用 N / P", `${r.available_n.toFixed(1)} / ${r.available_p.toFixed(1)}`],
    ["碎屑碳", r.detritus_c.toFixed(1)],
    ["账本残差 E/C/N/P", l.measured
      ? `${l.energy_residual.toExponential(1)} / ${l.carbon_residual.toExponential(1)} / ${l.nitrogen_residual.toExponential(1)} / ${l.phosphorus_residual.toExponential(1)}`
      : "未结算"],
    ["关注 / 收藏", `${stats.identity.watched} / ${stats.identity.favorites}`],
    ["档案 出生/死亡/边", `${stats.archive.births} / ${stats.archive.deaths} / ${stats.archive.edges}`],
    ["最大世代", stats.archive.max_generation],
  ]
    .map(([k, v]) => `<span>${k}</span><b>${v}</b>`)
    .join("");
  $("stats-body").innerHTML = html;
}

function drawTrend(stats: StatsDto): void {
  const canvas = $("trend-canvas") as HTMLCanvasElement;
  const ctx = canvas.getContext("2d")!;
  const w = canvas.width;
  const h = canvas.height;
  ctx.clearRect(0, 0, w, h);
  const trends = stats.trends;
  if (trends.length < 2) {
    ctx.fillStyle = "#8ba0b5";
    ctx.font = "11px Segoe UI";
    ctx.fillText("趋势采样中…", 8, 18);
    return;
  }
  const series: Array<[string, (p: StatsDto["trends"][number]) => number, string]> = [
    ["种群", (p) => p.population, "#6fd08c"],
    ["大气碳", (p) => p.atmosphere_c, "#57c4a3"],
    ["可利用N", (p) => p.available_n, "#e0a458"],
  ];
  let row = 0;
  for (const [, get, color] of series) {
    const values = trends.map(get);
    const min = Math.min(...values);
    const max = Math.max(...values);
    ctx.strokeStyle = color;
    ctx.lineWidth = 1.2;
    ctx.beginPath();
    values.forEach((v, i) => {
      const x = 4 + (i / (values.length - 1)) * (w - 8);
      const y = 6 + row * 28 + (1 - (v - min) / (max - min || 1)) * 20;
      if (i === 0) {
        ctx.moveTo(x, y);
      } else {
        ctx.lineTo(x, y);
      }
    });
    ctx.stroke();
    row += 1;
  }
  ctx.fillStyle = "#8ba0b5";
  ctx.font = "10px Segoe UI";
  ctx.fillText(`绿=种群 青=大气C 橙=可利用N · ${trends.length} 点`, 6, h - 4);
}

function renderCommandResult(result: CommandResult): void {
  const el = $("cmd-stat");
  el.textContent = result.accepted
    ? `命令 #${result.seq} ${result.kind} ✓ @${result.applied_at_tick}`
    : `命令 #${result.seq} ${result.kind} ✗ ${result.code}`;
  el.title = result.message;
  if (!result.accepted) {
    el.classList.add("warn");
  } else {
    el.classList.remove("warn");
  }
}

function renderIndividual(ind: IndividualDto | null): void {
  state.selectedIndividual = ind;
  if (!ind) {
    $("ind-label").textContent = "未选择";
    $("ind-body").textContent = "在地图上点击个体，或从事件/族谱打开";
    $("ind-behavior").textContent = "";
    return;
  }
  $("ind-label").textContent = ind.id;
  const b = ind.behavior;
  const targetText =
    b.target_kind === "entity"
      ? `实体 ${b.target_entity ?? "?"}`
      : b.target_kind === "cell"
        ? `格 ${b.target_cell ?? "?"}`
        : "无";
  const behaviorRows: Array<[string, string]> = [
    ["行为状态", `${b.status} — ${b.note}`],
    ["当前意图", b.intent ?? "—"],
    ["当前目标", `${b.target_kind ?? "—"} / ${targetText}`],
    ["决策原因", b.reason ?? "—"],
    ["最近失败", b.last_failure ?? "—"],
    ["冷却截止 Tick", b.cooldown_until_tick == null ? "—" : b.cooldown_until_tick.toString()],
    ["连续失败", b.consecutive_failures == null ? "—" : b.consecutive_failures.toString()],
    ["上次决策 Tick", b.decision_tick == null ? "—" : b.decision_tick.toString()],
    ["执行器", b.executor ?? "—"],
    ["证据覆盖度", b.evidence_coverage ?? "—"],
  ];
  const rows: Array<[string, string]> = [
    ["名称", `${ind.name}${ind.alive ? "" : "（已死亡）"}`],
    ["状态", ind.alive ? "ALIVE" : `DEAD @${ind.death_tick ?? "?"}`],
    ["功能群", ind.trophic_mode],
    ["来源", ind.origin_type],
    ["出生 Tick", ind.birth_tick.toString()],
    ["年龄", `${ind.age_sim_days.toFixed(1)} 模拟日`],
    ["亲代", ind.parents.length ? ind.parents.map((p) => p.name).join(" / ") : "无（创始/导入）"],
    ["子代", ind.children_count.toString()],
    ["位置(SBL)", ind.position ? `${ind.position[0].toFixed(1)}, ${ind.position[1].toFixed(1)}` : "—"],
    ["感知半径", ind.perception_radius_cells === null ? "—" : `${ind.perception_radius_cells.toFixed(2)} 格（${ind.perception_radius_sbl?.toFixed(1)} SBL）`],
    ["质量/健康", ind.body_mass === null ? "—" : `${ind.body_mass.toFixed(2)} / ${(ind.health ?? 0).toFixed(2)}`],
    ["能量储备", ind.energy_reserve === null ? "—" : ind.energy_reserve.toFixed(2)],
    ["关注/收藏", `${ind.watched ? "是" : "否"} / ${ind.favorite ? "是" : "否"}`],
    ["名称历史", ind.name_history.map((h) => `${h.name}@${h.from_tick}${h.to_tick === null ? "…" : `→${h.to_tick}`}`).join(" | ")],
    ["基因", ind.genome
      ? `体型 ${ind.genome.body_scale.toFixed(2)} · 代谢 ${ind.genome.maintenance_rate.toFixed(2)} · 感知 ${ind.genome.perception_range.toFixed(1)} · 最适温 ${ind.genome.thermal_optimum ?? "待校准"}`
      : "—"],
    ...behaviorRows,
    ["Taxon", ind.taxon_status],
  ];
  $("ind-body").innerHTML = rows
    .map(([k, v]) => `<span>${escapeHtml(k)}</span><b>${escapeHtml(v)}</b>`)
    .join("");
  $("ind-behavior").textContent =
    b.status === "possession"
      ? "已附身：完整证据（评分/历史/感知判定）见“观察模式”面板。"
      : b.status === "engine_state"
        ? "未附身：只显示引擎当前行为状态；评分分解与历史需要只读附身。"
        : b.note;
  $("ind-behavior").classList.toggle("warn", b.status === "not_implemented");
}

function renderEvents(page: EventPage): void {
  state.eventPage = page;
  const list = $("event-list");
  if (!page.events.length) {
    list.textContent = "没有符合条件的事件";
  } else {
    list.innerHTML = page.events
      .slice()
      .reverse()
      .map((e) => {
        const facts = e.observed.map((f) => `${f.label}=${f.value}`).join(" ");
        const cell = e.cell ? ` [${e.cell[0]},${e.cell[1]}]` : "";
        return `<div class="event" data-id="${escapeHtml(e.event_id)}" data-entity="${escapeHtml(e.entities[0] ?? "")}">
          <span class="kind">${escapeHtml(e.kind)}</span> #${escapeHtml(e.event_id)} t${escapeHtml(e.tick)}${cell}<br/>${escapeHtml(facts)}
        </div>`;
      })
      .join("");
    list.querySelectorAll(".event").forEach((node) => {
      node.addEventListener("click", () => {
        const entity = (node as HTMLElement).dataset.entity;
        if (entity) {
          void selectIndividual(entity);
        }
      });
    });
  }
  const truncated = $("events-truncated");
  if (page.history_truncated) {
    truncated.textContent = `事件环已截断：累计 ${page.total_recorded} 条，仅保留最近 ${page.buffered} 条（容量 ${page.buffer_capacity}）`;
    truncated.classList.add("warn");
  } else {
    truncated.textContent = `累计 ${page.total_recorded} 条，全部在环内（容量 ${page.buffer_capacity}）`;
    truncated.classList.remove("warn");
  }
}

function renderPedigree(view: PedigreeView | null): void {
  state.pedigree = view;
  const body = $("ped-body");
  if (!view) {
    body.textContent = "选择个体后可展开族谱";
    $("ped-status").textContent = "";
    return;
  }
  const sections: string[] = [];
  const renderSection = (section: PedigreeSection | null, title: string) => {
    if (!section) {
      return;
    }
    sections.push(`<div class="gen"><div class="gen-head">${escapeHtml(title)}（${section.returned} 个节点）</div>`);
    for (const group of section.groups) {
      sections.push(
        `<div class="gen"><div class="gen-head">第 ${escapeHtml(group.generation)} 代</div>` +
          group.nodes
            .map(
              (n) =>
                `<span class="node ${n.alive ? "" : "dead"}" data-id="${escapeHtml(n.id)}">${escapeHtml(n.name)}</span>`
            )
            .join("") +
          `</div>`
      );
    }
    sections.push("</div>");
  };
  sections.push(
    `<div class="gen"><div class="gen-head">${escapeHtml(view.focus.name)}（${escapeHtml(view.family_status)}）</div></div>`
  );
  renderSection(view.ancestors, "祖先");
  renderSection(view.descendants, "后代");
  body.innerHTML = sections.join("");
  body.querySelectorAll(".node").forEach((node) => {
    node.addEventListener("click", () => {
      const id = (node as HTMLElement).dataset.id;
      if (id) {
        void selectIndividual(id);
      }
    });
  });
  const parts: string[] = [`关系源：${view.relation_source}`];
  const secs = [view.ancestors, view.descendants].filter(
    (s): s is PedigreeSection => s !== null
  );
  const truncated = secs.some((s) => s.truncated);
  const depthLimited = secs.some((s) => s.depth_limited);
  const deepest = secs.reduce((acc, s) => Math.max(acc, s.max_generations ?? 0), 0);
  parts.push(`当前 ${deepest} 代`);
  if (truncated) {
    parts.push("还有更多节点（继续展开翻页）");
  }
  if (depthLimited) {
    parts.push("还有更深世代（继续展开加深代数）");
  }
  if (!truncated && !depthLimited) {
    parts.push("已到已记录亲属末端");
  }
  $("ped-status").textContent = parts.join(" · ");
}

function renderEnvCell(info: EnvCellDto | null): void {
  state.envCell = info;
  if (!info) {
    $("env-cell-label").textContent = "格 —";
    $("env-body").textContent = "点击地图选择环境格";
    return;
  }
  $("env-cell-label").textContent = `格 ${info.x},${info.y} · ${info.terrain}`;
  const rows: Array<[string, string]> = [
    ["陆地", info.is_land ? "是" : "否"],
    ["温度(归一化)", info.temperature.toFixed(3)],
    ["光照", info.light.toFixed(3)],
    ["土壤水分", info.soil_moisture.toFixed(3)],
    ["土壤储水(WU)", (info.soil_water ?? 0).toFixed(2)],
    ["空气湿度", info.air_humidity == null ? info.humidity_status : info.air_humidity.toFixed(3)],
    ["天气", info.weather ?? "not_implemented（动态环境未启用）"],
    ["可利用 N", info.available_n.toFixed(3)],
    ["可利用 P", info.available_p.toFixed(3)],
    ["碎屑碳", info.detritus_c.toFixed(3)],
    ["大气碳库(全局)", info.atmosphere_c.toFixed(2)],
    ["本格个体", info.organisms.toString()],
  ];
  $("env-body").innerHTML = rows
    .map(([k, v]) => `<span>${escapeHtml(k)}</span><b>${escapeHtml(v)}</b>`)
    .join("");
}

function renderLegend(): void {
  const el = $("legend");
  const cat = state.layerCatalogue.find((c) => c.id === state.activeLayer);
  if (!cat) {
    el.textContent = "";
    return;
  }
  const status = cat.status === "ok" ? "" : `（${cat.status}）`;
  el.innerHTML = `图层 ${escapeHtml(cat.ui_layer)} · <b style="color:#d7e2ee">${escapeHtml(cat.id)}</b>${escapeHtml(status)}<br/>来源：${escapeHtml(cat.source)}<br/>单位：${escapeHtml(cat.unit)}`;
}

async function refreshCatalogue(): Promise<void> {
  try {
    const res = await query({ kind: "layer_catalogue" });
    state.layerCatalogue = (res.value ?? []) as LayerCatalogueItem[];
    renderLegend();
  } catch (err) {
    showQueryError("legend", err);
  }
}

async function selectIndividual(
  id: string,
  options: { pedigree?: boolean; quiet?: boolean } = {}
): Promise<void> {
  try {
    const res = await query({ kind: "individual", id });
    const ind = (res.value ?? null) as IndividualDto | null;
    renderIndividual(ind);
    state.selectedId = ind ? ind.id : null;
    if (state.map && ind) {
      state.map.setSelection(BigInt(ind.id));
    }
    if (ind && state.zoom === "organism") {
      state.map?.zoomToPreset("organism", ind.perception_radius_sbl ?? 5);
    }
    if (ind && options.pedigree !== false) {
      await loadPedigree(id, "reset");
    }
  } catch (err) {
    if (options.quiet) {
      return;
    }
    showQueryError("ind-body", err);
  }
}

type PedigreeMode = "reset" | "more" | "deeper";

async function loadPedigree(id: string, mode: PedigreeMode): Promise<void> {
  const direction = ($("ped-direction") as HTMLSelectElement).value;
  const selected = Number(($("ped-generations") as HTMLSelectElement).value);
  let generations: number;
  if (mode === "reset") {
    state.pedigreeGenerations = selected;
    state.pedigreeOffsets = { ancestors: 0, descendants: 0 };
    generations = selected;
  } else if (mode === "deeper") {
    // 加深代数必须回到第一页，否则旧 offset 会越过新深度的节点集。
    state.pedigreeGenerations = Math.min(64, state.pedigreeGenerations + selected);
    state.pedigreeOffsets = { ancestors: 0, descendants: 0 };
    generations = state.pedigreeGenerations;
  } else {
    generations = state.pedigreeGenerations;
  }
  try {
    const res = await query({
      kind: "pedigree",
      id,
      direction,
      generations,
      ancestors_offset: state.pedigreeOffsets.ancestors,
      descendants_offset: state.pedigreeOffsets.descendants,
      alive_only: false,
    });
    const view = (res.value ?? null) as PedigreeView | null;
    if (!view) {
      renderPedigree(null);
      return;
    }
    // 两个方向各自分页：一个方向翻页不能把另一个方向也跳过一页。
    state.pedigreeOffsets = {
      ancestors: view.ancestors?.next_offset ?? state.pedigreeOffsets.ancestors,
      descendants: view.descendants?.next_offset ?? state.pedigreeOffsets.descendants,
    };
    renderPedigree(view);
  } catch (err) {
    showQueryError("ped-status", err);
  }
}

/** “继续展开”：先翻页，翻完后再加深代数。 */
function expandPedigree(): void {
  if (!state.selectedId) {
    return;
  }
  const sections = [state.pedigree?.ancestors, state.pedigree?.descendants].filter(
    (s): s is PedigreeSection => !!s
  );
  if (sections.some((s) => s.truncated)) {
    void loadPedigree(state.selectedId, "more");
  } else if (sections.some((s) => s.depth_limited)) {
    void loadPedigree(state.selectedId, "deeper");
  } else {
    $("ped-status").textContent = "已到已记录亲属末端，没有更深世代";
  }
}

async function refreshEvents(): Promise<void> {
  const kind = ($("event-kind") as HTMLSelectElement).value;
  const entity = ($("event-entity") as HTMLInputElement).value.trim();
  const ui = state.launch?.ui ?? DEFAULT_UI;
  try {
    const res = await query({
      kind: "events",
      filter: {
        since_event_id: 0,
        kind: kind || null,
        entity: entity || null,
        limit: ui.event_page_size,
      },
    });
    renderEvents((res.value ?? null) as EventPage);
  } catch (err) {
    showQueryError("event-list", err);
  }
}

async function selectCell(x: number, y: number): Promise<void> {
  state.selectedCell = [x, y];
  try {
    const res = await query({ kind: "env_cell", x, y });
    renderEnvCell((res.value ?? null) as EnvCellDto);
  } catch (err) {
    showQueryError("env-body", err);
  }
}

/** 模拟继续推进时，档案/环境格必须跟着刷新，不能停留在点击那一刻。 */
async function refreshSelection(): Promise<void> {
  if (state.selectedId) {
    await selectIndividual(state.selectedId, { pedigree: false, quiet: true });
  }
  const cell = state.selectedCell;
  if (cell) {
    try {
      const res = await query({ kind: "env_cell", x: cell[0], y: cell[1] });
      renderEnvCell((res.value ?? null) as EnvCellDto);
    } catch {
      // 自动刷新失败不覆盖已有面板；下一次轮询会重试。
    }
  }
}

/** Stage 3 面板：天气 / R1 漏斗 / 行为失败 / 播报（全部来自引擎只读查询）。 */
async function refreshStage3(): Promise<void> {
  try {
    const [weather, funnel, behavior, broadcast] = await Promise.all([
      query({ kind: "stage3", query: "weather" }),
      query({ kind: "stage3", query: "funnel" }),
      query({ kind: "stage3", query: "behavior" }),
      query({ kind: "stage3", query: "broadcast" }),
    ]);
    const w = (weather.value ?? {}) as Json;
    const regions = (w.regions ?? []) as Json[];
    const counts: Record<string, number> = {};
    for (const r of regions) {
      const k = String(r.current ?? "unknown");
      counts[k] = (counts[k] ?? 0) + 1;
    }
    $("stage3-label").textContent = w.enabled ? "动态环境已启用" : "动态环境未启用";
    $("stage3-weather").innerHTML = Object.entries(counts)
      .map(([k, v]) => `<span>${escapeHtml(k)}</span><b>${v} 区域</b>`)
      .join("") || "<span>天气</span><b>not_implemented</b>";

    const f = (funnel.value ?? {}) as Json;
    const cur = (f.current ?? {}) as Json;
    $("stage3-window").textContent = String(f.window_ticks ?? "—");
    const ov = (cur.oviparity ?? {}) as Json;
    const vi = (cur.viviparity ?? {}) as Json;
    const failures = (cur.failures ?? {}) as Record<string, number>;
    $("stage3-funnel").innerHTML = [
      ["窗口", `${cur.window_start_tick ?? "—"} → ${cur.window_end_tick ?? "—"}`],
      ["覆盖度", String(cur.coverage ?? "—")],
      ["样本量", String(cur.sample_size ?? 0)],
      ["接触/条件/接受", `${cur.contact ?? 0} / ${cur.eligible ?? 0} / ${cur.accepted ?? 0}`],
      ["受精/出生/成熟再繁殖", `${cur.fertilized ?? 0} / ${cur.viable_offspring ?? 0} / ${cur.reproductive_offspring ?? 0}`],
      ["卵生 产卵/孵化", `${ov.laid ?? 0} / ${ov.hatched ?? 0}`],
      ["胎生 妊娠/分娩", `${vi.pregnancies ?? 0} / ${vi.delivered ?? 0}`],
      ["外部种子（生产者）", String(cur.external_seed ?? 0)],
      ["失败合计", String(Object.values(failures).reduce((a, b) => a + b, 0))],
    ]
      .map(([k, v]) => `<span>${escapeHtml(k)}</span><b>${escapeHtml(v)}</b>`)
      .join("");

    const beh = (behavior.value ?? {}) as Json;
    const bw = (beh.current ?? {}) as Json;
    const bf = (bw.failures ?? {}) as Record<string, number>;
    const bRows: Array<[string, string]> = [
      ["启用", beh.enabled ? "是" : "否"],
      ["决策/切换", `${bw.samples ?? 0} / ${bw.switches ?? 0}`],
      ["冷却命中", String(bw.cooldown_hits ?? 0)],
    ];
    for (const [k, v] of Object.entries(bf)) {
      bRows.push([`失败·${k}`, String(v)]);
    }
    $("stage3-behavior").innerHTML = bRows
      .map(([k, v]) => `<span>${escapeHtml(k)}</span><b>${escapeHtml(v)}</b>`)
      .join("");

    const b = (broadcast.value ?? {}) as Json;
    const items = (b.items ?? []) as Json[];
    $("stage3-broadcast").innerHTML = items.length
      ? items
          .slice(-8)
          .reverse()
          .map(
            (i) =>
              `<div class="event"><b>${escapeHtml(String(i.kind ?? ""))}</b> · ${escapeHtml(
                String(i.phase ?? "")
              )} · t${escapeHtml(String(i.tick ?? ""))}${
                i.cell ? ` · 格 ${escapeHtml((i.cell as number[]).join(","))}` : ""
              }</div>`
          )
          .join("")
      : "—";
  } catch (err) {
    showQueryError("stage3", err);
  }
}

// ---------------------------------------------------------------- 只读附身

const POSSESSION_STATUS_TEXT: Record<string, string> = {
  ok: "观察中",
  not_possessed: "未附身",
  insufficient_evidence: "证据不足",
  organism_dead: "个体已死亡",
  unknown_target: "目标不存在",
  not_implemented: "行为未启用",
};

function targetSummary(rec: DecisionEvidenceDto): string {
  if (rec.target_kind === "entity") return `实体 ${rec.target_entity ?? "?"}`;
  if (rec.target_kind === "cell") return `格 ${rec.target_cell ?? "?"}`;
  return "无目标";
}

function renderPossession(view: PossessionView | null): void {
  state.possession = view;
  const statusEl = $("poss-status");
  const subjectEl = $("poss-subject");
  const currentEl = $("poss-current");
  const scoreEl = $("poss-score");
  const failuresEl = $("poss-failures");
  const historyEl = $("poss-history");
  if (!view) {
    statusEl.textContent = "未附身";
    subjectEl.textContent = "选择个体后点击“只读附身”";
    currentEl.textContent = "—";
    scoreEl.textContent = "—";
    failuresEl.textContent = "—";
    historyEl.textContent = "—";
    state.map?.clearObservation();
    return;
  }
  statusEl.textContent = `${POSSESSION_STATUS_TEXT[view.status] ?? view.status} · 证据 ${view.observation.evidence_records}/${view.observation.capacity}`;
  statusEl.title = view.note;

  if (!view.subject) {
    subjectEl.textContent = view.note;
  } else {
    const s = view.subject;
    subjectEl.innerHTML = [
      ["个体", `${s.name} (${s.id})`],
      ["状态", s.alive ? "ALIVE" : "DEAD（只读历史）"],
      ["功能群", s.trophic_mode],
      ["位置(SBL)", s.position ? `${s.position[0].toFixed(1)}, ${s.position[1].toFixed(1)}` : "—"],
      ["感知", s.perception_cells == null ? "—" : `${s.perception_cells.toFixed(2)} 格 / ${s.perception_sbl?.toFixed(1)} SBL`],
      ["能量/水/健康", `${(s.energy_reserve ?? 0).toFixed(2)} / ${(s.water_store ?? 0).toFixed(2)} / ${(s.health ?? 0).toFixed(2)}`],
      ["证据覆盖度", `${view.observation.coverage}（丢失 ${view.observation.dropped}）`],
    ]
      .map(([k, v]) => `<span>${escapeHtml(k)}</span><b>${escapeHtml(v)}</b>`)
      .join("");
  }

  const cur = view.current;
  if (!cur) {
    currentEl.textContent = view.note;
  } else {
    const t = view.target;
    const rows: Array<[string, string]> = [
      ["意图", cur.intent],
      ["目标", `${cur.target_kind} / ${targetSummary(cur)}`],
      ["决策原因", cur.reason],
      ["候选原因", cur.candidate_reason ?? "—"],
      ["上次决策 Tick", cur.decision_tick.toString()],
      ["最近失败", cur.last_failure ?? "无"],
      ["冷却截止 Tick", cur.cooldown_until_tick.toString()],
      ["连续失败", cur.consecutive_failures.toString()],
      ["执行器", cur.executor],
      ["目标定位", t == null ? "—" : `${t.target_state} · ${t.within_perception == null ? "—" : t.within_perception ? "在感知内" : "超出感知"} · ${t.distance_sbl == null ? "—" : `${t.distance_sbl.toFixed(2)} SBL`}`],
      ["执行说明", cur.executor_note],
    ];
    currentEl.innerHTML = rows
      .map(([k, v]) => `<span>${escapeHtml(k)}</span><b>${escapeHtml(v)}</b>`)
      .join("");
    const score = cur.score;
    const inputs = cur.inputs;
    const scoreRows: Array<[string, string]> = score
      ? [
          ["需求", score.need.toFixed(3)],
          ["收益", score.gain.toFixed(3)],
          ["距离成本", score.distance.toFixed(3)],
          ["环境惩罚", score.env_penalty.toFixed(3)],
          ["风险", score.risk === null ? "未接线（不是 0）" : score.risk.toFixed(3)],
          ["当前总分", score.total.toFixed(3)],
          ...(cur.candidate_score
            ? ([
                ["候选总分", cur.candidate_score.total.toFixed(3)],
                ["候选·需求/收益", `${cur.candidate_score.need.toFixed(3)} / ${cur.candidate_score.gain.toFixed(3)}`],
              ] as Array<[string, string]>)
            : []),
          ["输入·能量", inputs.energy_reserve.toFixed(3)],
          ["输入·水", inputs.water_store.toFixed(3)],
          ["输入·维持代谢", inputs.maintenance_e.toFixed(4)],
          ["输入·年龄/成熟", `${inputs.age_ticks} / ${inputs.maturity_ticks}`],
          ["输入·可移动/可繁殖", `${inputs.motile ? "是" : "否"} / ${inputs.sexual_reproduction ? "是" : "否"}`],
          ["输入·温度适宜", `${inputs.thermal_factor.toFixed(3)}（${inputs.environment_ok ? "ok" : "不适"}）`],
          ["输入·感知(SBL)", inputs.perception_sbl.toFixed(1)],
        ]
      : [["评分", "该决策没有评分分解（失败/冷却路径）"]];
    scoreEl.innerHTML = scoreRows
      .map(([k, v]) => `<span>${escapeHtml(k)}</span><b>${escapeHtml(v)}</b>`)
      .join("");
  }

  failuresEl.innerHTML = view.failure_classes
    .map(
      (f) =>
        `<span>${escapeHtml(f.class)}${f.supported ? "" : "（不可达）"}</span><b>${f.count_in_buffer}</b>`
    )
    .join("");

  historyEl.innerHTML = view.history.length
    ? view.history
        .slice()
        .reverse()
        .map(
          (r) =>
            `<div class="event"><b>t${escapeHtml(r.tick)}</b> ${escapeHtml(r.intent)} · ${escapeHtml(
              r.reason
            )}${
              r.candidate_reason && r.candidate_reason !== r.reason
                ? `（候选 ${escapeHtml(r.candidate_reason)}）`
                : ""
            } · ${escapeHtml(targetSummary(r))}${r.last_failure ? ` · 失败 ${escapeHtml(r.last_failure)}` : ""}</div>`
        )
        .join("")
    : "—";

  // 地图叠加：感知圈、目标连线、意图/失败标签（纯显示，不改采样尺度）。
  const s = view.subject;
  if (s?.alive && s.position && s.perception_sbl != null) {
    const t = view.target;
    const label = [
      cur?.intent ?? "—",
      cur?.reason ?? "",
      cur?.last_failure ? `失败:${cur.last_failure}` : "",
    ]
      .filter(Boolean)
      .join(" · ");
    state.map?.setObservation({
      x: s.position[0],
      y: s.position[1],
      perceptionSbl: s.perception_sbl,
      target:
        t?.position != null
          ? { x: t.position[0], y: t.position[1], within: t.within_perception === true }
          : null,
      label,
    });
  } else {
    state.map?.clearObservation();
  }
}

async function refreshPossession(): Promise<void> {
  const obs = state.launch?.observation ?? DEFAULT_OBSERVATION;
  try {
    const res = await query({
      kind: "possession",
      id: state.possessedId,
      limit: obs.history_limit,
    });
    const view = (res.value ?? null) as PossessionView | null;
    renderPossession(view);
    if (view?.subject && state.possessedId === null && view.status !== "not_possessed") {
      // 快照恢复了附身注册表：前端接管该对象继续观察。
      state.possessedId = view.subject.id;
    }
    if (view?.subject?.position && !state.followLost && obs.follow_camera) {
      state.map?.setFollow(BigInt(view.subject.id));
    }
    if (view?.status === "not_possessed") {
      state.possessedId = null;
      state.autoSlowed = false;
      state.followLost = false;
      $("mode-badge").hidden = true;
      state.map?.setFollow(null);
    }
    updateFollowButton();
  } catch (err) {
    showQueryError("poss-current", err);
  }
}

async function attachPossession(): Promise<void> {
  const obs = state.launch?.observation ?? DEFAULT_OBSERVATION;
  if (!obs.possession.enabled) {
    $("poss-subject").textContent = "只读附身未启用（possession.enabled=false）";
    return;
  }
  if (!state.selectedId) {
    $("poss-subject").textContent = "请先在地图上选择一个个体";
    return;
  }
  const id = state.selectedId;
  const result = await submit({ type: "set_possession", id });
  if (!result.accepted) {
    $("poss-subject").textContent = `附身失败：${result.code} ${result.message}`;
    return;
  }
  state.possessedId = id;
  state.followLost = false;
  state.autoSlowed = false;
  $("mode-badge").hidden = false;
  if (obs.follow_camera) {
    state.map?.setFollow(BigInt(id));
  }
  updateFollowButton();
  await refreshPossession();
}

async function detachPossession(): Promise<void> {
  await submit({ type: "set_possession", id: null });
  state.possessedId = null;
  state.possession = null;
  state.autoSlowed = false;
  state.followLost = false;
  $("mode-badge").hidden = true;
  $("poss-banner").hidden = true;
  state.map?.setFollow(null);
  state.map?.clearObservation();
  updateFollowButton();
  renderPossession(null);
}

/** 用户拖拽/缩放后暂不跟随；这里提供显式恢复入口。 */
function updateFollowButton(): void {
  const obs = state.launch?.observation ?? DEFAULT_OBSERVATION;
  const alive = state.possession?.subject?.alive === true;
  $("btn-follow").hidden = !(
    obs.follow_camera &&
    state.possessedId &&
    state.followLost &&
    alive
  );
}

/** 高倍率附身保护：默认只提示；`auto_slowdown` 开启时降到合法档位。 */
function updatePossessionBanner(): void {
  const obs = state.launch?.observation ?? DEFAULT_OBSERVATION;
  const banner = $("poss-banner");
  const badge = $("mode-badge");
  const status = state.published?.status;
  if (!state.possessedId || !status) {
    banner.hidden = true;
    badge.hidden = true;
    state.autoSlowed = false;
    return;
  }
  badge.hidden = false;
  badge.textContent = `只读附身 · 实际 ${status.actual_ticks_per_sec.toFixed(0)} Tick/s`;
  const over = !status.paused && status.target_speed > obs.slowdown_warn_speed;
  if (!over) {
    banner.hidden = true;
    state.autoSlowed = false;
    return;
  }
  banner.hidden = false;
  banner.textContent = `高倍率附身：目标 ${status.target_speed}x / 实际 ${status.actual_ticks_per_sec.toFixed(
    0
  )} Tick/s。降速只改推进速度，不改变 Tick 语义。${
    obs.auto_slowdown ? `已自动降速到 ${obs.slowdown_speed}x（可在基线关闭）。` : "可在基线开启自动降速。"
  }`;
  banner.classList.add("warn");
  if (obs.auto_slowdown && status.target_speed > obs.slowdown_speed && !state.autoSlowed) {
    state.autoSlowed = true;
    void submit({ type: "set_speed", multiplier: obs.slowdown_speed }).then(() => refreshPossession());
  }
}

// ---------------------------------------------------------------- 轮询与图层

async function pollOnce(): Promise<void> {
  try {
    const published = (await invoke("published")) as PublishedDto;
    renderPublished(published);
    const buf = (await invoke("frame")) as ArrayBuffer;
    if (buf && buf.byteLength > 0) {
      const { sprites } = decodeFrame(buf);
      state.map?.setSprites(sprites);
      state.frames += 1;
    }
  } catch (err) {
    console.error("轮询失败", err);
  }
}

function startPolling(intervalMs: number): void {
  const loop = async () => {
    await pollOnce();
    window.setTimeout(loop, intervalMs);
  };
  void loop();
}

function startFpsMeter(): void {
  let frames = 0;
  let last = performance.now();
  const tick = () => {
    frames += 1;
    const now = performance.now();
    if (now - last >= 1000) {
      state.fps = (frames * 1000) / (now - last);
      frames = 0;
      last = now;
      void invoke("set_render_fps", { fps: state.fps });
      const el = $("metric-fps");
      el.textContent = `渲染 ${state.fps.toFixed(0)} FPS`;
    }
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
}

async function startLayerLoop(evidence = false): Promise<void> {
  const id =
    state.activeLayer === "producer_density" ||
    state.activeLayer === "consumer_density" ||
    state.activeLayer === "decomposer_density"
      ? state.activeLayer
      : state.activeLayer === "events"
        ? null
        : state.activeLayer;
  if (id === null) {
    state.lastLayerId = "events";
    state.map?.clearEnv();
    try {
      const res = await query({ kind: "events", filter: { limit: 200 } });
      const page = (res.value ?? null) as EventPage | null;
      // 用事件列表前端聚合格标记（事件环只有最近 4096 条）。
      const counts = new Map<string, { cell: [number, number]; count: number; kinds: string[] }>();
      for (const e of page?.events ?? []) {
        if (!e.cell) continue;
        const key = `${e.cell[0]},${e.cell[1]}`;
        const entry = counts.get(key) ?? { cell: e.cell, count: 0, kinds: [] };
        entry.count += 1;
        if (!entry.kinds.includes(e.kind)) entry.kinds.push(e.kind);
        counts.set(key, entry);
      }
      state.map?.setEventMarkers([...counts.values()]);
    } catch (err) {
      showQueryError("legend", err);
    }
    return;
  }
  state.map?.setEventMarkers([]);
  // 切换图层必须强制全量：后端增量是相对它自己的缓存生成的，
  // 客户端刚换了底图时，套用增量会把 A 图层的变化画到 B 图层上。
  const switched = state.lastLayerId !== id;
  state.lastLayerId = id;
  const frame = await fetchLayer(id, evidence || switched);
  if (frame) {
    state.map?.setLayer(frame);
    if (evidence) {
      const sample: Record<string, number> = {};
      if (frame.values) {
        const w = frame.width;
        for (const [cx, cy] of [
          [10, 10],
          [64, 64],
          [100, 30],
        ]) {
          const idx = cy * w + cx;
          if (idx < frame.values.length) {
            sample[`${cx},${cy}`] = quantToValue(frame.values[idx], frame.min, frame.max);
          }
        }
      }
      (state.evidenceLayers ??= []).push({
        layer: id,
        full: frame.full,
        width: frame.width,
        height: frame.height,
        min: frame.min,
        max: frame.max,
        data_version: frame.dataVersion.toString(),
        samples: sample,
      });
    }
  }
}

// ---------------------------------------------------------------- 交互绑定

/** 等高线叠加：参数来自 launch_info.stage3，不在前端硬编码。 */
async function toggleContours(): Promise<void> {
  if (!state.map) return;
  if (!state.contourVisible) {
    state.map.setContours([], false);
    return;
  }
  const contour = ((state.launch?.stage3 ?? {}) as Json).contour as Json | undefined;
  const minZoom = String(contour?.min_zoom ?? "region");
  if (state.zoom === "global" && minZoom !== "global") {
    state.map.setContours([], false);
    state.contourVisible = false;
    $("btn-contour").classList.remove("active");
    showQueryError("contour", new Error(`等高线最低观察级别为 ${minZoom}，请先放大视野`));
    return;
  }
  try {
    const res = await query({
      kind: "stage3",
      query: "contour",
      interval: contour?.interval ?? 0.05,
      major_multiple: contour?.major_multiple ?? 5,
    });
    const segments = (((res.value ?? {}) as Json).segments ?? []) as Array<{
      x1: number;
      y1: number;
      x2: number;
      y2: number;
      major: boolean;
    }>;
    state.map.setContours(segments, true);
  } catch (err) {
    showQueryError("contour", err);
  }
}

function bindControls(): void {
  $("btn-pause").addEventListener("click", () => void submit({ type: "pause" }));
  $("btn-resume").addEventListener("click", () => void submit({ type: "resume" }));
  $("btn-step").addEventListener("click", () => void submit({ type: "step_once" }));

  $("speed-buttons")
    .querySelectorAll("button")
    .forEach((btn) => {
      btn.addEventListener("click", () => {
        const multiplier = Number((btn as HTMLElement).dataset.speed);
        $("speed-buttons")
          .querySelectorAll("button")
          .forEach((b) => b.classList.toggle("active", b === btn));
        void submit({ type: "set_speed", multiplier });
      });
    });

  $("zoom-presets")
    .querySelectorAll("button")
    .forEach((btn) => {
      btn.addEventListener("click", () => {
        const kind = (btn as HTMLElement).dataset.zoom as typeof state.zoom;
        state.zoom = kind;
        $("zoom-presets")
          .querySelectorAll("button")
          .forEach((b) => b.classList.toggle("active", b === btn));
        const perception = state.selectedIndividual?.perception_radius_sbl ?? 5;
        state.map?.zoomToPreset(kind, perception);
      });
    });

  $("layer-buttons")
    .querySelectorAll("button")
    .forEach((btn) => {
      btn.addEventListener("click", () => {
        const layer = (btn as HTMLElement).dataset.layer!;
        if (layer === "producer_density") {
          state.activeLayer = state.activeDensity;
        } else {
          state.activeLayer = layer;
        }
        $("layer-buttons")
          .querySelectorAll("button")
          .forEach((b) => b.classList.toggle("active", b === btn));
        void startLayerLoop(false);
        renderLegend();
      });
    });

  $("density-select")
    .querySelectorAll("button")
    .forEach((btn) => {
      btn.addEventListener("click", () => {
        state.activeDensity = (btn as HTMLElement).dataset.density!;
        $("density-select")
          .querySelectorAll("button")
          .forEach((b) => b.classList.toggle("active", b === btn));
        if (state.activeLayer.startsWith("producer") || state.activeLayer.endsWith("_density")) {
          state.activeLayer = state.activeDensity;
          void startLayerLoop(false);
        }
      });
    });

  $("event-refresh").addEventListener("click", () => void refreshEvents());
  $("btn-contour").addEventListener("click", () => {
    state.contourVisible = !state.contourVisible;
    $("btn-contour").classList.toggle("active", state.contourVisible);
    void toggleContours();
  });
  $("btn-rename").addEventListener("click", () => {
    const name = ($("rename-input") as HTMLInputElement).value.trim();
    if (!state.selectedId || !name) return;
    void submit({ type: "rename", id: state.selectedId, name }).then(async (r) => {
      if (r.accepted) {
        ($("rename-input") as HTMLInputElement).value = "";
        await selectIndividual(state.selectedId!);
      }
    });
  });
  $("btn-watch").addEventListener("click", () => {
    if (!state.selectedId) return;
    const on = !(state.selectedIndividual?.watched ?? false);
    void submit({ type: "set_watch", id: state.selectedId, on }).then(async () => {
      await selectIndividual(state.selectedId!);
    });
  });
  $("btn-favorite").addEventListener("click", () => {
    if (!state.selectedId) return;
    const on = !(state.selectedIndividual?.favorite ?? false);
    void submit({ type: "set_favorite", id: state.selectedId, on }).then(async () => {
      await selectIndividual(state.selectedId!);
    });
  });
  $("btn-possess").addEventListener("click", () => void attachPossession());
  $("btn-unpossess").addEventListener("click", () => void detachPossession());
  $("btn-follow").addEventListener("click", () => {
    if (!state.possessedId) return;
    state.followLost = false;
    state.map?.setFollow(BigInt(state.possessedId));
    updateFollowButton();
  });
  $("ped-query").addEventListener("click", () => {
    if (state.selectedId) void loadPedigree(state.selectedId, "reset");
  });
  $("ped-more").addEventListener("click", () => expandPedigree());
  // 方向或代数改变后重新展开，避免继续使用旧代数/旧分页。
  $("ped-direction").addEventListener("change", () => {
    if (state.selectedId) void loadPedigree(state.selectedId, "reset");
  });
  $("ped-generations").addEventListener("change", () => {
    if (state.selectedId) void loadPedigree(state.selectedId, "reset");
  });
}

// ---------------------------------------------------------------- 证据采集

async function runEvidence(): Promise<void> {
  const ev: Json = {
    gate: "UI-001 / UI-002 / UI-003 / PERF-VIS-001",
    captured_by: "app-evidence-script",
    profile: "release",
    started_at_utc: new Date().toISOString(),
    zoom: [],
    layers: [],
    time_control: [],
    screenshots_schedule: [] as Json[],
  };
  const sleep = (ms: number) => new Promise((r) => window.setTimeout(r, ms));
  const progress = (step: string) => {
    ev["last_step"] = step;
    logLine(`evidence step: ${step}`);
  };
  const shot = (name: string, note: string) => {
    (ev.screenshots_schedule as Json[]).push({
      name,
      note,
      elapsed_ms: Math.round(performance.now()),
    });
  };

  progress("pause");
  await sleep(1500);
  // 先暂停，保证证据可复现。
  await submit({ type: "pause" });
  await sleep(400);

  // 预热：跑一小段 10x，让事件图层与生态统计有真实数据可展示（否则 tick≈0 全空）。
  progress("warmup");
  await submit({ type: "set_speed", multiplier: 10 });
  await submit({ type: "resume" });
  await sleep(8000);
  await submit({ type: "pause" });
  await sleep(400);
  logLine(`evidence: warmup tick=${state.published?.status.tick ?? -1}`);

  // UI-001 四级缩放。
  const zoomButtons = document.querySelectorAll<HTMLButtonElement>("#zoom-presets button");
  if (!state.selectedId) {
    const first = state.map?.firstOrganismId() ?? null;
    if (first !== null) {
      await selectIndividual(first.toString());
    }
  }
  for (const kind of ["global", "region", "habitat", "organism"] as const) {
    progress(`zoom-${kind}`);
    state.zoom = kind;
    zoomButtons.forEach((b) => b.classList.toggle("active", b.dataset.zoom === kind));
    const perception = state.selectedIndividual?.perception_radius_sbl ?? 5;
    state.map?.zoomToPreset(kind, perception);
    await sleep(500);
    const info = state.map!.cameraInfo();
    (ev.zoom as Json[]).push({
      preset: kind,
      span_cells: info.spanCells,
      center_cells: info.centerCells,
      expected:
        kind === "global"
          ? 128
          : kind === "region"
            ? 32
            : kind === "habitat"
              ? 12
              : `2 × 感知半径（当前 ${perception} SBL）`,
    });
    shot(`zoom-${kind}`, `视野 ${info.spanCells.toFixed(2)} 格`);
    await sleep(900);
  }

  // UI-002 六图层（C/N/P 三个独立图层分别取样）。
  const layerButtons = document.querySelectorAll<HTMLButtonElement>("#layer-buttons button");
  const layerSequence: Array<[string, string]> = [
    ["terrain", "1 地形底图"],
    ["temperature", "2 温湿度（仅温度；空气湿度 not_implemented）"],
    ["soil_moisture", "3 土壤水分"],
    ["carbon", "4C 碳"],
    ["nitrogen", "4N 氮"],
    ["phosphorus", "4P 磷"],
    ["producer_density", "5 功能群密度"],
    ["events", "6 事件标记"],
  ];
  for (const [id, label] of layerSequence) {
    progress(`layer-${id}`);
    state.evidenceLayers = [];
    if (id === "events") {
      // 事件标记不是环境场，单独记录聚合结果与截断状态。
      state.activeLayer = id;
      layerButtons.forEach((b) => b.classList.toggle("active", b.dataset.layer === id));
      renderLegend();
      await startLayerLoop(true);
      const res = await query({ kind: "events", filter: { limit: 200 } });
      const page = (res.value ?? null) as EventPage;
      (ev.layers as Json[]).push({
        id,
        label,
        catalogue: null,
        decoded: {
          event_count: page.events.length,
          total_recorded: page.total_recorded,
          buffered: page.buffered,
          history_truncated: page.history_truncated,
          marker_cells: new Set(
            page.events.filter((e) => e.cell).map((e) => `${e.cell![0]},${e.cell![1]}`)
          ).size,
        },
        legend: ($("legend").textContent ?? "").trim(),
      });
      shot(`layer-${id}`, label);
      await sleep(900);
      continue;
    }
    state.activeLayer = id;
    layerButtons.forEach((b) => b.classList.toggle("active", b.dataset.layer === id));
    await startLayerLoop(true);
    await refreshCatalogue();
    renderLegend();
    await sleep(600);
    (ev.layers as Json[]).push({
      id,
      label,
      catalogue: state.layerCatalogue.find((c) => c.id === (id === "producer_density" ? "producer_density" : id)) ?? null,
      decoded: state.evidenceLayers ?? [],
      legend: ($("legend").textContent ?? "").trim(),
    });
    shot(`layer-${id}`, label);
    await sleep(900);
  }

  // UI-003 时间控制：暂停/单步/各倍率实测。
  // 截图前回到全球视野并同步按钮/图例，避免沿用个体特写与上一个图层的说明。
  state.zoom = "global";
  zoomButtons.forEach((b) => b.classList.toggle("active", b.dataset.zoom === "global"));
  state.map?.zoomToPreset("global");
  state.activeLayer = "terrain";
  layerButtons.forEach((b) => b.classList.toggle("active", b.dataset.layer === "terrain"));
  renderLegend();
  await startLayerLoop(false);
  await submit({ type: "pause" });
  await sleep(600);
  const tickPaused = state.published!.status.tick;
  await submit({ type: "step_once" });
  await sleep(400);
  const tickStepped = state.published!.status.tick;
  (ev.time_control as Json[]).push({
    action: "pause_then_step",
    tick_before: tickPaused,
    tick_after_step: tickStepped,
    step_delta: tickStepped - tickPaused,
  });

  for (const speed of [1, 5, 10, 50, 100]) {
    progress(`speed-${speed}`);
    await submit({ type: "set_speed", multiplier: speed });
    if (speed === 1) {
      await submit({ type: "resume" });
    }
    await sleep(1000);
    const t0 = state.published!.status.tick;
    const fps0 = state.fps;
    await sleep(3000);
    const t1 = state.published!.status.tick;
    const status = state.published!.status;
    (ev.time_control as Json[]).push({
      action: "measure_speed",
      target_speed: speed,
      measured_ticks_per_sec: (t1 - t0) / 3,
      reported_actual_ticks_per_sec: status.actual_ticks_per_sec,
      speed_saturated: status.speed_saturated,
      render_fps_avg: (fps0 + state.fps) / 2,
      p50_ms: status.tick_p50_ms,
      p95_ms: status.tick_p95_ms,
      tick_from: t0,
      tick_to: t1,
    });
    shot(`speed-${speed}x`, `目标 ${speed}x / 实际 ${status.actual_ticks_per_sec.toFixed(0)} Tick/s`);
    await sleep(600);
  }

  // 恢复暂停，避免证据跑完后世界继续推进（截图阶段仍可观察）。
  progress("final-pause");
  await submit({ type: "pause" });
  progress("final-write");
  ev["finished_at_utc"] = new Date().toISOString();
  ev["published_after"] = {
    tick: state.published!.status.tick,
    population: state.published!.status.population,
    events_total: state.published!.stats.events.total_recorded,
  };
  const path = await invoke("write_evidence", { payload: ev });
  logLine(`evidence: written to ${path}`);
  document.title = "Codex Vitae — evidence done";
}


// ---------------------------------------------------------------- 启动

async function boot(): Promise<void> {
  logLine("boot: start");
  await loadLaunch();
  const launch = state.launch!;
  const ui = launch.ui ?? DEFAULT_UI;
  logLine(`boot: launch_info ${JSON.stringify(launch)}`);
  const canvas = $("map-canvas") as HTMLCanvasElement;
  const cellSbl = launch.world_size_sbl / launch.grid_size;
  const map = new WorldMap({
    worldSizeSbl: launch.world_size_sbl,
    gridSize: launch.grid_size,
    zoomPresets: {
      regionSpanSbl: ui.zoom.region_cells * cellSbl,
      habitatSpanSbl: ui.zoom.habitat_cells * cellSbl,
      organismPerceptionFactor: ui.zoom.organism_perception_factor,
    },
    onSelectSprite: (id) => {
      if (id === null) {
        renderIndividual(null);
        state.selectedId = null;
      } else {
        void selectIndividual(id.toString());
      }
    },
    onSelectCell: (x, y) => void selectCell(x, y),
    onFollowLost: () => {
      // 用户手动拖拽/缩放后不再强制居中；附身证据仍继续采集。
      state.followLost = true;
      updateFollowButton();
    },
    onCameraChange: (info) => {
      const hud = $("map-hud");
      const chapter = `视野 ${info.spanCells.toFixed(1)} 格 · 中心 ${info.centerCells[0].toFixed(1)}, ${info.centerCells[1].toFixed(1)}`;
      hud.textContent = `${chapter}\n1 格 = ${cellSbl} SBL · ${launch.world_size_sbl} × ${launch.world_size_sbl} SBL${launch.snapshot_loaded ? `\n快照 ${launch.snapshot_loaded}` : ""}`;
    },
  });
  state.map = map;
  await map.init(canvas);
  state.zoom = ui.initial_zoom;
  document
    .querySelectorAll<HTMLButtonElement>("#zoom-presets button")
    .forEach((b) => b.classList.toggle("active", b.dataset.zoom === ui.initial_zoom));
  map.zoomToPreset(ui.initial_zoom, 5);
  logLine("boot: map initialised");

  bindControls();
  startFpsMeter();
  await pollOnce();
  logLine("boot: first poll done");
  await refreshCatalogue();
  await startLayerLoop(false);
  await refreshEvents();
  await refreshStage3();
  await refreshPossession();
  logLine("boot: panels initialised");
  const refreshMs = Math.max(20, 1000 / (ui.refresh_hz > 0 ? ui.refresh_hz : 10));
  const layerMs = Math.max(200, 1000 / (ui.layer_refresh_hz > 0 ? ui.layer_refresh_hz : 1));
  const obs = launch.observation ?? DEFAULT_OBSERVATION;
  startPolling(refreshMs);
  window.setInterval(() => void startLayerLoop(false), layerMs);
  // 附身证据轮询：只读查询在引擎提交点执行，不阻塞模拟。
  window.setInterval(
    () => void refreshPossession(),
    Math.max(50, obs.query_interval_ms)
  );
  // 事件面板低频自动刷新（事件环有界，只展示最近窗口）。
  window.setInterval(() => void refreshEvents(), 5000);
  // Stage 3 面板低频刷新（天气/漏斗/行为/播报）。
  window.setInterval(() => void refreshStage3(), 5000);
  // 档案/环境格跟随模拟推进刷新（证据模式下由脚本控制，不自动刷新）。
  if (!launch.evidence) {
    window.setInterval(() => void refreshSelection(), layerMs);
  }

  if (launch.evidence) {
    logLine("boot: starting evidence run");
    runEvidence().catch(async (err) => {
      // 证据脚本失败必须留下可排查的痕迹，而不是静默停住。
      const payload = {
        gate: "UI-001 / UI-002 / UI-003",
        error: String(err),
        stack: (err as Error)?.stack ?? null,
        at_utc: new Date().toISOString(),
        state_hint: {
          zoom: state.zoom,
          layers_captured: state.evidenceLayers.length,
          phase: document.title,
        },
      };
      logLine(`ERR evidence failed: ${String(err)}`);
      logLine(`ERR stack: ${(err as Error)?.stack ?? "n/a"}`);
      try {
        await invoke("write_evidence", { payload });
      } catch (writeErr) {
        console.error("证据写入失败", writeErr);
      }
      document.title = "Codex Vitae — evidence error";
    });
  }
}

declare global {
  interface Window {
    __CV_STATE__: typeof state;
  }
}
window.__CV_STATE__ = state;

void boot();
