// M3.2 查看窗（To Do 化）：常驻侧栏（智能清单＋项目树）＋渐变头图＋分区列表＋底部添加框。
// 数据与 IPC 契约不变：view_data / edit_task / discard_edits / delete_task / create_project /
// capture_projects / open_quickadd / quick_add / refresh_mirror，listen mirror-updated。
// 分组与排序语义在 grouping.mjs（可 node 测试），这里只渲染与交互。
// 交互语义沿用 M1–M3.1：编辑即 op、404 清行、右键菜单上下文、删除确认、拖拽 no-op 判定。
import { assembleView, dayKey, sortDueTitle } from "./grouping.mjs";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
let data = null;
// 选择状态：{kind:"smart", id:"myday"|"planned"|"all"} 或 {kind:"proj", id:number}
let sel = { kind: "smart", id: "myday" };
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

const WEEK = ["星期日", "星期一", "星期二", "星期三", "星期四", "星期五", "星期六"];
const todayLine = () => {
  const d = new Date();
  return `${d.getMonth() + 1}月${d.getDate()}日 ${WEEK[d.getDay()]}`;
};

let renderDeferred = false;

function render() {
  if (!data) return;
  // M2 沿用：标题内联编辑进行中跳过整页重建（后台 mirror-updated 会销毁输入框丢字）
  if (document.querySelector(".title-input")) {
    renderDeferred = true;
    return;
  }
  renderDeferred = false;
  const groups = assembleView(data.tasks, data.pending, new Date());
  renderSidebar(groups);
  renderBand(groups);
  renderList(groups);
  $("refresh").disabled = syncing;
  $("refresh").textContent = syncing ? "同步中…" : "刷新";
}

// ---------- 侧栏 ----------

function renderSidebar(groups) {
  const cntMyday = groups.overdue.length + groups.today.length;
  const cntPlanned =
    groups.overdue.length + groups.today.length + groups.tomorrow.length + groups.later.length + groups.none.length;
  $("cntMyday").textContent = cntMyday || "";
  $("cntPlanned").textContent = cntPlanned || "";
  $("cntAll").textContent = data.tasks.filter((t) => !t.donePending).length || ""; // I2：不含已完成待同步行
  document.querySelectorAll("#smartNav .nav-item").forEach((el) => {
    el.classList.toggle("selected", sel.kind === "smart" && sel.id === el.dataset.view);
  });
  renderTreeInto();
}

function renderTreeInto() {
  const box = $("projTree");
  if (projectChildren(null).length === 0) {
    box.innerHTML = `<div class="empty-hint">暂无项目</div>`; // 只有虚拟项目(-2)时也提示，不是空白（M3.2 minor 5）
    return;
  }
  box.innerHTML = renderTree(null);
  box.querySelectorAll(".tree-label").forEach((el) => {
    el.addEventListener("click", () => {
      sel = { kind: "proj", id: Number(el.dataset.id) };
      render();
    });
  });
}

// ---------- 头图 ----------

function bandParts(groups) {
  if (sel.kind === "smart") {
    if (sel.id === "myday") {
      const n = groups.overdue.length + groups.today.length;
      return { cls: "myday", title: "我的一天", sub: `${todayLine()} · ${n} 项` };
    }
    if (sel.id === "planned") {
      const n =
        groups.overdue.length + groups.today.length + groups.tomorrow.length + groups.later.length + groups.none.length;
      const od = groups.overdue.length;
      return { cls: "planned", title: "计划内", sub: `${n} 项未完成${od ? ` · ${od} 条已逾期` : ""}` };
    }
    return { cls: "all", title: "全部", sub: `${data.tasks.length} 项` };
  }
  const proj = data.projects.find((p) => p.id === sel.id);
  const n = aggregateTasks(sel.id).filter((t) => !t.donePending).length; // I2：与列表口径一致
  return { cls: "proj", title: proj?.title || `#${sel.id}`, sub: `${n} 项 · 含子项目` };
}

function renderBand(groups) {
  const b = bandParts(groups);
  const band = $("band");
  band.className = b.cls;
  $("bandTitle").textContent = b.title;
  $("bandSub").textContent = b.sub;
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
  si.title = si.textContent; // 长错误文案截断后悬停可见全文（I4）
}

// ---------- 分区路由（唯一事实来源，spec §三） ----------

function listSections(groups) {
  const sec = (key, label, cls) => ({ key, label, cls, rows: groups[key] || [] });
  const pendSec = {
    key: "pending",
    label: "待同步 ⏳",
    cls: "sec-pend",
    rows: pendingRowsFor(sel),
  };
  const doneSec = { key: "done", label: "已完成（待同步）✓", cls: "sec-done", rows: doneRowsFor(groups) };
  if (sel.kind === "smart") {
    if (sel.id === "myday") {
      const s = [sec("overdue", "逾期", "sec-overdue"), sec("today", "今天", "sec-today")];
      return [...s, pendSec, doneSec];
    }
    if (sel.id === "planned") {
      const s = [
        sec("overdue", "逾期", "sec-overdue"),
        sec("today", "今天", "sec-today"),
        sec("tomorrow", "明天", "sec-sec"),
        sec("later", "以后", "sec-sec"),
        sec("none", "无日期", "sec-sec"),
      ];
      return [...s, pendSec, doneSec];
    }
    // all：平铺（项目名进 meta）；donePending 行只在已完成分区出现一次（I2）
    const flat = data.tasks.filter((t) => !t.donePending).sort(sortDueTitle);
    return [{ key: "all", label: "", cls: "sec-sec", rows: flat }, pendSec, doneSec];
  }
  // proj：子树任务（不含 donePending，I2）+ 子树相关 ⏳
  const rows = aggregateTasks(sel.id).filter((t) => !t.donePending).sort(sortDueTitle);
  const flat = [{ key: "proj", label: "", cls: "sec-sec", rows }, pendSec, doneSec];
  return flat;
}

// ⏳ 行归属：项目节点收「projectId ∈ 子树」∪「null 目标 ∈ 子树（经 defaultProjectId）」；
// defaultProjectId 未解析时这些行只在智能清单 ⏳ 区可见（绝不静默丢失）
function pendingRowsFor() {
  const pend = (data.pending || []).map((p) => ({ ...p, pending: true }));
  if (sel.kind !== "proj") return pend;
  const ids = subtreeIds(sel.id);
  const did = data.defaultProjectId;
  return pend.filter((p) => {
    if (p.projectId != null) return ids.has(p.projectId);
    return did != null && ids.has(did);
  });
}

function doneRowsFor(groups) {
  const done = groups.done || [];
  if (sel.kind !== "proj") return done;
  const ids = subtreeIds(sel.id);
  return done.filter((t) => ids.has(t.projectId));
}

// ---------- 任务列表 ----------

function renderList(groups) {
  const box = $("taskList");
  const sections = listSections(groups);
  let html = "";
  let total = 0;
  for (const s of sections) {
    total += s.rows.length;
    if (s.label && s.rows.length) html += `<div class="sec ${s.cls}">${esc(s.label)} · ${s.rows.length}</div>`; // 空分区不渲染标题（To Do 式隐藏）
    for (const t of s.rows) html += renderTaskItem(t, showProjectColumn(t));
  }
  if (total === 0) {
    const hint =
      sel.kind === "proj"
        ? "无未完成任务"
        : sel.id === "myday"
          ? "今天没有安排——享受当下，或从底部添加一条"
          : "没有任务";
    html = `<div class="empty-hint">${hint}</div>`;
  }
  box.innerHTML = html;
}

// meta 里是否显示项目名：智能清单显示（帮助定位），项目视图不显示（当前就在该项目下）
function showProjectColumn(t) {
  if (t.pending) return false;
  return sel.kind === "smart";
}

function renderTaskItem(t, showProject) {
  // outbox 待投行：无编辑控件（M1 语义），琥珀标题
  if (t.pending) {
    return `<div class="item pending-item">${esc(t.title)}<span class="meta">记于 ${fmtTime(unixFromIso(t.createdAt))}</span></div>`;
  }
  const metaParts = [];
  if (showProject && t.projectTitle) metaParts.push(esc(t.projectTitle));
  const done = t.done || t.donePending;
  const doneChk = `<input type="checkbox" class="done-chk" data-id="${t.id}" ${done ? "checked" : ""} title="完成 / 取消完成">`;
  const due = t.dueDate ? fmtDue(t.dueDate) : "";
  const overdue = due && dayKey(t.dueDate) < dayKey(new Date().toISOString());
  const dueChip = `<a href="#" class="due-chip ${overdue ? "warn" : ""}" data-id="${t.id}">${due ? "📅 " + due : "＋到期日"}</a>`;
  const badge = t.edited ? ` <span class="pending-badge">⏳</span>` : "";
  const discard = t.edited
    ? ` <a href="#" class="discard-link" data-id="${t.id}">放弃本地修改</a>`
    : "";
  const meta = `<span class="meta">${metaParts.join(" · ")}${metaParts.length ? " · " : ""}${dueChip}</span>`;
  return `<div class="item ${done ? "is-done" : ""} ${t.donePending ? "done-pending-item" : ""}" draggable="true" data-id="${t.id}" data-project="${t.projectId}">${doneChk}<span class="task-title" data-id="${t.id}" title="点击编辑标题">${esc(t.title)}</span>${meta}${badge}${discard}</div>`;
}

function unixFromIso(iso) {
  const d = new Date(iso);
  return isNaN(d) ? 0 : Math.floor(d.getTime() / 1000);
}

// ---------- 项目树（拖拽 drop 目标，平移自 M3） ----------

function projectChildren(pid) {
  // 顶级项目 parent_project_id 是 0 而非 null（真实数据实证）——两者都视作根；虚拟项目(id<=0)不渲染
  if (pid === null) {
    return data.projects.filter((p) => p.id > 0 && (p.parentId === null || p.parentId === 0));
  }
  return data.projects.filter((p) => p.id > 0 && p.parentId === pid);
}

function subtreeIds(pid) {
  const ids = new Set([pid]);
  const walk = (parent) => {
    for (const c of projectChildren(parent)) {
      ids.add(c.id);
      walk(c.id);
    }
  };
  walk(pid);
  return ids;
}

function aggregateTasks(pid) {
  return data.tasks.filter((t) => subtreeIds(pid).has(t.projectId));
}

function renderTree(pid) {
  const nodes = projectChildren(pid).sort((a, b) => a.title.localeCompare(b.title, "zh"));
  let html = "";
  for (const p of nodes) {
    const count = aggregateTasks(p.id).length;
    const empty = count === 0 ? "empty" : "";
    const selected = sel.kind === "proj" && sel.id === p.id ? "selected" : "";
    html += `<div class="tree-node">`;
    html += `<span class="tree-label ${empty} ${selected}" data-id="${p.id}">${esc(p.title)} <span class="count">${count}</span></span>`;
    const kids = renderTree(p.id);
    if (kids) html += `<div class="tree-children">${kids}</div>`; // I3：父子缩进恢复
    html += `</div>`;
  }
  return html;
}

// ---------- 编辑交互（M2 平移，语义不变） ----------

async function saveEdit(taskId, field, value) {
  try {
    await invoke("edit_task", { taskId, field, value });
  } catch (e) {
    alertEditError(e);
  }
  await pull(); // op 已入队 → view_data 立即反映 overlay（本地即时反馈）
}

function alertEditError(e) {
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

$("taskList").addEventListener("click", (e) => {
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

$("taskList").addEventListener("change", async (e) => {
  if (e.target.classList.contains("done-chk")) {
    const id = Number(e.target.dataset.id);
    await saveEdit(id, "done", e.target.checked);
  }
});

// I3 沿用：日期段输入的中间态会触发 change——只认显式提交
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

// ---------- 底部添加框（M3.2 新增；常驻区，重渲染不重建） ----------

// I1（final review）：不用 disabled 切换（禁用获焦元素会把焦点丢给 body，中继延迟下每次
// 提交后键盘失灵）——改用 in-flight 标志防连车，完成后若原先有焦点则恢复
let addInFlight = false;
let addHintTimer = null;

function showAddHint(mode) {
  const el = $("addHint");
  const where =
    sel.kind === "smart" && sel.id === "myday" ? "（无日期 · 在「计划内」查看）" : ""; // I5：默认视图不可见的录入选中反馈
  el.textContent = mode === "sent" ? `✓ 已记入${where}` : "⏳ 已入队，联网后自动补投";
  el.hidden = false;
  clearTimeout(addHintTimer);
  addHintTimer = setTimeout(() => { el.hidden = true; }, 4000);
}

$("addInput").addEventListener("keydown", async (e) => {
  if (e.isComposing || e.keyCode === 229) return;
  if (e.key !== "Enter") return;
  if (addInFlight) return; // 上一条还在路上：忽略（防止同文重复入库）
  const title = $("addInput").value.trim();
  if (!title) return;
  const projectId = sel.kind === "proj" ? sel.id : undefined;
  addInFlight = true;
  const hadFocus = document.activeElement === $("addInput");
  try {
    const r = await invoke("quick_add", { title, projectId });
    if (r.mode === "sent" || r.mode === "queued") {
      if ($("addInput").value === title) $("addInput").value = ""; // 用户在途中没改字才清，草稿保留
      showAddHint(r.mode);
      await pull(); // ⏳ 分区立即反映（离线入队 / 在线直投后镜像秒级保鲜）
    } else {
      window.alert?.(r.error || r.mode || "未知状态");
    }
  } catch (err) {
    window.alert?.(`记录失败：${err.message || err}`); // 失败草稿保留
  } finally {
    addInFlight = false;
    if (hadFocus) $("addInput").focus();
  }
});

// ---------- 右键菜单（M3.1 平移；判据改 #taskList） ----------

let ctxTaskId = null;
let ctxProjectId = null;

function hideCtxMenu() {
  $("ctxMenu").hidden = true;
  document.querySelectorAll(".item.ctx-target").forEach((el) => el.classList.remove("ctx-target"));
}

document.addEventListener("contextmenu", (e) => {
  e.preventDefault(); // 原生菜单保持屏蔽（决策修订：自定义菜单接管）
  const item = e.target.closest(".item[data-id]");
  const inList = !!e.target.closest("#taskList");
  if (!inList) {
    hideCtxMenu(); // 侧栏/头图：保持无菜单
    return;
  }
  document.querySelectorAll(".item.ctx-target").forEach((el) => el.classList.remove("ctx-target"));
  if (item) item.classList.add("ctx-target"); // 菜单开着期间目标行可见
  ctxTaskId = item ? Number(item.dataset.id) : null;
  if (item) {
    ctxProjectId = Number(item.dataset.project); // 任务行右键：预选该任务所在项目
  } else if (sel.kind === "proj") {
    ctxProjectId = sel.id; // 项目视图空白：预选当前选中项目
  } else {
    ctxProjectId = null; // 智能清单：默认项目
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
  if (!window.confirm(`删除任务「${title}」？服务器端不可恢复。`)) return;
  try {
    await invoke("delete_task", { taskId: id });
    await pull();
  } catch (e) {
    window.alert?.(String(e));
  }
});

// ---------- 拖拽换项目（M3 平移：drop 目标＝侧栏项目节点） ----------

const clearDropHints = () =>
  document.querySelectorAll(".tree-label.drop-hint").forEach((el) => el.classList.remove("drop-hint"));

$("taskList").addEventListener("dragstart", (e) => {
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
  if (!payload || payload.projectId === targetPid) return; // 拖回原项目＝无操作
  saveEdit(payload.id, "project_id", targetPid);
});

// C1（final review）：dragDropEnabled:false 后外部文件拖入会触发导航——document 级拦掉
document.addEventListener("dragover", (e) => e.preventDefault());
document.addEventListener("drop", (e) => e.preventDefault());
document.addEventListener("dragend", clearDropHints);

// ---------- 新建项目（M3 平移；入口＝侧栏「＋」） ----------

async function openProjPop() {
  const pop = $("projPop");
  $("projName").value = "";
  $("projErr").textContent = "";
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
  const pv = $("projParent");
  // 父级默认：选中项目节点=它；智能清单=顶级（M3.2 builder check Q3 裁定）
  const wantParent = sel.kind === "proj" ? sel.id : 0;
  pv.value = pv.querySelector(`option[value="${wantParent}"]`) ? String(wantParent) : "0";
  pop.hidden = false;
  $("projName").focus();
}

let projSaving = false;
async function saveNewProject() {
  if (projSaving) return; // 防双击/连按 Enter 建出重复项目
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
    $("projErr").textContent = String(e);
  } finally {
    projSaving = false;
    $("projSave").disabled = false;
    $("projSave").textContent = "保存";
  }
}

$("addProj").addEventListener("click", openProjPop);
$("projSave").addEventListener("click", saveNewProject);
$("projCancel").addEventListener("click", () => { $("projPop").hidden = true; });
$("projName").addEventListener("keydown", (e) => {
  if (e.isComposing || e.keyCode === 229) return;
  if (e.key === "Enter") saveNewProject();
  else if (e.key === "Escape") $("projPop").hidden = true;
});

// ---------- 侧栏导航 ----------

$("smartNav").addEventListener("click", (e) => {
  const item = e.target.closest(".nav-item");
  if (!item) return;
  sel = { kind: "smart", id: item.dataset.view };
  render();
});

// ---------- 装配 ----------

async function pull() {
  data = await invoke("view_data");
  render();
}

$("refresh").addEventListener("click", async () => {
  syncing = true;
  render();
  try {
    await invoke("refresh_mirror");
  } finally {
    // mirror-updated 事件会重置 syncing 并重渲染；同步失败时事件不来，
    // 兜底定时器重拉一次让 stale 状态上屏（M1 审查 I5 沿用）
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
