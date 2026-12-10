import { test } from "node:test";
import assert from "node:assert/strict";
import { dayKey, assembleView } from "../ui/grouping.mjs";

// 语义平移自 test/collect.test.mjs + M1 六组扩展

test("dayKey 按 Asia/Shanghai 折算日历日", () => {
  // UTC 2026-12-10 17:00 = 上海 12-11 01:00 —— 跨零点归第二天
  assert.equal(dayKey("2026-12-10T17:00:00Z"), "2026-12-11");
  assert.equal(dayKey("2026-12-10T04:00:00Z"), "2026-12-10");
});

test("六组：逾期/今天/明天/以后/无日期 各落各组", () => {
  const now = new Date("2026-12-10T04:00:00Z"); // 上海 12-10 12:00
  const mirror = [
    { id: 1, title: "逾期件", dueDate: "2026-12-08T00:00:00+08:00" },
    { id: 2, title: "今天件", dueDate: "2026-12-10T00:00:00+08:00" },
    { id: 3, title: "明天件", dueDate: "2026-12-11T00:00:00+08:00" },
    { id: 4, title: "以后件", dueDate: "2026-12-20T00:00:00+08:00" },
    { id: 5, title: "无日期件", dueDate: null },
  ];
  const v = assembleView(mirror, [], now);
  assert.deepEqual(
    v.overdue.map((t) => t.id),
    [1]
  );
  assert.deepEqual(
    v.today.map((t) => t.id),
    [2]
  );
  assert.deepEqual(
    v.tomorrow.map((t) => t.id),
    [3]
  );
  assert.deepEqual(
    v.later.map((t) => t.id),
    [4]
  );
  assert.deepEqual(
    v.none.map((t) => t.id),
    [5]
  );
});

test("零日期占位 0001-01-01 → 无日期组，绝不进逾期", () => {
  const now = new Date("2026-12-10T04:00:00Z");
  const v = assembleView(
    [{ id: 9, title: "零日期", dueDate: "0001-01-01T00:00:00Z" }],
    [],
    now
  );
  assert.deepEqual(
    v.none.map((t) => t.id),
    [9]
  );
  assert.equal(v.overdue.length, 0);
});

test("pending 置顶成组，每条带 pending 标记", () => {
  const now = new Date("2026-12-10T04:00:00Z");
  const pending = [
    { id: "o1", title: "刚记的", createdAt: "2026-12-10T04:00:00Z" },
  ];
  const v = assembleView([], pending, now);
  assert.deepEqual(
    v.pending.map((t) => t.id),
    ["o1"]
  );
  assert.equal(v.pending[0].pending, true);
});

test("pending 与镜像同名任务过渡期不双显示（以 pending 为准）", () => {
  // 镜像里已有同 id 记录、outbox 也还留着（同步时序窗口）——pending 组胜出
  const now = new Date("2026-12-10T04:00:00Z");
  const mirror = [{ id: "o1", title: "刚记的", dueDate: null }];
  const pending = [{ id: "o1", title: "刚记的", createdAt: "2026-12-10T04:00:00Z" }];
  const v = assembleView(mirror, pending, now);
  assert.deepEqual(
    v.pending.map((t) => t.id),
    ["o1"]
  );
  assert.equal(v.none.length, 0);
});
