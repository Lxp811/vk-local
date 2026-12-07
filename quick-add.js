const input = document.getElementById("t");
const status = document.getElementById("s");

input.addEventListener("keydown", async (e) => {
  if (e.key === "Escape") { window.close(); return; }
  if (e.key !== "Enter") return;
  const title = input.value.trim();
  if (!title) return;
  input.disabled = true;
  status.textContent = "…";
  try {
    const r = await window.vk.submit(title);
    input.disabled = false;
    if (r.mode === "sent") {
      status.textContent = `✓ 已同步 #${r.taskId}`;
      input.value = "";
      setTimeout(() => { status.textContent = ""; window.close(); }, 900);
    } else if (r.mode === "queued") {
      status.textContent = `⏳ 本地待同步（${r.queue}），联网后自动补投`;
      input.value = "";
      setTimeout(() => { status.textContent = ""; window.close(); }, 1400);
    } else {
      status.textContent = r.error || r.mode || "未知状态";
    }
  } catch (err) {
    input.disabled = false;
    status.textContent = `✗ 记录失败：${err.message}`;
  }
});

input.focus();
