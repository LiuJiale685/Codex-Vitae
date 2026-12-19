import { defineConfig } from "vite";

// 前端构建产物固定输出到仓库根 `dist/`，Tauri 的 frontendDist 指向它。
export default defineConfig({
  build: {
    outDir: "../dist",
    emptyOutDir: true,
    target: "chrome110",
  },
  server: {
    port: 5183,
    strictPort: true,
  },
});
