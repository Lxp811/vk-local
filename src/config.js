import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";

const FILE = "config.json";

// 无 config.json → null（首运行状态，由壳层引导设置）
export function loadConfig(dir) {
  try {
    return JSON.parse(readFileSync(join(dir, FILE), "utf8"));
  } catch {
    return null;
  }
}

// 合并写：patch 只覆盖给出的键
export function saveConfig(dir, patch) {
  mkdirSync(dir, { recursive: true });
  const current = loadConfig(dir) || {};
  const merged = { ...current, ...patch };
  writeFileSync(join(dir, FILE), JSON.stringify(merged, null, 2));
  return merged;
}
