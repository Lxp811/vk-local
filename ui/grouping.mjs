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

  // 同步窗口期内镜像可能已有同 id 记录——pending 胜出，不双显示
  const pendingIds = new Set(pending.map((p) => String(p.id)));
  for (const p of pending) groups.pending.push({ ...p, pending: true });

  for (const t of mirrorTasks) {
    if (pendingIds.has(String(t.id))) continue;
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
