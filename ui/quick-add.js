// 平移自根目录 quick-add.js：唯一变化是桥——window.vk.* → Tauri invoke。
// 返回形状由 Rust 命令冻结（mode/taskId/queue/error），展示逻辑零改动。
const { invoke } = window.__TAURI__.core;
const { getCurrentWindow } = window.__TAURI__.window;

const input = document.getElementById("t");
const status = document.getElementById("s");

// Tauri 的窗口是常驻隐藏的，close 语义 = hide（托盘/热键 toggle 再唤起）
const dismiss = () => getCurrentWindow().hide();

input.addEventListener("keydown", async (e) => {
  if (e.key === "Escape") { dismiss(); return; }
  if (e.key !== "Enter") return;
  const title = input.value.trim();
  if (!title) return;
  input.disabled = true;
  status.textContent = "…";
  try {
    const r = await invoke("quick_add", { title });
    input.disabled = false;
    if (r.mode === "sent") {
      status.textContent = `✓ 已同步 #${r.taskId}`;
      input.value = "";
      setTimeout(() => { status.textContent = ""; dismiss(); }, 900);
    } else if (r.mode === "queued") {
      status.textContent = `⏳ 本地待同步（${r.queue}），联网后自动补投`;
      input.value = "";
      setTimeout(() => { status.textContent = ""; dismiss(); }, 1400);
    } else {
      status.textContent = r.error || r.mode || "未知状态";
    }
  } catch (err) {
    input.disabled = false;
    status.textContent = `✗ 记录失败：${err.message || err}`;
  }
});

input.focus();

// 隐藏窗口加载时 input.focus() 不生效（webview 无焦点），show 后必须重新聚焦——
// 否则热键呼出后打不进字（E2E 实测踩到）
getCurrentWindow().onFocusChanged(({ payload: focused }) => {
  if (focused) setTimeout(() => input.focus(), 60);
});
