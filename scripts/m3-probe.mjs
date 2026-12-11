// M3 live 探针（风险门）：POST /tasks/{id} 挪任务语义、PUT /projects 建项目、毒行 404。
// token/baseUrl 读 %APPDATA%/com.vk.local/config.json（camelCase，容忍 BOM）。
// 测试任务/项目一律 vk-local 验收- 前缀，跑完即删（AGENTS.md 惯例）。
import fs from "node:fs";
import path from "node:path";

const cfgPath = path.join(process.env.APPDATA, "com.vk.local", "config.json");
const raw = fs.readFileSync(cfgPath, "utf8").replace(/^\u{FEFF}/u, "");
const cfg = JSON.parse(raw);
const base = (cfg.baseUrl || "http://100.82.46.2:3456").replace(/\/+$/, "");
const token = cfg.token;
if (!token) {
  console.error("FATAL: config.json 无 token");
  process.exit(1);
}
const H = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" };

async function call(method, p, body) {
  const ctrl = new AbortController();
  const t = setTimeout(() => ctrl.abort(), 15000);
  try {
    const r = await fetch(base + p, {
      method,
      headers: H,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: ctrl.signal,
    });
    const text = await r.text();
    let json = null;
    try { json = JSON.parse(text); } catch {}
    return { status: r.status, json, text };
  } finally {
    clearTimeout(t);
  }
}

const results = [];
const mark = (name, ok, detail) => {
  results.push({ name, ok, detail });
  console.log(`${ok ? "PASS" : "FAIL"}: ${name} — ${detail}`);
};

// 0. 预检
let pre;
try {
  pre = await call("GET", "/api/v1/projects");
} catch (e) {
  console.log("SKIP: NAS 不可达 —", e.message);
  process.exit(2);
}
if (pre.status !== 200) {
  console.log(`SKIP: 预检失败 GET /projects -> ${pre.status}`);
  process.exit(2);
}
console.log(`预检 OK：${pre.json.length} 个项目可见`);

let projA = null, projB = null, taskId = null;
try {
  // 探针 3：建项目（顶级 + 子项目）
  const a = await call("PUT", "/api/v1/projects", { title: "vk-local 验收-探针A" });
  projA = a.json;
  const aShape = `status=${a.status} id=${a.json?.id} parent=${JSON.stringify(a.json?.parent_project_id)}`;
  mark("探针3a 建顶级项目 2xx", (a.status >= 200 && a.status < 300) && a.json?.id > 0, aShape);

  const b = await call("PUT", "/api/v1/projects", {
    title: "vk-local 验收-探针B", parent_project_id: projA.id,
  });
  projB = b.json;
  const bShape = `status=${b.status} id=${b.json?.id} parent=${JSON.stringify(b.json?.parent_project_id)}`;
  mark(
    "探针3b 建子项目回显 parent_project_id",
    (b.status >= 200 && b.status < 300) && b.json?.id > 0 && b.json?.parent_project_id === projA.id,
    bShape,
  );

  // 建任务（在 A）
  const t = await call("PUT", `/api/v1/projects/${projA.id}/tasks`, { title: "vk-local 验收-挪任务探针" });
  taskId = t.json?.id;
  mark("前置 建任务 2xx", (t.status >= 200 && t.status < 300) && taskId > 0, `status=${t.status} id=${taskId}`);

  // 探针 1：POST 全四字段带 project_id → 挪任务
  const mv = await call("POST", `/api/v1/tasks/${taskId}`, {
    title: "vk-local 验收-挪任务探针", due_date: null, done: false, project_id: projB.id,
  });
  const mvEcho = mv.json?.project_id;
  let readBack = null;
  if (taskId) readBack = await call("GET", `/api/v1/tasks/${taskId}`);
  mark(
    "探针1 POST 挪任务生效",
    mvEcho === projB.id && readBack?.json?.project_id === projB.id,
    `status=${mv.status} 回显project_id=${mvEcho} GET回读=${readBack?.json?.project_id}（B=${projB.id}）`,
  );

  // 探针 2：省略 project_id → 不变
  const omit = await call("POST", `/api/v1/tasks/${taskId}`, { title: "vk-local 验收-挪任务探针" });
  const after = await call("GET", `/api/v1/tasks/${taskId}`);
  mark(
    "探针2 省略 project_id = 项目不变",
    after?.json?.project_id === projB.id,
    `status=${omit.status} GET回读project_id=${after?.json?.project_id}（B=${projB.id}）`,
  );

  // 探针 4：毒行——向不存在的项目建任务
  const poison = await call("PUT", "/api/v1/projects/999999999/tasks", { title: "poison" });
  mark("探针4 毒行状态码", poison.status === 404, `PUT /projects/999999999/tasks -> ${poison.status}`);
} finally {
  // 清理
  if (taskId) {
    const d = await call("DELETE", `/api/v1/tasks/${taskId}`);
    console.log(`清理: DELETE task ${taskId} -> ${d.status}`);
  }
  for (const [name, p] of [["B", projB], ["A", projA]]) {
    if (p?.id) {
      const d = await call("DELETE", `/api/v1/projects/${p.id}`);
      console.log(`清理: DELETE project ${p.id}(${name}) -> ${d.status}`);
    }
  }
  // 复查删净
  const list = await call("GET", "/api/v1/projects");
  const left = (list.json || []).filter((x) => String(x.title).startsWith("vk-local 验收-"));
  console.log(left.length === 0 ? "复查: 测试项目已删净" : `复查残留: ${JSON.stringify(left.map((x) => x.title))}`);
}

const failed = results.filter((r) => !r.ok);
console.log(`\n== 探针结果: ${results.length - failed.length}/${results.length} PASS ==`);
process.exit(failed.length ? 1 : 0);
