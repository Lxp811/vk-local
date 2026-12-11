// 平移自根目录 quick-add.js：唯一变化是桥——window.vk.* → Tauri invoke。
// M3：目标项目下拉（capture_projects），每次唤出重置为默认（Review Focus 3——
// 秒记工具粘住上次目标=静默错投风险）；提交带 projectId（默认项不带）。
const { invoke } = window.__TAURI__.core;
const { getCurrentWindow } = window.__TAURI__.window;
const { listen } = window.__TAURI__.event;

const input = document.getElementById("t");
const select = document.getElementById("p");
const status = document.getElementById("s");

// Tauri 的窗口是常驻隐藏的，close 语义 = hide（托盘/热键 toggle 再唤起）
const dismiss = () => getCurrentWindow().hide();

// 项目候选：首项「默认 · <defaultProjectTitle>」，其余按树 DFS 缩进。
// 每次获得焦点重建——镜像可能已更新，且强制回到默认目标。
async function loadProjects() {
  try {
    const d = await invoke("capture_projects");
    const opts = [`<option value="">默认 · ${escapeHtml(d.defaultTitle || "Inbox/Ideas")}</option>`];
    const byParent = new Map();
    for (const p of d.projects) {
      const key = p.parentId && p.parentId > 0 ? p.parentId : 0;
      if (!byParent.has(key)) byParent.set(key, []);
      byParent.get(key).push(p);
    }
    const walk = (pid, depth) => {
      const children = (byParent.get(pid) || []).sort((a, b) => a.title.localeCompare(b.title, "zh"));
      for (const c of children) {
        opts.push(`<option value="${c.id}">${"　".repeat(depth)}${escapeHtml(c.title)}</option>`);
        walk(c.id, depth + 1);
      }
    };
    walk(0, 1);
    select.innerHTML = opts.join("");
  } catch (e) {
    // 镜像不可用：至少保留默认项，录入主链路不受影响
    select.innerHTML = `<option value="">默认项目</option>`;
  }
  select.value = ""; // 每次唤出回默认（Review Focus 3）
  applyPreset(); // M3.1：右键「增加任务」的预选一次性覆盖（防竞态：事件先到时在此落地）
}

// M3.1：view 窗右键「增加任务」→ open_quickadd 广播的预选项目（一次性；下次唤出仍回默认）
let pendingPreset = null;
listen("capture-preset", ({ payload }) => {
  pendingPreset = Number(payload);
  applyPreset();
});

function applyPreset() {
  if (pendingPreset == null) return;
  if (!select.querySelector(`option[value="${pendingPreset}"]`)) return; // 候选未就绪/项目不在表：静默落默认
  select.value = String(pendingPreset);
  pendingPreset = null;
}

function escapeHtml(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) =>
    ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]
  );
}

input.addEventListener("keydown", async (e) => {
  if (e.key === "Escape") { dismiss(); return; }
  if (e.key !== "Enter") return;
  const title = input.value.trim();
  if (!title) return;
  input.disabled = true;
  select.disabled = true;
  status.textContent = "…";
  try {
    const projectId = select.value ? Number(select.value) : undefined;
    const r = await invoke("quick_add", { title, projectId });
    input.disabled = false;
    select.disabled = false;
    if (r.mode === "sent") {
      const where = select.value
        ? ` → ${select.options[select.selectedIndex].text.trim()}`
        : "";
      status.textContent = `✓ 已同步 #${r.taskId}${where}`;
      input.value = "";
      select.value = ""; // 录完一条回默认，防连记错投
      setTimeout(() => { status.textContent = ""; dismiss(); }, 900);
    } else if (r.mode === "queued") {
      status.textContent = `⏳ 本地待同步（${r.queue}），联网后自动补投`;
      input.value = "";
      select.value = "";
      setTimeout(() => { status.textContent = ""; dismiss(); }, 1400);
    } else {
      status.textContent = r.error || r.mode || "未知状态";
    }
  } catch (err) {
    input.disabled = false;
    select.disabled = false;
    status.textContent = `✗ 记录失败：${err.message || err}`;
  }
});

input.focus();

// 隐藏窗口加载时 input.focus() 不生效（webview 无焦点），show 后必须重新聚焦——
// 否则热键呼出后打不进字（E2E 实测踩到）。M3：聚焦时同时重建项目候选并回默认。
getCurrentWindow().onFocusChanged(({ payload: focused }) => {
  if (focused) {
    loadProjects();
    setTimeout(() => input.focus(), 60);
  }
});

// 首次加载也备好候选（首帧即可能可见）
loadProjects();
