// 保序补投：queue 按 id 升序逐条投递；一条失败即停本轮（后面保持原状，下轮从头重试——
// 失败的排在前，顺序语义不破坏）。任何 api 错误都转成 failed 标记，不向外抛。

export async function flushOnce({ outbox, api, projectId }) {
  const queue = outbox.queue();
  if (queue.length === 0) return { flushed: 0, failed: 0, stopped: false };
  let flushed = 0;
  let failed = 0;
  for (const row of queue) {
    try {
      await api.createTask({ projectId, title: row.title });
      outbox.markSent(row.id);
      flushed++;
    } catch (err) {
      outbox.markFailed(row.id, err.message);
      failed++;
      return { flushed, failed, stopped: true };
    }
  }
  return { flushed, failed, stopped: false };
}
