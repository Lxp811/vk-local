// M1 查看分组（语义移植自 src/collect.js；collect 本体不动，remind 链共用）。
// M2：新增「已完成（待同步）」组（donePending 标记独立成组）；组内排序
// （dated 组按 due 升序、同日按 title；none 按 title；pending 按 createdAt）。
// 时区唯一换算点：dayKey 按 Asia/Shanghai 折算日历日；零日期 0001-01-01 视为无日期。

const TZ = "Asia/Shanghai";
const fmt = new Intl.DateTimeFormat("en-CA", { timeZone: TZ });

export function dayKey(instant) {
  return fmt.format(new Date(instant));
}

function addDays(now, days) {
  return new Date(now.getTime() + days * 24 * 60 * 60 * 1000);
}

const byDueThenTitle = (a, b) => {
  // 零日期占位与无日期同沉底（deferred minor：服务器对无日期任务实际返回 0001-01-01 字符串）
  const sink = (d) => (!d || d.startsWith("0001-01-01") ? "9999" : dayKey(d));
  const ka = sink(a.dueDate);
  const kb = sink(b.dueDate);
  if (ka !== kb) return ka < kb ? -1 : 1;
  return String(a.title).localeCompare(String(b.title), "zh");
};

const byTitle = (a, b) => String(a.title).localeCompare(String(b.title), "zh");

// 项目视图列表排序复用（due 升序、同日按 title；无日期沉底）
export const sortDueTitle = byDueThenTitle;

const byCreatedAt = (a, b) => {
  const ta = Date.parse(a.createdAt) || 0;
  const tb = Date.parse(b.createdAt) || 0;
  return ta - tb;
};

export function assembleView(mirrorTasks, pending, now) {
  const todayKey = dayKey(now);
  const tomorrowKey = dayKey(addDays(now, 1));
  const groups = { pending: [], done: [], overdue: [], today: [], tomorrow: [], later: [], none: [] };

  // pending 与镜像分属两个 id 空间（本地行号 / 服务器任务号），不做去重——
  // 旧实现的同 id 去重会吞掉数值撞车的真实镜像任务（审查 I3）
  for (const p of pending) groups.pending.push({ ...p, pending: true });
  groups.pending.sort(byCreatedAt);

  for (const t of mirrorTasks) {
    if (t.donePending) {
      groups.done.push(t); // 本地已完成待推送：独立组，不按 due 落组
      continue;
    }
    if (!t.dueDate) {
      groups.none.push(t);
      continue;
    }
    const key = dayKey(t.dueDate);
    if (key < "1900-01-01") {
      groups.none.push(t); // 零日期占位（0001-01-01），绝不进逾期
      continue;
    }
    if (key < todayKey) groups.overdue.push(t);
    else if (key === todayKey) groups.today.push(t);
    else if (key === tomorrowKey) groups.tomorrow.push(t);
    else groups.later.push(t);
  }
  for (const k of ["done", "overdue", "today", "tomorrow", "later"]) groups[k].sort(byDueThenTitle);
  groups.none.sort(byTitle);
  return groups;
}
