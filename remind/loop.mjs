// 秘书定时提醒。调度：REMIND_TIMES（默认 08:30,20:30，容器 TZ=Asia/Shanghai），
// 到点 → 拉 Vikunja 到期任务 → 分组文案 → QQ 单聊推送。任何错误记日志继续跑，永不退出。
//   node remind/loop.mjs          常驻
//   node remind/loop.mjs --once   跑一次即退（验收用）
// 环境变量：REMIND_TIMES、VIKUNJA_URL、VIKUNJA_API_TOKEN、QQBOT_APPID、QQBOT_SECRET、QQBOT_OPENID

import { createApi } from '../src/api.js';
import { groupTasks, formatReminders } from '../src/collect.js';
import { makeSender } from './qq-send.mjs';

const toMin = (t) => {
  const [h, m] = t.split(':').map(Number);
  return h * 60 + m;
};

export function nextRun(times, now) {
  const sorted = [...times].sort((a, b) => toMin(a) - toMin(b));
  const cur = now.getHours() * 60 + now.getMinutes();
  for (const t of sorted) {
    if (toMin(t) > cur) {
      const [h, m] = t.split(':').map(Number);
      const d = new Date(now);
      d.setHours(h, m, 0, 0);
      return d;
    }
  }
  const d = new Date(now);
  d.setDate(d.getDate() + 1);
  const [h, m] = sorted[0].split(':').map(Number);
  d.setHours(h, m, 0, 0);
  return d;
}

export async function runOnce({ api, send, openid, now }) {
  try {
    const groups = groupTasks(await api.listOpenDueTasks(now), now);
    const text = formatReminders(groups, now);
    if (!text) return 'skipped';
    const result = await send({ openid, text });
    if (!result?.ok) {
      console.error(`[remind] 发送失败: ${result?.error || '未知错误'}`);
      return 'error';
    }
    return 'sent';
  } catch (err) {
    console.error(`[remind] 本轮失败: ${err.message}`);
    return 'error';
  }
}

async function main(env, { once = false } = {}) {
  const times = (env.REMIND_TIMES || '08:30,20:30').split(',').map((t) => t.trim());
  const openid = env.QQBOT_OPENID;
  const api = createApi({ baseUrl: env.VIKUNJA_URL, token: env.VIKUNJA_API_TOKEN });
  const send = makeSender({ appid: env.QQBOT_APPID, secret: env.QQBOT_SECRET });

  const cycle = async () => {
    const now = new Date();
    const result = await runOnce({ api, send, openid, now });
    console.log(`[remind] ${now.toISOString()} -> ${result}`);
  };

  if (once) {
    await cycle();
    return 0;
  }
  console.log(`[remind] 常驻启动，提醒时刻 ${times.join('/')}（时区随容器，应 Asia/Shanghai）`);
  while (true) {
    const target = nextRun(times, new Date());
    const waitMs = target.getTime() - Date.now();
    console.log(`[remind] 下一次 ${target.toISOString()}（${Math.round(waitMs / 1000)}s 后）`);
    await new Promise((r) => setTimeout(r, Math.max(waitMs, 1000) + 1000)); // 过整点 1s 再对表
    await cycle();
  }
}

const isMain = process.argv[1] && import.meta.url.endsWith(process.argv[1].replaceAll('\\', '/').split('/').pop());
if (isMain) {
  const once = process.argv.includes('--once');
  const code = await main(process.env, { once });
  if (once) process.exit(code);
}
