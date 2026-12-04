import { test } from "node:test";
import assert from "node:assert/strict";
import { Outbox } from "../src/outbox.js";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

function tempDb() {
  const dir = mkdtempSync(join(tmpdir(), "vk-outbox-"));
  const path = join(dir, "outbox.db");
  return { path, cleanup: () => rmSync(dir, { recursive: true, force: true }) };
}

test("enqueue 后 queue 恰一条，字段正确", () => {
  const { path, cleanup } = tempDb();
  const ob = new Outbox(path);
  const r = ob.enqueue("周报");
  const q = ob.queue();
  assert.equal(q.length, 1);
  assert.equal(q[0].id, r.id);
  assert.equal(q[0].title, "周报");
  assert.equal(q[0].status, "pending");
  assert.match(q[0].created_at, /^\d{4}-\d{2}-\d{2}T/);
  ob.close();
  cleanup();
});

test("markSent 后 queue 空、counts.sent=1", () => {
  const { path, cleanup } = tempDb();
  const ob = new Outbox(path);
  const { id } = ob.enqueue("a");
  ob.markSent(id);
  assert.equal(ob.queue().length, 0);
  assert.deepEqual(ob.counts(), { queue: 0, sent: 1, failed: 0 });
  ob.close();
  cleanup();
});

test("markFailed 留痕 error，且仍在 queue 里（供重试）", () => {
  const { path, cleanup } = tempDb();
  const ob = new Outbox(path);
  const { id } = ob.enqueue("b");
  ob.markFailed(id, "网络炸了");
  const q = ob.queue();
  assert.equal(q.length, 1);
  assert.equal(q[0].status, "failed");
  assert.equal(q[0].error, "网络炸了");
  assert.deepEqual(ob.counts(), { queue: 1, sent: 0, failed: 1 });
  ob.close();
  cleanup();
});

test("重开库数据仍在（同步落盘）", () => {
  const { path, cleanup } = tempDb();
  const ob1 = new Outbox(path);
  ob1.enqueue("持久化");
  ob1.close();
  const ob2 = new Outbox(path);
  const q = ob2.queue();
  assert.equal(q.length, 1);
  assert.equal(q[0].title, "持久化");
  ob2.close();
  cleanup();
});
