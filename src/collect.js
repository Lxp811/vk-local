// 提醒内容的分组与文案。时区唯一换算点：dayKey 按 Asia/Shanghai 折算日历日。
// 逾期/今天/明天的判定全部比较日历日，不比较时刻。
// 注意：Vikunja API 对「无到期日」的任务返回占位日期 0001-01-01T00:00:00Z，
// 必须视为无到期日排除，否则会出现「逾期 9000+ 天」的假提醒（实战踩过）。

const TZ = 'Asia/Shanghai';
// en-CA 的 locale 默认格式即 YYYY-MM-DD
const fmt = new Intl.DateTimeFormat('en-CA', { timeZone: TZ });

export function dayKey(instant) {
  return fmt.format(new Date(instant));
}

function addDays(now, days) {
  return new Date(now.getTime() + days * 24 * 60 * 60 * 1000);
}

export function groupTasks(tasks, now) {
  const todayKey = dayKey(now);
  const tomorrowKey = dayKey(addDays(now, 1));
  const groups = { overdue: [], today: [], tomorrow: [] };
  for (const t of tasks) {
    if (!t.due_date || t.done) continue;
    if (dayKey(t.due_date) < '1900-01-01') continue; // 零日期占位（0001-01-01）
    const key = dayKey(t.due_date);
    if (key < todayKey) groups.overdue.push(t);
    else if (key === todayKey) groups.today.push(t);
    else if (key === tomorrowKey) groups.tomorrow.push(t);
  }
  return groups;
}

function overdueDays(dueInstant, now) {
  const days = Math.round((dayKey(dueInstant) === dayKey(now) ? 0 : new Date(dayKey(dueInstant)) - new Date(dayKey(now))) / 86400000);
  return Math.abs(days);
}

export function formatReminders(groups, now) {
  const total = groups.overdue.length + groups.today.length + groups.tomorrow.length;
  if (total === 0) return null;
  const stamp = new Intl.DateTimeFormat('zh-CN', {
    timeZone: TZ,
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  })
    .format(now)
    .replace(/\//g, '-');
  const lines = [`📋 任务提醒 ${stamp}`];
  if (groups.overdue.length) {
    lines.push(`⚠ 逾期 ${groups.overdue.length}`);
    for (const t of groups.overdue) {
      const days = overdueDays(t.due_date, now);
      lines.push(`#${t.id} ${t.title}（逾期 ${days} 天）`);
    }
  }
  if (groups.today.length) {
    lines.push(`今天 ${groups.today.length}`);
    for (const t of groups.today) lines.push(`#${t.id} ${t.title}`);
  }
  if (groups.tomorrow.length) {
    lines.push(`明天 ${groups.tomorrow.length}`);
    for (const t of groups.tomorrow) lines.push(`#${t.id} ${t.title}`);
  }
  return lines.join('\n');
}
