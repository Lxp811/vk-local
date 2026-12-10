// M1 查看分组（语义移植自 src/collect.js；collect 本体不动，remind 链共用）。
// 六组：pending（outbox 未投出，置顶）+ 逾期/今天/明天/以后/无日期。
// 时区唯一换算点：dayKey 按 Asia/Shanghai 折算日历日；零日期 0001-01-01 视为无日期。

const TZ = "Asia/Shanghai";
const fmt = new Intl.DateTimeFormat("en-CA", { timeZone: TZ });

export function dayKey(instant) {
  return fmt.format(new Date(instant));
}

function addDays(now, days) {
  return new Date(now.getTime() + days * 24 * 60 * 60 * 1000);
}

export function assembleView(mirrorTasks, pending, now) {
  const todayKey = dayKey(now);
  const tomorrowKey = dayKey(addDays(now, 1));
  const groups = { pending: [], overdue: [], today: [], tomorrow: [], later: [], none: [] };

  // pending 与镜像分属两个 id 空间（本地行号 / 服务器任务号），不做去重——
  // 旧实现的同 id 去重会吞掉数值撞车的真实镜像任务（审查 I3）
  for (const p of pending) groups.pending.push({ ...p, pending: true });

  for (const t of mirrorTasks) {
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
  return groups;
}
