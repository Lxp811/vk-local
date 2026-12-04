#!/usr/bin/env node
// 批量向 Vikunja 项目建任务。用法：
//   $env:VIKUNJA_URL='...'; $env:VIKUNJA_API_TOKEN='...'
//   echo '["任务一","任务二"]' | node tools/add-tasks.mjs "个人研发/vk-local"
// 从 stdin 读 JSON 字符串数组；项目按标题全路径精确匹配（含斜杠的单项目也可）。

const raw = await new Promise((resolve) => {
  let data = '';
  process.stdin.on('data', (c) => (data += c));
  process.stdin.on('end', () => resolve(data));
});

let titles;
try {
  titles = JSON.parse(raw);
} catch {
  console.error('stdin 需要是 JSON 字符串数组，如 ["任务一","任务二"]');
  process.exit(2);
}

const baseUrl = process.env.VIKUNJA_URL?.replace(/\/+$/, '');
const token = process.env.VIKUNJA_API_TOKEN;
if (!baseUrl || !token) {
  console.error('需要 VIKUNJA_URL 和 VIKUNJA_API_TOKEN');
  process.exit(2);
}

const projectTitle = process.argv[2];
if (!projectTitle) {
  console.error('用法第二个参数是项目标题，如 "个人研发/vk-local"');
  process.exit(2);
}

const projects = await (await fetch(`${baseUrl}/api/v1/projects`, {
  headers: { Authorization: `Bearer ${token}` },
})).json();

// 全路径精确匹配优先（Inbox/Ideas 这类标题含斜杠的单项目），否则按 / 拆两级
let target = projects.find((p) => p.title === projectTitle);
if (!target && projectTitle.includes('/')) {
  const [parentTitle, childTitle] = projectTitle.split('/');
  // 顶层项目 parent_project_id 是 0（不是 null），用 falsy 判断两者都覆盖
  const parent = projects.find((p) => p.title === parentTitle && !p.parent_project_id);
  target = projects.find((p) => p.title === childTitle && p.parent_project_id === parent?.id);
}
if (!target) {
  console.error(`找不到项目：${projectTitle}`);
  process.exit(1);
}

let n = 0;
for (const title of titles) {
  const res = await fetch(`${baseUrl}/api/v1/projects/${target.id}/tasks`, {
    method: 'PUT',
    headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
    body: JSON.stringify({ title }),
  });
  if (!res.ok) {
    console.error(`失败: ${title} -> ${res.status}`);
    process.exit(1);
  }
  const task = await res.json();
  console.log(`ok #${task.id} ${title}`);
  n++;
}
console.log(`共 ${n} 条写入 ${target.title} (#${target.id})`);
