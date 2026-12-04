import { test } from "node:test";
import assert from "node:assert/strict";
import { loadConfig, saveConfig } from "../src/config.js";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

function tempDir() {
  const dir = mkdtempSync(join(tmpdir(), "vk-cfg-"));
  return { dir, cleanup: () => rmSync(dir, { recursive: true, force: true }) };
}

test("缺 config.json → loadConfig 返回 null", () => {
  const { dir, cleanup } = tempDir();
  assert.equal(loadConfig(dir), null);
  cleanup();
});

test("saveConfig 写入目录与文件，loadConfig 读回等值", () => {
  const { dir, cleanup } = tempDir();
  saveConfig(dir, { baseUrl: "http://x", token: "tk_1" });
  assert.equal(loadConfig(dir).baseUrl, "http://x");
  assert.equal(loadConfig(dir).token, "tk_1");
  cleanup();
});

test("patch 合并：只改 token 不丢 baseUrl", () => {
  const { dir, cleanup } = tempDir();
  saveConfig(dir, { baseUrl: "http://x", token: "tk_1" });
  saveConfig(dir, { token: "tk_2" });
  const cfg = loadConfig(dir);
  assert.equal(cfg.baseUrl, "http://x");
  assert.equal(cfg.token, "tk_2");
  cleanup();
});
