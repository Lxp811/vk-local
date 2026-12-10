import { test } from "node:test";
import assert from "node:assert/strict";
import { dayKey, assembleView, sortDueTitle } from "../ui/grouping.mjs";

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

test("pending 与镜像是两个 id 空间：同 id 数值互不相干，镜像任务不得被吞", () => {
  const now = new Date("2026-12-10T04:00:00Z");
  const mirror = [{ id: 5, title: "服务器任务#5", dueDate: null }];
  const pending = [{ id: 5, title: "本地队列第5行", createdAt: "2026-12-10T04:00:00Z" }];
  const v = assembleView(mirror, pending, now);
  assert.deepEqual(v.pending.map((t) => t.title), ["本地队列第5行"]);
  assert.deepEqual(v.none.map((t) => t.title), ["服务器任务#5"]); // 旧实现误去重吞掉
});

// ---------- M2 Task 6: 排序与已完成组 ----------

test("today_group_sorts_by_due_then_title", () => {
  const now = new Date("2026-12-10T04:00:00Z");
  const mirror = [
    { id: 2, title: "乙", dueDate: "2026-12-10T00:00:00+08:00" },
    { id: 1, title: "甲", dueDate: "2026-12-10T00:00:00+08:00" },
    { id: 3, title: "逾期件", dueDate: "2026-12-01T00:00:00+08:00" },
  ];
  const v = assembleView(mirror, [], now);
  // 同一时间组内 due 必同日历日 → 可观察的是 title 平决（zh 拼音序）
  assert.deepEqual(v.today.map((t) => t.id), [1, 2]);
  assert.deepEqual(v.overdue.map((t) => t.id), [3], "过期日正确落逾期组");
});

test("none_group_sorts_by_title", () => {
  const now = new Date("2026-12-10T04:00:00Z");
  // 拼音序：啊 a < 吧 ba < 擦 ca（zh locale 确定序）
  const mirror = [
    { id: 1, title: "擦", dueDate: null },
    { id: 2, title: "啊", dueDate: "0001-01-01T00:00:00Z" },
    { id: 3, title: "吧", dueDate: null },
  ];
  const v = assembleView(mirror, [], now);
  assert.deepEqual(v.none.map((t) => t.id), [2, 3, 1], "无日期组按 title（零日期同组）");
});

test("done_pending_tasks_form_done_group_after_pending", () => {
  const now = new Date("2026-12-10T04:00:00Z");
  const mirror = [
    { id: 5, title: "已完成件", dueDate: "2026-12-10T00:00:00+08:00", donePending: true },
    { id: 6, title: "正常件", dueDate: "2026-12-10T00:00:00+08:00" },
  ];
  const v = assembleView(mirror, [], now);
  assert.deepEqual(v.done.map((t) => t.id), [5], "donePending 独立成组");
  assert.deepEqual(v.today.map((t) => t.id), [6], "不重复出现在 due 组");
  assert.equal(v.done[0].donePending, true);
});

test("edited_tasks_stay_in_due_groups", () => {
  const now = new Date("2026-12-10T04:00:00Z");
  const mirror = [
    { id: 7, title: "改过标题的", dueDate: "2026-12-10T00:00:00+08:00", edited: true },
  ];
  const v = assembleView(mirror, [], now);
  assert.deepEqual(v.today.map((t) => t.id), [7], "edited 仍按 due 落组");
  assert.equal(v.today[0].edited, true, "标记透传");
});

test("pending_group_sorted_by_created_at", () => {
  const now = new Date("2026-12-10T04:00:00Z");
  const pending = [
    { id: "o2", title: "晚记的", createdAt: "2026-12-10T06:00:00Z" },
    { id: "o1", title: "早记的", createdAt: "2026-12-10T05:00:00Z" },
  ];
  const v = assembleView([], pending, now);
  assert.deepEqual(v.pending.map((t) => t.id), ["o1", "o2"]);
});

// ---------- deferred minors：项目视图列表排序，零日期占位沉底 ----------

test("sortDueTitle sinks zero-date placeholders to the end", () => {
  const tasks = [
    { id: 1, title: "有日期乙", dueDate: "2026-12-20T00:00:00+08:00" },
    { id: 2, title: "零日期", dueDate: "0001-01-01T00:00:00Z" },
    { id: 3, title: "有日期甲", dueDate: "2026-12-10T00:00:00+08:00" },
    { id: 4, title: "无日期", dueDate: null },
  ];
  const sorted = tasks.slice().sort(sortDueTitle);
  assert.deepEqual(
    sorted.map((t) => t.id),
    [3, 1, 2, 4],
    "due 升序在前；沉底组（零日期＋无日期）按 title 拼音序（零líng < 无wú）"
  );
});

