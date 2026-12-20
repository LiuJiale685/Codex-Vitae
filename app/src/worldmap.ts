// 地图视图：PixiJS 实例化渲染 + 四级缩放 + 图层纹理。
//
// 只负责“把已经拿到的 DTO 画出来”，不做任何模拟计算；
// 坐标系固定为世界坐标（SBL）：1 环境格 = 10 SBL，世界 1280 × 1280 SBL。

import {
  Application,
  Container,
  Graphics,
  Sprite,
  Texture,
  CanvasSource,
  Text,
} from "pixi.js";

export interface SpriteDto {
  id: bigint;
  x: number;
  y: number;
  mode: number;
  mass: number;
  health: number;
  age: number;
}

export interface LayerFrame {
  id: string;
  full: boolean;
  width: number;
  height: number;
  min: number;
  max: number;
  dataVersion: bigint;
  values?: Uint16Array;
  changes?: Array<[number, number]>;
}

export interface WorldMapOptions {
  /** 边界（SBL）。 */
  worldSizeSbl: number;
  /** 环境网格边长（128）。 */
  gridSize: number;
  /** 缩放预设（来自 Stage 2 基线 `ui.zoom`）。 */
  zoomPresets?: {
    regionSpanSbl: number;
    habitatSpanSbl: number;
    organismPerceptionFactor: number;
  };
  onSelectSprite?: (id: bigint | null) => void;
  onSelectCell?: (x: number, y: number) => void;
  onCameraChange?: (info: { spanCells: number; centerCells: [number, number] }) => void;
  /** 用户手动缩放/拖拽后自动解除镜头跟随（附身仍在，只是不再强制居中）。 */
  onFollowLost?: () => void;
}

const TERRAIN_COLORS: Array<[number, number, number]> = [
  [18, 52, 77], // ocean
  [29, 90, 122], // lake
  [47, 127, 168], // river
  [107, 98, 68], // beach
  [63, 107, 58], // plains
  [78, 107, 69], // basin
  [90, 107, 63], // hills
  [111, 106, 90], // mountains
];

function ramp(t: number): [number, number, number] {
  // 蓝 → 青 → 黄 → 橙 的连续色带，用于环境场热力图。
  const stops: Array<[number, number, number]> = [
    [26, 42, 92],
    [32, 122, 150],
    [96, 186, 118],
    [224, 200, 96],
    [214, 112, 70],
  ];
  const clamped = Math.min(0.9999, Math.max(0, t));
  const idx = Math.floor(clamped * (stops.length - 1));
  const frac = clamped * (stops.length - 1) - idx;
  const a = stops[idx];
  const b = stops[idx + 1];
  return [
    Math.round(a[0] + (b[0] - a[0]) * frac),
    Math.round(a[1] + (b[1] - a[1]) * frac),
    Math.round(a[2] + (b[2] - a[2]) * frac),
  ];
}

export interface ContourSegmentDto {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  major: boolean;
}

export interface ObservationOverlay {
  x: number;
  y: number;
  perceptionSbl: number;
  target?: { x: number; y: number; within: boolean } | null;
  label: string;
}

export class WorldMap {
  private app = new Application();
  private worldContainer = new Container();
  private terrainSprite: Sprite | null = null;
  private envSprite: Sprite | null = null;
  private eventGraphics = new Graphics();
  private contourGraphics = new Graphics();
  private observationGraphics = new Graphics();
  private observationLabel = new Text({
    text: "",
    style: { fontFamily: "Segoe UI", fontSize: 12, fill: 0xffffff, stroke: { color: 0x000000, width: 2 } },
  });
  private organisms = new Container();
  private selection = new Graphics();
  private spritePool = new Map<bigint, Sprite>();
  private organismTexture: Texture | null = null;
  private sprites: SpriteDto[] = [];
  private followId: bigint | null = null;

  private worldSizeSbl: number;
  private gridSize: number;
  private spanSbl: number;
  private center = { x: 0, y: 0 };
  private dragging = false;
  private dragStart = { x: 0, y: 0 };
  private dragMoved = 0;
  private selectedId: bigint | null = null;
  private terrainCanvas: HTMLCanvasElement | null = null;
  private envCanvas: HTMLCanvasElement | null = null;
  private envId = "";
  private opts: WorldMapOptions;

  constructor(opts: WorldMapOptions) {
    this.opts = opts;
    this.worldSizeSbl = opts.worldSizeSbl;
    this.gridSize = opts.gridSize;
    this.spanSbl = opts.worldSizeSbl;
    this.center = { x: opts.worldSizeSbl / 2, y: opts.worldSizeSbl / 2 };
  }

  async init(canvas: HTMLCanvasElement): Promise<void> {
    await this.app.init({
      canvas,
      background: "#070b10",
      antialias: false,
      resolution: window.devicePixelRatio || 1,
      autoDensity: true,
      resizeTo: canvas.parentElement ?? undefined,
    });
    this.app.stage.addChild(this.worldContainer);
    this.worldContainer.addChild(this.eventGraphics);
    this.worldContainer.addChild(this.contourGraphics);
    this.worldContainer.addChild(this.organisms);
    this.worldContainer.addChild(this.selection);
    this.worldContainer.addChild(this.observationGraphics);
    this.observationLabel.anchor.set(0.5, 0);
    this.observationLabel.visible = false;
    this.worldContainer.addChild(this.observationLabel);
    this.drawSelection();
    this.attachInput(canvas);
    this.applyCamera();
    // Pixi 的 resizeTo 只调整 renderer；窗口变化后必须重新应用相机，
    // 否则全球视野会被裁切或 HUD 一直显示旧画布尺寸。
    window.addEventListener("resize", () => {
      window.requestAnimationFrame(() => this.applyCamera());
    });
  }

  get viewWidthCells(): number {
    return this.spanSbl / 10;
  }

  /** 证据脚本用：取当前帧里的第一个个体（没有则 null）。 */
  firstOrganismId(): bigint | null {
    return this.sprites.length > 0 ? this.sprites[0].id : null;
  }

  cameraInfo() {
    return {
      spanCells: this.viewWidthCells,
      centerCells: [this.center.x / 10, this.center.y / 10] as [number, number],
    };
  }

  private applyCamera(): void {
    const screenW = this.app.screen.width;
    const scale = screenW / this.spanSbl;
    this.worldContainer.scale.set(scale);
    this.worldContainer.x = screenW / 2 - this.center.x * scale;
    this.worldContainer.y = this.app.screen.height / 2 - this.center.y * scale;
    this.opts.onCameraChange?.(this.cameraInfo());
  }

  private attachInput(canvas: HTMLCanvasElement): void {
    canvas.addEventListener("wheel", (ev) => {
      ev.preventDefault();
      this.breakFollow();
      const rect = canvas.getBoundingClientRect();
      const px = ev.clientX - rect.left;
      const py = ev.clientY - rect.top;
      const before = this.screenToWorld(px, py);
      const factor = ev.deltaY > 0 ? 1.15 : 1 / 1.15;
      const next = Math.min(this.worldSizeSbl * 1.25, Math.max(60, this.spanSbl * factor));
      this.spanSbl = next;
      // 以鼠标位置为锚点缩放。
      const scale = this.app.screen.width / this.spanSbl;
      this.center.x = before.x - (px - this.app.screen.width / 2) / scale;
      this.center.y = before.y - (py - this.app.screen.height / 2) / scale;
      this.clampCenter();
      this.applyCamera();
    });

    canvas.addEventListener("pointerdown", (ev) => {
      this.breakFollow();
      this.dragging = true;
      this.dragMoved = 0;
      this.dragStart = { x: ev.clientX, y: ev.clientY };
      canvas.setPointerCapture(ev.pointerId);
    });

    canvas.addEventListener("pointermove", (ev) => {
      if (!this.dragging) {
        return;
      }
      const dx = ev.clientX - this.dragStart.x;
      const dy = ev.clientY - this.dragStart.y;
      this.dragMoved += Math.abs(dx) + Math.abs(dy);
      this.dragStart = { x: ev.clientX, y: ev.clientY };
      const scale = this.app.screen.width / this.spanSbl;
      this.center.x -= dx / scale;
      this.center.y -= dy / scale;
      this.clampCenter();
      this.applyCamera();
    });

    canvas.addEventListener("pointerup", (ev) => {
      this.dragging = false;
      if (this.dragMoved < 4) {
        const rect = canvas.getBoundingClientRect();
        this.handleClick(ev.clientX - rect.left, ev.clientY - rect.top);
      }
    });
  }

  private breakFollow(): void {
    if (this.followId !== null) {
      this.followId = null;
      this.opts.onFollowLost?.();
    }
  }

  private clampCenter(): void {
    const half = this.spanSbl / 2;
    this.center.x = Math.min(this.worldSizeSbl - half * 0.2, Math.max(half * 0.2, this.center.x));
    this.center.y = Math.min(this.worldSizeSbl - half * 0.2, Math.max(half * 0.2, this.center.y));
  }

  private screenToWorld(px: number, py: number): { x: number; y: number } {
    const scale = this.app.screen.width / this.spanSbl;
    return {
      x: (px - this.app.screen.width / 2) / scale + this.center.x,
      y: (py - this.app.screen.height / 2) / scale + this.center.y,
    };
  }

  private handleClick(px: number, py: number): void {
    const world = this.screenToWorld(px, py);
    // 屏幕 10px 内的最近个体优先。
    const scale = this.app.screen.width / this.spanSbl;
    const threshold = 10 / scale;
    let best: SpriteDto | null = null;
    let bestDist = Infinity;
    for (const s of this.sprites) {
      const d = Math.hypot(s.x - world.x, s.y - world.y);
      if (d < bestDist) {
        bestDist = d;
        best = s;
      }
    }
    if (best && bestDist <= threshold) {
      this.setSelection(best.id);
      this.opts.onSelectSprite?.(best.id);
      return;
    }
    const cellX = Math.floor(world.x / 10);
    const cellY = Math.floor(world.y / 10);
    if (cellX >= 0 && cellY >= 0 && cellX < this.gridSize && cellY < this.gridSize) {
      this.opts.onSelectCell?.(cellX, cellY);
    }
    this.setSelection(null);
    this.opts.onSelectSprite?.(null);
  }

  setSelection(id: bigint | null): void {
    this.selectedId = id;
    this.drawSelection();
  }

  private drawSelection(): void {
    this.selection.clear();
    if (this.selectedId === null) {
      return;
    }
    const s = this.sprites.find((sp) => sp.id === this.selectedId);
    if (!s) {
      return;
    }
    const scale = this.worldContainer.scale.x || 1;
    this.selection
      .circle(s.x, s.y, 9 / scale)
      .stroke({ width: 1.6 / scale, color: 0xffffff, alpha: 0.9 });
  }

  /** 四级缩放预设；视野宽度来自基线 `ui.zoom`，`organismPerceptionSbl` 由个体面板提供。 */
  zoomToPreset(kind: "global" | "region" | "habitat" | "organism", organismPerceptionSbl?: number): void {
    const presets = this.opts.zoomPresets;
    switch (kind) {
      case "global":
        this.spanSbl = this.worldSizeSbl;
        this.center = { x: this.worldSizeSbl / 2, y: this.worldSizeSbl / 2 };
        break;
      case "region":
        this.spanSbl = presets?.regionSpanSbl ?? 320;
        break;
      case "habitat":
        this.spanSbl = presets?.habitatSpanSbl ?? 120;
        break;
      case "organism": {
        const focus = this.sprites.find((s) => s.id === this.selectedId) ?? null;
        const factor = presets?.organismPerceptionFactor ?? 2;
        // 视野 = 系数 × 感知半径（VIEW-004）；40 SBL（4 格）是可读性下界，
        // 否则小感知个体的特写会缩到不足一格，截图与观察都失去上下文。
        this.spanSbl = Math.max(40, (organismPerceptionSbl ?? 5) * factor);
        if (focus) {
          this.center = { x: focus.x, y: focus.y };
        }
        break;
      }
    }
    this.clampCenter();
    this.applyCamera();
  }

  /** 附身镜头跟随；`id=null` 取消跟随。 */
  setFollow(id: bigint | null): void {
    this.followId = id;
    if (id !== null) {
      const s = this.sprites.find((sp) => sp.id === id);
      if (s) {
        this.focusOn(s.x, s.y);
      }
    }
  }

  /** 居中到世界坐标（SBL），保持当前视野宽度。 */
  focusOn(x: number, y: number): void {
    this.center = { x, y };
    this.clampCenter();
    this.applyCamera();
  }

  /** 感知圈 + 目标连线 + 意图/失败标签（VIEW-004，纯显示，不参与采样）。 */
  setObservation(overlay: ObservationOverlay | null): void {
    this.observationGraphics.clear();
    if (!overlay) {
      this.observationLabel.visible = false;
      return;
    }
    const scale = this.worldContainer.scale.x || 1;
    this.observationGraphics
      .circle(overlay.x, overlay.y, Math.max(0.1, overlay.perceptionSbl))
      .stroke({ width: 1.2 / scale, color: 0x8fd0ff, alpha: 0.75 });
    if (overlay.target) {
      this.observationGraphics
        .moveTo(overlay.x, overlay.y)
        .lineTo(overlay.target.x, overlay.target.y)
        .stroke({
          width: 1.2 / scale,
          color: overlay.target.within ? 0x9fe28f : 0xe0a458,
          alpha: 0.9,
        });
      this.observationGraphics
        .circle(overlay.target.x, overlay.target.y, 3 / scale)
        .fill({ color: overlay.target.within ? 0x9fe28f : 0xe0a458, alpha: 0.9 });
    }
    this.observationLabel.text = overlay.label;
    this.observationLabel.position.set(overlay.x + 10 / scale, overlay.y + 8 / scale);
    this.observationLabel.scale.set(1 / scale);
    this.observationLabel.visible = true;
  }

  clearObservation(): void {
    this.setObservation(null);
  }

  setSprites(sprites: SpriteDto[]): void {
    this.sprites = sprites;
    if (!this.organismTexture) {
      this.organismTexture = this.makeCircleTexture();
    }
    const tex = this.organismTexture;
    const scale = this.worldContainer.scale.x || 1;
    const seen = new Set<bigint>();
    for (const s of sprites) {
      seen.add(s.id);
      let sprite = this.spritePool.get(s.id);
      if (!sprite) {
        sprite = new Sprite(tex);
        sprite.anchor.set(0.5);
        this.organisms.addChild(sprite);
        this.spritePool.set(s.id, sprite);
      }
      sprite.visible = true;
      sprite.x = s.x;
      sprite.y = s.y;
      const base = 6 / scale;
      const size = base * (0.7 + Math.min(1.2, s.mass / 40));
      sprite.width = size;
      sprite.height = size;
      sprite.tint = s.mode === 0 ? 0x6fd08c : s.mode === 1 ? 0xe0a458 : 0x8f7fe0;
      sprite.alpha = Math.max(0.25, Math.min(1, s.health));
    }
    // 复用精灵而不是每帧销毁重建：高倍率下出生/死亡会让 ID 每帧大量变化，
    // 反复 create/destroy 会拖垮 WebGL 并让 WebView2 渲染进程崩溃。
    // 这里只隐藏未出现的精灵，并在池过大时裁剪最早一批隐藏项。
    for (const [id, sprite] of this.spritePool) {
      if (!seen.has(id)) {
        sprite.visible = false;
      }
    }
    if (this.spritePool.size > 20000) {
      let removed = 0;
      for (const [id, sprite] of this.spritePool) {
        if (removed >= 8000) {
          break;
        }
        if (!seen.has(id)) {
          sprite.destroy();
          this.spritePool.delete(id);
          removed += 1;
        }
      }
    }
    this.drawSelection();
    if (this.followId !== null) {
      const s = this.sprites.find((sp) => sp.id === this.followId);
      if (s) {
        this.center = { x: s.x, y: s.y };
        this.clampCenter();
        this.applyCamera();
      } else {
        // 被附身个体消失/死亡：解除跟随，但不改变附身证据（历史仍可查）。
        this.followId = null;
        this.opts.onFollowLost?.();
      }
    }
  }

  private makeCircleTexture(): Texture {
    const canvas = document.createElement("canvas");
    canvas.width = 16;
    canvas.height = 16;
    const ctx = canvas.getContext("2d")!;
    const g = ctx.createRadialGradient(8, 8, 1, 8, 8, 8);
    g.addColorStop(0, "rgba(255,255,255,1)");
    g.addColorStop(1, "rgba(255,255,255,0.15)");
    ctx.fillStyle = g;
    ctx.beginPath();
    ctx.arc(8, 8, 8, 0, Math.PI * 2);
    ctx.fill();
    const tex = Texture.from(canvas);
    tex.source.scaleMode = "linear";
    return tex;
  }

  setLayer(frame: LayerFrame): void {
    if (frame.id === "terrain") {
      this.setTerrain(frame);
    } else {
      this.setEnv(frame);
    }
  }

  private setTerrain(frame: LayerFrame): void {
    if (!frame.values) {
      return;
    }
    // 地形与其它图层互斥：切回地形时必须移除环境覆盖层，避免旧图层数据残留。
    this.clearEnv();
    const size = this.gridSize;
    if (!this.terrainCanvas) {
      this.terrainCanvas = document.createElement("canvas");
      this.terrainCanvas.width = size;
      this.terrainCanvas.height = size;
    }
    const ctx = this.terrainCanvas.getContext("2d")!;
    const img = ctx.createImageData(size, size);
    for (let i = 0; i < frame.values.length && i < size * size; i += 1) {
      const t = frame.values[i] / 65535;
      const code = Math.round(t * (frame.max - frame.min) + frame.min);
      const c = TERRAIN_COLORS[Math.min(TERRAIN_COLORS.length - 1, Math.max(0, code))];
      img.data[i * 4] = c[0];
      img.data[i * 4 + 1] = c[1];
      img.data[i * 4 + 2] = c[2];
      img.data[i * 4 + 3] = code === 0 ? 150 : 235;
    }
    ctx.putImageData(img, 0, 0);
    const texture = new Texture({ source: new CanvasSource({ resource: this.terrainCanvas }) });
    texture.source.scaleMode = "nearest";
    if (this.terrainSprite) {
      this.terrainSprite.texture.destroy(true);
      this.terrainSprite.destroy();
    }
    const sprite = new Sprite(texture);
    sprite.width = this.worldSizeSbl;
    sprite.height = this.worldSizeSbl;
    this.worldContainer.addChildAt(sprite, 0);
    this.terrainSprite = sprite;
  }

  private setEnv(frame: LayerFrame): void {
    if (!frame.values && !frame.changes) {
      return;
    }
    // 增量帧也必须带网格宽高；缺失说明协议异常，直接丢弃而不是按 128 猜。
    if (!frame.width || !frame.height) {
      console.warn("环境图层帧缺少宽高，已丢弃", frame.id);
      return;
    }
    const size = this.gridSize;
    if (!this.envCanvas) {
      this.envCanvas = document.createElement("canvas");
      this.envCanvas.width = size;
      this.envCanvas.height = size;
      const ctx = this.envCanvas.getContext("2d")!;
      ctx.clearRect(0, 0, size, size);
    }
    const ctx = this.envCanvas.getContext("2d")!;
    // 切换环境图层时清空共用画布：后端增量相对自己的缓存，不能叠到别的图层底图上。
    if (this.envId !== "" && this.envId !== frame.id) {
      ctx.clearRect(0, 0, size, size);
      if (this.envSprite) {
        this.envSprite.destroy({ texture: true });
        this.envSprite = null;
      }
    }
    const gridW = frame.width;
    const gridH = frame.height;
    const invert = this.invertFor(frame.id);
    const paint = (index: number, quantized: number) => {
      const x = index % gridW;
      const y = Math.floor(index / gridW);
      const v = quantized / 65535;
      const t = invert ? 1 - v : v;
      const c = ramp(t);
      ctx.fillStyle = `rgba(${c[0]},${c[1]},${c[2]},0.55)`;
      const sx = (x / gridW) * size;
      const sy = (y / gridH) * size;
      const sw = Math.max(1, size / gridW);
      const sh = Math.max(1, size / gridH);
      ctx.fillRect(sx, sy, sw, sh);
    };
    if (frame.values) {
      ctx.clearRect(0, 0, size, size);
      for (let i = 0; i < frame.values.length; i += 1) {
        paint(i, frame.values[i]);
      }
    } else if (frame.changes) {
      for (const [index, value] of frame.changes) {
        paint(index, value);
      }
    }
    if (this.envSprite && this.envId !== frame.id) {
      this.envSprite.texture.destroy(true);
      this.envSprite.destroy();
      this.envSprite = null;
    }
    if (!this.envSprite) {
      const texture = new Texture({ source: new CanvasSource({ resource: this.envCanvas }) });
      texture.source.scaleMode = "nearest";
      const sprite = new Sprite(texture);
      sprite.width = this.worldSizeSbl;
      sprite.height = this.worldSizeSbl;
      sprite.alpha = 0.85;
      this.worldContainer.addChildAt(sprite, this.terrainSprite ? 1 : 0);
      this.envSprite = sprite;
    } else {
      this.envSprite.texture.source.update();
    }
    this.envId = frame.id;
  }

  private invertFor(id: string): boolean {
    // 温度/土壤水分高值应是“暖/湿”，用正色带；碳库高值用暖色也符合直觉。
    return id === "soil_moisture";
  }

  clearEnv(): void {
    if (this.envCanvas) {
      const size = this.gridSize;
      this.envCanvas.getContext("2d")?.clearRect(0, 0, size, size);
    }
    if (this.envSprite) {
      this.envSprite.destroy({ texture: true });
      this.envSprite = null;
      this.envId = "";
    }
  }

  /** 绘制地形等高线（纯派生，不改变世界状态）。 */
  setContours(segments: ContourSegmentDto[], visible: boolean): void {
    this.contourGraphics.clear();
    if (!visible) return;
    const cellSize = this.worldSizeSbl / Math.max(1, this.gridSize);
    const scale = this.worldContainer.scale.x || 1;
    for (const s of segments) {
      this.contourGraphics
        .moveTo(s.x1 * cellSize, s.y1 * cellSize)
        .lineTo(s.x2 * cellSize, s.y2 * cellSize)
        .stroke({
          width: (s.major ? 1.6 : 0.7) / scale,
          color: s.major ? 0xf2e6c8 : 0xffffff,
          alpha: s.major ? 0.65 : 0.28,
        });
    }
  }

  setEventMarkers(markers: Array<{ cell: [number, number]; count: number; kinds: string[] }>): void {
    this.eventGraphics.clear();
    const scale = this.worldContainer.scale.x || 1;
    for (const m of markers) {
      const x = m.cell[0] * 10 + 5;
      const y = m.cell[1] * 10 + 5;
      const r = Math.max(3, Math.min(8, 2 + Math.log2(1 + m.count))) / scale;
      this.eventGraphics
        .circle(x, y, r)
        .fill({ color: 0xe0a458, alpha: 0.5 })
        .stroke({ width: 1 / scale, color: 0xffd9a0, alpha: 0.9 });
    }
  }
}
