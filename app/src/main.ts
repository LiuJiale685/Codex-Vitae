// Stage 2 观察 UI 主程序：拉帧、渲染、面板、命令与证据采集。
//
// 只读原则：所有模拟写入都必须通过 `submit(CommandEnvelope)`；
// 前端从不持有任何引擎状态副本用于回写，只展示后端发布的 DTO。

import { invoke } from "@tauri-apps/api/core";
import { WorldMap, type LayerFrame, type SpriteDto } from "./worldmap";

type Json = Record<string, unknown>;

interface LaunchInfo {
  world_size_sbl: number;
  grid_size: number;
  evidence: boolean;
  evidence_out: string | null;
  snapshot_loaded: string | null;
  config_path: string;
  browser_only: boolean;
}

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
  behavior: { status: string; note: string };
  taxon_status: string;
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
  zoom: "global" as "global" | "region" | "habitat" | "organism",
  eventPage: null as EventPage | null,
  pedigree: null as PedigreeView | null,
  pedigreeOffset: 0,
  layerCatalogue: [] as LayerCatalogueItem[],
  layerTimer: 0,
  fps: 0,
  frames: 0,
  lastFrameAt: performance.now(),
  evidenceLayers: [] as Json[],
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
  return (await invoke("query", { request })) as Json;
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
  }

  renderStats(pub.stats);
  drawTrend(pub.stats);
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
    ["行为目标", `${ind.behavior.status} — ${ind.behavior.note}`],
    ["Taxon", ind.taxon_status],
  ];
  $("ind-body").innerHTML = rows.map(([k, v]) => `<span>${k}</span><b>${v}</b>`).join("");
  $("ind-behavior").textContent = "提示：行为目标/失败原因属 Stage 4，当前为未实现占位。";
  $("ind-behavior").classList.add("warn");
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
        return `<div class="event" data-id="${e.event_id}" data-entity="${e.entities[0] ?? ""}">
          <span class="kind">${e.kind}</span> #${e.event_id} t${e.tick}${cell}<br/>${facts}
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
    sections.push(`<div class="gen"><div class="gen-head">${title}（${section.returned} 个节点）</div>`);
    for (const group of section.groups) {
      sections.push(
        `<div class="gen"><div class="gen-head">第 ${group.generation} 代</div>` +
          group.nodes
            .map(
              (n) =>
                `<span class="node ${n.alive ? "" : "dead"}" data-id="${n.id}">${n.name}</span>`
            )
            .join("") +
          `</div>`
      );
    }
    sections.push("</div>");
  };
  sections.push(
    `<div class="gen"><div class="gen-head">${view.focus.name}（${view.family_status}）</div></div>`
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
  const sec = view.descendants ?? view.ancestors;
  if (sec) {
    if (sec.truncated) {
      parts.push(`已截断，可继续展开（offset ${sec.next_offset ?? "—"}）`);
    }
    if (sec.depth_limited) {
      parts.push("代数上限已到，继续展开可获得更深一代");
    }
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
    ["空气湿度", info.humidity_status],
    ["可利用 N", info.available_n.toFixed(3)],
    ["可利用 P", info.available_p.toFixed(3)],
    ["碎屑碳", info.detritus_c.toFixed(3)],
    ["大气碳库(全局)", info.atmosphere_c.toFixed(2)],
    ["本格个体", info.organisms.toString()],
  ];
  $("env-body").innerHTML = rows.map(([k, v]) => `<span>${k}</span><b>${v}</b>`).join("");
}

function renderLegend(): void {
  const el = $("legend");
  const cat = state.layerCatalogue.find((c) => c.id === state.activeLayer);
  if (!cat) {
    el.textContent = "";
    return;
  }
  const status = cat.status === "ok" ? "" : `（${cat.status}）`;
  el.innerHTML = `图层 ${cat.ui_layer} · <b style="color:#d7e2ee">${cat.id}</b>${status}<br/>来源：${cat.source}<br/>单位：${cat.unit}`;
}

async function refreshCatalogue(): Promise<void> {
  const res = await query({ kind: "layer_catalogue" });
  state.layerCatalogue = (res.value ?? []) as LayerCatalogueItem[];
  renderLegend();
}

async function selectIndividual(id: string): Promise<void> {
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
  if (ind) {
    await loadPedigree(id, true);
  }
}

async function loadPedigree(id: string, reset: boolean): Promise<void> {
  const direction = ($("ped-direction") as HTMLSelectElement).value;
  const generations = Number(($("ped-generations") as HTMLSelectElement).value);
  const offset = reset ? 0 : state.pedigreeOffset;
  const res = await query({
    kind: "pedigree",
    id,
    direction,
    generations,
    offset,
    alive_only: false,
  });
  const view = (res.value ?? null) as PedigreeView | null;
  if (!view) {
    renderPedigree(null);
    return;
  }
  const sec = view.descendants ?? view.ancestors;
  state.pedigreeOffset = sec?.next_offset ?? 0;
  renderPedigree(view);
}

async function refreshEvents(): Promise<void> {
  const kind = ($("event-kind") as HTMLSelectElement).value;
  const entity = ($("event-entity") as HTMLInputElement).value.trim();
  const res = await query({
    kind: "events",
    filter: {
      since_event_id: 0,
      kind: kind || null,
      entity: entity || null,
      limit: 60,
    },
  });
  renderEvents((res.value ?? null) as EventPage);
}

async function selectCell(x: number, y: number): Promise<void> {
  const res = await query({ kind: "env_cell", x, y });
  renderEnvCell((res.value ?? null) as EnvCellDto);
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
    state.map?.clearEnv();
    const res = await query({ kind: "events", filter: { limit: 200 } });
    const page = (res.value ?? null) as EventPage;
    // 用事件列表前端聚合格标记（事件环只有最近 4096 条）。
    const counts = new Map<string, { cell: [number, number]; count: number; kinds: string[] }>();
    for (const e of page.events) {
      if (!e.cell) continue;
      const key = `${e.cell[0]},${e.cell[1]}`;
      const entry = counts.get(key) ?? { cell: e.cell, count: 0, kinds: [] };
      entry.count += 1;
      if (!entry.kinds.includes(e.kind)) entry.kinds.push(e.kind);
      counts.set(key, entry);
    }
    state.map?.setEventMarkers([...counts.values()]);
    return;
  }
  state.map?.setEventMarkers([]);
  const frame = await fetchLayer(id, evidence);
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
  $("ped-query").addEventListener("click", () => {
    if (state.selectedId) void loadPedigree(state.selectedId, true);
  });
  $("ped-more").addEventListener("click", () => {
    if (state.selectedId) void loadPedigree(state.selectedId, false);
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
  if (!state.selectedId) {
    const first = state.map?.firstOrganismId() ?? null;
    if (first !== null) {
      await selectIndividual(first.toString());
    }
  }
  for (const kind of ["global", "region", "habitat", "organism"] as const) {
    progress(`zoom-${kind}`);
    state.zoom = kind;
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
  state.activeLayer = "terrain";
  layerButtons.forEach((b) => b.classList.toggle("active", b.dataset.layer === "terrain"));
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
  logLine(`boot: launch_info ${JSON.stringify(launch)}`);
  const canvas = $("map-canvas") as HTMLCanvasElement;
  const map = new WorldMap({
    worldSizeSbl: launch.world_size_sbl,
    gridSize: launch.grid_size,
    onSelectSprite: (id) => {
      if (id === null) {
        renderIndividual(null);
        state.selectedId = null;
      } else {
        void selectIndividual(id.toString());
      }
    },
    onSelectCell: (x, y) => void selectCell(x, y),
    onCameraChange: (info) => {
      const hud = $("map-hud");
      const chapter = `视野 ${info.spanCells.toFixed(1)} 格 · 中心 ${info.centerCells[0].toFixed(1)}, ${info.centerCells[1].toFixed(1)}`;
      hud.textContent = `${chapter}\n1 格 = 10 SBL · 1280 × 1280 SBL${launch.snapshot_loaded ? `\n快照 ${launch.snapshot_loaded}` : ""}`;
    },
  });
  state.map = map;
  await map.init(canvas);
  logLine("boot: map initialised");

  bindControls();
  startFpsMeter();
  await pollOnce();
  logLine("boot: first poll done");
  await refreshCatalogue();
  await startLayerLoop(false);
  await refreshEvents();
  logLine("boot: panels initialised");
  startPolling(100);
  window.setInterval(() => void startLayerLoop(false), 1000);
  // 事件面板低频自动刷新（事件环有界，只展示最近窗口）。
  window.setInterval(() => void refreshEvents(), 5000);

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
