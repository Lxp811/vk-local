// M2 查看窗：可编辑。invoke view_data / edit_task / discard_edits / refresh_mirror，listen mirror-updated。
// 分组与排序语义在 grouping.mjs（可 node 测试），这里只渲染与交互。
import { assembleView, dayKey, sortDueTitle } from "./grouping.mjs";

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

let renderDeferred = false;

function render() {
  if (!data) return;
  // I2：标题内联编辑进行中跳过整页重建（后台 mirror-updated/定时轮会销毁输入框，
  // 丢字或误提交）；编辑结束（保存/取消）恢复 DOM 后由 pull→render 补一次
  if (document.querySelector(".title-input")) {
    renderDeferred = true;
    return;
  }
  renderDeferred = false;
  const groups = assembleView(data.tasks, data.pending, new Date());
  const si = $("syncinfo");
  if (data.lastSyncError) {
    si.textContent = `推送未完成 · ${data.lastSyncError}`;
    si.className = "stale";
  } else if (data.lastSyncOk) {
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

// ---------- 任务条目（两视图共用） ----------

function renderTaskItem(t, showProject) {
  // outbox 待投行（M1 语义）：无编辑控件
  if (t.pending) {
    return `<div class="item pending-item">${esc(t.title)}<span class="meta">⏳ 待同步 · 记于 ${fmtTime(unixFromIso(t.createdAt))}</span></div>`;
  }
  const metaParts = [];
  if (showProject && t.projectTitle) metaParts.push(esc(t.projectTitle));
  const done = t.done || t.donePending;
  const doneChk = `<input type="checkbox" class="done-chk" data-id="${t.id}" ${done ? "checked" : ""} title="完成 / 取消完成">`;
  const due = t.dueDate ? fmtDue(t.dueDate) : "";
  const dueChip = `<a href="#" class="due-chip" data-id="${t.id}">${due ? "📅 " + due : "＋到期日"}</a>`;
  const badge = t.edited ? ` <span class="pending-badge">⏳</span>` : "";
  const discard = t.edited
    ? ` <a href="#" class="discard-link" data-id="${t.id}">放弃本地修改</a>`
    : "";
  const meta = `<span class="meta">${metaParts.join(" · ")}${metaParts.length ? " · " : ""}${dueChip}</span>`;
  return `<div class="item ${t.donePending ? "done-pending-item" : ""}">${doneChk}<span class="task-title" data-id="${t.id}" title="点击编辑标题">${esc(t.title)}</span>${meta}${badge}${discard}</div>`;
}

function unixFromIso(iso) {
  const d = new Date(iso);
  return isNaN(d) ? 0 : Math.floor(d.getTime() / 1000);
}

function renderTime(groups) {
  $("timeView").style.display = "block";
  $("projView").style.display = "none";
  const labels = {
    pending: "待同步",
    done: "已完成（待同步）",
    overdue: "逾期",
    today: "今天",
    tomorrow: "明天",
    later: "以后",
    none: "无日期",
  };
  let html = "";
  for (const key of ["pending", "done", "overdue", "today", "tomorrow", "later", "none"]) {
    const items = groups[key];
    if (!items.length) continue;
    html += `<div class="group ${key}"><h3>${labels[key]} ${items.length}</h3>`;
    for (const t of items) html += renderTaskItem(t, true);
    html += `</div>`;
  }
  $("timeView").innerHTML = html || `<div class="empty-hint">镜像为空，点「刷新」同步</div>`;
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
  const tasks = aggregateTasks(selectedProject).slice().sort(sortDueTitle);
  box.innerHTML =
    `<div class="group"><h3>${esc(proj?.title || "")} ${tasks.length}</h3>` +
    (tasks.length ? tasks.map((t) => renderTaskItem(t, false)).join("") : `<div class="empty-hint">无未完成任务</div>`) +
    `</div>`;
}

// ---------- 编辑交互 ----------

async function saveEdit(taskId, field, value) {
  try {
    await invoke("edit_task", { taskId, field, value });
  } catch (e) {
    alertEditError(e);
  }
  await pull(); // op 已入队 → view_data 立即反映 overlay（本地即时反馈）
}

function alertEditError(e) {
  // 校验失败回显给用户（如空白标题、非法日期）
  window.alert?.(String(e));
}

function startTitleEdit(span) {
  if (span.querySelector("input")) return;
  const id = Number(span.dataset.id);
  const old = span.textContent;
  const input = document.createElement("input");
  input.className = "title-input";
  input.value = old;
  span.textContent = "";
  span.appendChild(input);
  input.focus();
  input.select();
  let closed = false;
  const finish = () => {
    closed = true;
    span.textContent = old; // 先撤输入框（render 防打断的判据），再走保存/重渲染
  };
  const save = async () => {
    if (closed) return;
    finish();
    const v = input.value.trim();
    if (v && v !== old) await saveEdit(id, "title", v);
    else render();
  };
  const cancel = () => {
    if (closed) return;
    finish();
    render();
  };
  input.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229) return; // 中文输入法组字态 Enter＝上屏，不是保存
    if (e.key === "Enter") save();
    else if (e.key === "Escape") cancel();
  });
  input.addEventListener("blur", save);
}

function openDuePop(chip) {
  const id = Number(chip.dataset.id);
  const t = data.tasks.find((x) => x.id === id);
  const pop = $("duePop");
  const inp = $("dueInput");
  // 预填用上海日历日（dayKey），与 chip 显示一致（UTC 字符串切前 10 位会差一天）
  inp.value = t?.dueDate && !t.dueDate.startsWith("0001") ? dayKey(t.dueDate) : "";
  pop.dataset.taskId = String(id);
  pop.dataset.original = inp.value;
  const r = chip.getBoundingClientRect();
  pop.style.left = `${Math.min(r.left, window.innerWidth - 280)}px`;
  pop.style.top = `${Math.min(r.bottom + 6, window.innerHeight - 60)}px`;
  pop.hidden = false;
  inp.focus();
}

function hideDuePop() {
  $("duePop").hidden = true;
}

$("main").addEventListener("click", (e) => {
  if (e.target.closest(".done-chk")) return; // change 事件处理
  const chip = e.target.closest(".due-chip");
  if (chip) {
    e.preventDefault();
    openDuePop(chip);
    return;
  }
  const dis = e.target.closest(".discard-link");
  if (dis) {
    e.preventDefault();
    const id = Number(dis.dataset.id);
    invoke("discard_edits", { taskId: id }).then(() => pull());
    return;
  }
  const title = e.target.closest(".task-title");
  if (title) startTitleEdit(title);
});

$("main").addEventListener("change", async (e) => {
  if (e.target.classList.contains("done-chk")) {
    const id = Number(e.target.dataset.id);
    await saveEdit(id, "done", e.target.checked);
  }
});

// I3：日期段输入的中间态会触发 change（敲一个数字就存成 0002-…）——只认显式提交
async function commitDue() {
  const pop = $("duePop");
  const id = Number(pop.dataset.taskId);
  const v = $("dueInput").value; // YYYY-MM-DD 或空
  const orig = pop.dataset.original ?? "";
  hideDuePop();
  if (v === orig) return; // 未修改（含空＝无日期原样）
  await saveEdit(id, "due_date", v === "" ? null : v);
}
$("dueSave").addEventListener("click", commitDue);
$("dueInput").addEventListener("keydown", (e) => {
  if (e.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") commitDue();
});
$("dueClear").addEventListener("click", async () => {
  const id = Number($("duePop").dataset.taskId);
  const orig = $("duePop").dataset.original ?? "";
  hideDuePop();
  if (orig === "") return; // 本来就无日期，清除＝无操作
  await saveEdit(id, "due_date", null);
});
$("dueClose").addEventListener("click", hideDuePop);
document.addEventListener("mousedown", (e) => {
  if (!e.target.closest("#duePop") && !e.target.closest(".due-chip")) hideDuePop();
});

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
