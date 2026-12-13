import { defineConfig } from "vite";
import { resolve } from "node:path";
import { readdirSync, statSync, mkdirSync, copyFileSync } from "node:fs";

// Публичные ассеты (SVG-постеры, логотип) лежат в frontend/assets и
// обращаются из кода относительными путями `assets/...`. Vite по
// умолчанию НЕ копирует произвольные папки в dist — копируем вручную,
// иначе в production-сборке Tauri не найдётся ни одного постера и даже
// заглушка «Нет обложки» (assets/poster-generic.svg) окажется битой.
function copyAssets() {
  const assetsDir = resolve(__dirname, "assets");
  const distAssets = resolve(__dirname, "dist", "assets");
  return {
    name: "copy-assets",
    closeBundle() {
      mkdirSync(distAssets, { recursive: true });
      for (const name of readdirSync(assetsDir)) {
        const from = resolve(assetsDir, name);
        if (statSync(from).isFile()) {
          copyFileSync(from, resolve(distAssets, name));
        }
      }
    },
  };
}

export default defineConfig({
  plugins: [copyAssets()],
});
