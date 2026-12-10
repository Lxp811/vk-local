// M1 查看窗：只读。invoke view_data / refresh_mirror，listen mirror-updated。
// 分组语义在 grouping.mjs（可 node 测试），这里只渲染。
import { assembleView, dayKey } from "./grouping.mjs";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
let data = null;
let view = "time";
let selectedProject = null;
let syncing = false;

const esc = (s) =>
  String(s ?? "").replace(/[&<>"']/g, (c) =>
    ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]
  );

const fmtTime = (unixSec) => {
  if (!unixSec) return "";
  const d = new Date(Number(unixSec) * 1000);
  const p = (n) => String(n).padStart(2, "0");
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
};

const fmtDue = (due) => {
  if (!due) return "";
  const k = dayKey(due);
  return k < "1900-01-01" ? "" : k.slice(5); // MM-DD
};

function render() {
  if (!data) return;
  const groups = assembleView(data.tasks, data.pending, new Date());
  const si = $("syncinfo");
  if (data.lastSyncOk) {
    si.textContent = `镜像更新于 ${fmtTime(data.lastSyncAt)}`;
    si.className = "";
  } else {
    si.textContent = data.lastSyncAt
      ? `上次同步失败（${fmtTime(data.lastSyncAt)}）· 显示本地镜像`
      : "尚未同步 · 显示本地数据";
    si.className = "stale";
  }

  if (view === "time") renderTime(groups);
  else renderProject();

  $("refresh").disabled = syncing;
  $("refresh").textContent = syncing ? "同步中…" : "刷新";
}

function renderTime(groups) {
  $("timeView").style.display = "block";
  $("projView").style.display = "none";
  const labels = {
    pending: "待同步",
    overdue: "逾期",
    today: "今天",
    tomorrow: "明天",
    later: "以后",
    none: "无日期",
  };
  let html = "";
  for (const key of ["pending", "overdue", "today", "tomorrow", "later", "none"]) {
    const items = groups[key];
    if (!items.length) continue;
    html += `<div class="group ${key}"><h3>${labels[key]} ${items.length}</h3>`;
    for (const t of items) {
      const meta = t.pending
        ? `⏳ 待同步 · 记于 ${fmtTime(unixFromIso(t.createdAt))}`
        : `${esc(t.projectTitle || "")}${t.dueDate ? ` · ${fmtDue(t.dueDate)}` : ""}`;
      html += `<div class="item ${t.pending ? "pending-item" : ""}">${esc(t.title)}<span class="meta">${meta}</span></div>`;
    }
    html += `</div>`;
  }
  $("timeView").innerHTML = html || `<div class="empty-hint">镜像为空，点「刷新」同步</div>`;
}

function unixFromIso(iso) {
  const d = new Date(iso);
  return isNaN(d) ? 0 : Math.floor(d.getTime() / 1000);
}

// ---------- 按项目视图 ----------

function projectChildren(pid) {
  // Vikunja 顶级项目的 parent_project_id 是 0 而非 null（真实数据实证）——两者都视作根
  if (pid === null) {
    return data.projects.filter((p) => p.parentId === null || p.parentId === 0);
  }
  return data.projects.filter((p) => p.parentId === pid);
}

function aggregateTasks(pid) {
  // 聚合本节点 + 全部后代（builder 裁定：点父项目看整个研发盘）
  const ids = new Set([pid]);
  const walk = (parent) => {
    for (const c of projectChildren(parent)) {
      ids.add(c.id);
      walk(c.id);
    }
  };
  walk(pid);
  return data.tasks.filter((t) => ids.has(t.projectId));
}

function renderTree(pid, depth) {
  const nodes = projectChildren(pid).sort((a, b) => a.title.localeCompare(b.title, "zh"));
  let html = "";
  for (const p of nodes) {
    const count = aggregateTasks(p.id).length;
    const empty = count === 0 ? "empty" : "";
    const selected = selectedProject === p.id ? "selected" : "";
    html += `<div class="tree-node">`;
    html += `<span class="tree-label ${empty} ${selected}" data-id="${p.id}" style="padding-left:${10 + depth * 16}px">${esc(p.title)} <span class="count">${count}</span></span>`;
    html += renderTree(p.id, depth + 1);
    html += `</div>`;
  }
  return html;
}

function renderProject() {
  $("timeView").style.display = "none";
  $("projView").style.display = "flex";
  const roots = projectChildren(null);
  let html = "";
  if (!roots.length) html = `<div class="empty-hint">镜像中暂无项目</div>`;
  else html = renderTree(null, 0);
  $("projTree").innerHTML = html;
  $("projTree")
    .querySelectorAll(".tree-label")
    .forEach((el) => {
      el.addEventListener("click", () => {
        selectedProject = Number(el.dataset.id);
        renderProject();
      });
    });
  if (selectedProject == null && roots.length) selectedProject = roots[0].id;
  const box = $("projTasks");
  if (selectedProject == null) {
    box.innerHTML = "";
    return;
  }
  const proj = data.projects.find((p) => p.id === selectedProject);
  const tasks = aggregateTasks(selectedProject);
  box.innerHTML =
    `<div class="group"><h3>${esc(proj?.title || "")} ${tasks.length}</h3>` +
    (tasks.length
      ? tasks
          .map(
            (t) =>
              `<div class="item">${esc(t.title)}${t.dueDate ? `<span class="meta">${fmtDue(t.dueDate)}</span>` : ""}</div>`
          )
          .join("")
      : `<div class="empty-hint">无未完成任务</div>`) +
    `</div>`;
}

// ---------- 装配 ----------

async function pull() {
  data = await invoke("view_data");
  render();
}

$("v-time").addEventListener("click", () => {
  view = "time";
  $("v-time").classList.add("active");
  $("v-proj").classList.remove("active");
  render();
});
$("v-proj").addEventListener("click", () => {
  view = "project";
  $("v-proj").classList.add("active");
  $("v-time").classList.remove("active");
  render();
});
$("refresh").addEventListener("click", async () => {
  syncing = true;
  render();
  try {
    await invoke("refresh_mirror");
  } finally {
    // mirror-updated 事件会重置 syncing 并重渲染；同步失败时事件不来，
    // 兜底定时器重拉一次让 stale 状态（lastSyncOk=false）上屏（审查 I5）
    setTimeout(async () => {
      syncing = false;
      await pull();
    }, 4000);
  }
});

listen("mirror-updated", () => {
  syncing = false;
  pull();
});

pull();
