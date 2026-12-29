import { defineConfig, lazyPlugins } from "vite-plus";
import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import { tanstackRouter } from "@tanstack/router-plugin/vite";
import tailwindcss from "@tailwindcss/vite";
import { githubContributorsSnapshot } from "./scripts/github-contributors";
import { modernMonacoAssets } from "./scripts/modern-monaco-assets";
import { compatibilityPostcssPlugins, materialCompatibilityStyles } from "./scripts/webview-compat";
import { WEBVIEW_TARGET } from "./src/compat/contracts";

const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(async () => ({
  oxc: { target: WEBVIEW_TARGET },
  build: { target: WEBVIEW_TARGET, cssTarget: WEBVIEW_TARGET, cssMinify: "lightningcss" },
  resolve: {
    alias: [
      {
        // 演示模式：所有裸导入的 core（业务代码与官方插件）统一经 src/demo/shim.ts
        // 分发 mock；shim 内部用包内真实路径转发其余导出，避免 alias 自环。
        find: /^@tauri-apps\/api\/core$/,
        replacement: fileURLToPath(new URL("./src/demo/shim.ts", import.meta.url)),
      },
      {
        // 演示模式下 listen 无 IPC 可订阅，替身直接返回不落地的取消函数。
        find: /^@tauri-apps\/api\/event$/,
        replacement: fileURLToPath(new URL("./src/demo/event-shim.ts", import.meta.url)),
      },
    ],
  },
  optimizeDeps: {
    // 只扫描应用入口；默认递归扫描 HTML 会把 output/playwright 中的浏览器资源也算进去。
    entries: ["index.html"],
    exclude: ["material"],
    rolldownOptions: { transform: { target: WEBVIEW_TARGET } },
  },
  css: {
    transformer: "postcss",
    postcss: { plugins: compatibilityPostcssPlugins() },
    lightningcss: { targets: { chrome: 90 << 16 } },
  },
  plugins: lazyPlugins(() => [
    materialCompatibilityStyles(),
    tanstackRouter({ target: "react", autoCodeSplitting: true }),
    react(),
    tailwindcss(),
    ...modernMonacoAssets(),
    githubContributorsSnapshot(),
  ]),

  test: {
    // WorkBuddy 的桥测试使用 Node 内置 test runner（vp run workbuddy:test），
    // 不要让 Vitest 去收集它们；同时覆盖网费 WebView 注入脚本的离线测试。
    include: [
      "src/**/*.test.{js,jsx,ts,tsx}",
      "scripts/**/*.test.{js,mjs,ts}",
      "src-tauri/crates/szu-core/src/campus_payments/page.test.js",
    ],
    // jsdom 没有实现 form-associated custom element 那半套 ElementInternals，
    // material 的每个表单控件在挂载时都会调用 setFormValue，缺了会直接抛错。
    setupFiles: ["./src/test-setup-element-internals.ts"],
    // 0.4.0 的 ESM 产物内部使用无扩展名的相对导入，Node 直接解析会失败；
    // 交给 Vite 转译后按 bundler 规则解析（仅测试期间需要）。
    server: {
      deps: {
        inline: ["@material/material-color-utilities"],
      },
    },
    // 整套测试几乎都是 jsdom + 自定义元素。并行度拉满时 CPU 争用会让
    // 元素内部的事件派发与 React 的批次更新错位，出现「点了没反应」的偶发
    // 失败（换成 6 个 worker 后连续多轮全绿，总耗时只多约 1 秒）。
    maxWorkers: 6,
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 原生项目与浏览器验收产物不参与前端文件监听。
      ignored: ["**/src-tauri/**", "**/output/playwright/**"],
    },
  },
}));
