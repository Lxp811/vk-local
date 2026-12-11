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
    si.textContent = `同步异常 · ${data.lastSyncError}`;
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
  // outbox 待投行（M1 语义）：无编辑控件；M3 显示目标项目名（Task 6 带出）
  if (t.pending) {
    const where = t.projectTitle ? ` → ${esc(t.projectTitle)}` : "";
    return `<div class="item pending-item">${esc(t.title)}<span class="meta">⏳ 待同步${where} · 记于 ${fmtTime(unixFromIso(t.createdAt))}</span></div>`;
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
  // M3：非 pending 行可拖拽换项目（data-project 供 drop 时判「拖回原项目」no-op）
  return `<div class="item ${t.donePending ? "done-pending-item" : ""}" draggable="true" data-id="${t.id}" data-project="${t.projectId}">${doneChk}<span class="task-title" data-id="${t.id}" title="点击编辑标题">${esc(t.title)}</span>${meta}${badge}${discard}</div>`;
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
  // Vikunja 顶级项目的 parent_project_id 是 0 而非 null（真实数据实证）——两者都视作根。
  // M3：虚拟项目（id<=0，如 -2 My Open Tasks）不是真实容器，树上一并清掉（Review Focus 2）
  if (pid === null) {
    return data.projects.filter(
      (p) => p.id > 0 && (p.parentId === null || p.parentId === 0)
    );
  }
  return data.projects.filter((p) => p.id > 0 && p.parentId === pid);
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

// ---------- 新建项目（M3） ----------

async function openProjPop() {
  const pop = $("projPop");
  $("projName").value = "";
  $("projErr").textContent = "";
  // 父项目候选：首项「顶级」value 0，其余按树缩进；默认当前选中项目
  try {
    const d = await invoke("capture_projects");
    const opts = [`<option value="0">顶级</option>`];
    const byParent = new Map();
    for (const p of d.projects) {
      const key = p.parentId && p.parentId > 0 ? p.parentId : 0;
      if (!byParent.has(key)) byParent.set(key, []);
      byParent.get(key).push(p);
    }
    const walk = (pid, depth) => {
      const children = (byParent.get(pid) || []).sort((a, b) => a.title.localeCompare(b.title, "zh"));
      for (const c of children) {
        opts.push(`<option value="${c.id}">${"　".repeat(depth)}${esc(c.title)}</option>`);
        walk(c.id, depth + 1);
      }
    };
    walk(0, 1);
    $("projParent").innerHTML = opts.join("");
  } catch (e) {
    $("projParent").innerHTML = `<option value="0">顶级</option>`;
  }
  const sel = $("projParent");
  sel.value = selectedProject != null && sel.querySelector(`option[value="${selectedProject}"]`)
    ? String(selectedProject)
    : "0";
  pop.hidden = false;
  $("projName").focus();
}

let projSaving = false;
async function saveNewProject() {
  if (projSaving) return; // I1（final review）：中继延迟下双击/连按 Enter 会建出重复项目
  const name = $("projName").value.trim();
  if (!name) {
    $("projErr").textContent = "项目名称不能为空";
    return;
  }
  const pv = $("projParent").value;
  const parentId = pv === "0" ? null : Number(pv);
  projSaving = true;
  $("projSave").disabled = true;
  $("projSave").textContent = "创建中…";
  try {
    await invoke("create_project", { title: name, parentId });
    $("projPop").hidden = true;
    // 树刷新由 mirror-updated → pull → render 完成（服务器态拉回后才出现，绝不本地造假节点）
  } catch (e) {
    $("projErr").textContent = String(e); // 离线=连接失败文案，弹层内如实显示
  } finally {
    projSaving = false;
    $("projSave").disabled = false;
    $("projSave").textContent = "保存";
  }
}

$("newProj").addEventListener("click", openProjPop);
$("projSave").addEventListener("click", saveNewProject);
$("projCancel").addEventListener("click", () => { $("projPop").hidden = true; });
$("projName").addEventListener("keydown", (e) => {
  if (e.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") saveNewProject();
  else if (e.key === "Escape") $("projPop").hidden = true;
});

// ---------- 拖拽换项目（M3：project_id op，离线可移联网推送） ----------

const clearDropHints = () =>
  document.querySelectorAll(".tree-label.drop-hint").forEach((el) => el.classList.remove("drop-hint"));

$("main").addEventListener("dragstart", (e) => {
  const item = e.target.closest(".item[data-id]");
  if (!item) return;
  e.dataTransfer.setData(
    "text/plain",
    JSON.stringify({ id: Number(item.dataset.id), projectId: Number(item.dataset.project) })
  );
  e.dataTransfer.effectAllowed = "move";
});

$("projTree").addEventListener("dragover", (e) => {
  const label = e.target.closest(".tree-label");
  if (!label) return;
  e.preventDefault();
  e.dataTransfer.dropEffect = "move";
  clearDropHints();
  label.classList.add("drop-hint");
});

$("projTree").addEventListener("dragleave", (e) => {
  const label = e.target.closest(".tree-label");
  if (label) label.classList.remove("drop-hint");
});

$("projTree").addEventListener("drop", (e) => {
  const label = e.target.closest(".tree-label");
  clearDropHints();
  if (!label) return;
  e.preventDefault();
  let payload;
  try {
    payload = JSON.parse(e.dataTransfer.getData("text/plain"));
  } catch {
    return;
  }
  const targetPid = Number(label.dataset.id);
  if (!payload || payload.projectId === targetPid) return; // 拖回原项目＝无操作（引擎 no-op 过滤兜底）
  saveEdit(payload.id, "project_id", targetPid);
});

document.addEventListener("dragend", clearDropHints);

// C1（final review）：dragDropEnabled:false 后 Tauri 不再接管 drop——外部文件拖入
// webview 会触发导航，document 级拦掉（页面内的树 drop 已在 #projTree 处理）
document.addEventListener("dragover", (e) => e.preventDefault());
document.addEventListener("drop", (e) => e.preventDefault());

// ---------- 右键菜单（M3.1：增加任务 / 删除任务，按上下文显隐） ----------

let ctxTaskId = null;      // 右键落在任务行上时的任务 id（删除用）
let ctxProjectId = null;   // 增加任务的预选项目（null=默认项目）

function hideCtxMenu() {
  $("ctxMenu").hidden = true;
  document.querySelectorAll(".item.ctx-target").forEach((el) => el.classList.remove("ctx-target"));
}

document.addEventListener("contextmenu", (e) => {
  e.preventDefault(); // 原生菜单保持屏蔽（决策修订：自定义菜单接管）
  const item = e.target.closest(".item[data-id]");
  const inList = !!e.target.closest("#timeView, #projTasks");
  if (!inList) {
    hideCtxMenu(); // 工具条/项目树：保持无菜单
    return;
  }
  document.querySelectorAll(".item.ctx-target").forEach((el) => el.classList.remove("ctx-target"));
  if (item) item.classList.add("ctx-target"); // 菜单开着期间目标行可见（删除对象不迷路）
  ctxTaskId = item ? Number(item.dataset.id) : null;
  if (item) {
    ctxProjectId = Number(item.dataset.project); // 任务行右键：预选该任务所在项目
  } else if (view === "project" && selectedProject != null) {
    ctxProjectId = selectedProject; // 项目视图空白：预选当前选中项目
  } else {
    ctxProjectId = null; // 时间视图：默认项目
  }
  $("ctxDel").hidden = !ctxTaskId;
  const menu = $("ctxMenu");
  menu.hidden = false;
  const mw = menu.offsetWidth || 140;
  const mh = menu.offsetHeight || 74;
  menu.style.left = `${Math.min(e.clientX, window.innerWidth - mw - 4)}px`;
  menu.style.top = `${Math.min(e.clientY, window.innerHeight - mh - 4)}px`;
});

document.addEventListener("mousedown", (e) => {
  if (!e.target.closest("#ctxMenu")) hideCtxMenu();
});

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") hideCtxMenu();
});

$("ctxAdd").addEventListener("click", () => {
  hideCtxMenu();
  invoke("open_quickadd", { projectId: ctxProjectId });
});

$("ctxDel").addEventListener("click", async () => {
  const id = ctxTaskId;
  hideCtxMenu();
  if (id == null) return;
  const t = data.tasks.find((x) => x.id === id);
  const title = t?.title || `#${id}`;
  // 删除不可恢复，确认后才发（用户裁定：在线才允许，删前确认）
  if (!window.confirm(`删除任务「${title}」？服务器端不可恢复。`)) return;
  try {
    await invoke("delete_task", { taskId: id });
    await pull(); // 本地行已清，立即反映
  } catch (e) {
    window.alert?.(String(e)); // 离线/失败如实报错，任务保留
  }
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
