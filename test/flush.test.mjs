import { test } from "node:test";
import assert from "node:assert/strict";
import { flushOnce } from "../src/flush.js";
import { Outbox } from "../src/outbox.js";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

function tempOutbox() {
  const dir = mkdtempSync(join(tmpdir(), "vk-flush-"));
  const ob = new Outbox(join(dir, "o.db"));
  return { ob, cleanup: () => { ob.close(); rmSync(dir, { recursive: true, force: true }); } };
}

test("空 queue → {flushed:0, failed:0, stopped:false}，api 不被调用", async () => {
  const { ob, cleanup } = tempOutbox();
  const api = { createTask: async () => { throw new Error("不应被调用"); } };
  const r = await flushOnce({ outbox: ob, api, projectId: 3 });
  assert.deepEqual(r, { flushed: 0, failed: 0, stopped: false });
  cleanup();
});

test("两条全成功 → 各 markSent、flushed=2、保序", async () => {
  const { ob, cleanup } = tempOutbox();
  ob.enqueue("a"); ob.enqueue("b");
  const created = [];
  const api = { createTask: async ({ title }) => { created.push(title); return { id: created.length }; } };
  const r = await flushOnce({ outbox: ob, api, projectId: 3 });
  assert.equal(r.flushed, 2);
  assert.deepEqual(created, ["a", "b"]);
  assert.deepEqual(ob.counts(), { queue: 0, sent: 2, failed: 0 });
  cleanup();
});

test("首条失败 → 该条 failed、第二条保持原状、stopped=true", async () => {
  const { ob, cleanup } = tempOutbox();
  ob.enqueue("会炸的"); ob.enqueue("后面的");
  let n = 0;
  const api = { createTask: async ({ title }) => { n++; if (n === 1) throw new Error("boom"); return { id: n }; } };
  const r = await flushOnce({ outbox: ob, api, projectId: 3 });
  assert.equal(r.flushed, 0);
  assert.equal(r.failed, 1);
  assert.equal(r.stopped, true);
  const q = ob.queue();
  assert.equal(q.length, 2);
  assert.equal(q[0].status, "failed");
  assert.match(q[0].error, /boom/);
  assert.equal(q[1].status, "pending");
  cleanup();
});

test("401 → failed.error 为约定文案，不向外抛", async () => {
  const { ob, cleanup } = tempOutbox();
  ob.enqueue("x");
  const api = { createTask: async () => { const e = new Error("Vikunja 认证失败：检查 VIKUNJA_API_TOKEN"); e.status = 401; throw e; } };
  const r = await flushOnce({ outbox: ob, api, projectId: 3 });
  assert.equal(r.failed, 1);
  const q = ob.queue();
  assert.match(q[0].error, /VIKUNJA_API_TOKEN/);
  cleanup();
});
