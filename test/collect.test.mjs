import { test } from "node:test";
import assert from "node:assert/strict";
import { dayKey, groupTasks, formatReminders } from "../src/collect.js";

const mk = (id, title, due_date, done = false) => ({ id, title, due_date, done });

test("dayKey: UTC 时刻按 Asia/Shanghai 折算日历日", () => {
  assert.equal(dayKey("2026-12-03T20:00:00Z"), "2026-12-04"); // 上海已是 04 日凌晨 4 点
  assert.equal(dayKey("2026-12-03T10:00:00Z"), "2026-12-03");
});

test("groupTasks: due 晚上 8 点 UTC 的任务，上海中午看是明天", () => {
  const tasks = [mk(1, "周报", "2026-12-03T20:00:00Z")];
  const now = new Date("2026-12-03T12:00:00+08:00");
  const g = groupTasks(tasks, now);
  assert.equal(g.overdue.length, 0);
  assert.equal(g.today.length, 0);
  assert.equal(g.tomorrow.length, 1);
});

test("groupTasks: 同一任务次日看是逾期 1 天", () => {
  const tasks = [mk(1, "周报", "2026-12-02T20:00:00Z")]; // 上海 12-03 04:00
  const now = new Date("2026-12-04T12:00:00+08:00");
  const g = groupTasks(tasks, now);
  assert.equal(g.overdue.length, 1);
  assert.equal(g.today.length, 0);
});

test("groupTasks: 无到期日/已完成/零日期占位都被排除", () => {
  const tasks = [
    mk(1, "没日期", null),
    mk(2, "已完成", "2026-12-03T10:00:00Z", true),
    mk(3, "正常", "2026-12-03T01:00:00Z"),
    mk(11, "零日期占位", "0001-01-01T00:00:00Z"),
  ];
  const now = new Date("2026-12-03T12:00:00+08:00");
  const g = groupTasks(tasks, now);
  assert.deepEqual(
    [...g.overdue, ...g.today, ...g.tomorrow].map((t) => t.id),
    [3]
  );
});

test("formatReminders: 全空返回 null", () => {
  const now = new Date("2026-12-03T12:00:00+08:00");
  assert.equal(formatReminders({ overdue: [], today: [], tomorrow: [] }, now), null);
});

test("formatReminders: 含 #id、分组标题、逾期天数", () => {
  const now = new Date("2026-12-04T08:30:00+08:00");
  const groups = {
    overdue: [mk(1, "欠的周报", "2026-12-02T10:00:00Z")],
    today: [mk(2, "今天交", "2026-12-03T20:00:00Z")],
    tomorrow: [mk(3, "明天见", "2026-12-04T20:00:00Z")],
  };
  const text = formatReminders(groups, now);
  assert.match(text, /#1/);
  assert.match(text, /#2/);
  assert.match(text, /#3/);
  assert.match(text, /逾期/);
  assert.match(text, /今天/);
  assert.match(text, /明天/);
  assert.match(text, /逾期 2 天|逾期 1 天/); // 02 日 18 点上海 → 03 日；04 日看是 1 天
});
