// 平移自根目录 settings.js：桥换成 Tauri invoke（get_config/save_config）。
const $ = (id) => document.getElementById(id);
const { invoke } = window.__TAURI__.core;

invoke("get_config").then((cfg) => {
  $("baseUrl").value = cfg.baseUrl;
  $("dpt").value = cfg.defaultProjectTitle;
  $("token").placeholder = cfg.hasToken ? "已配置（留空 = 不修改）" : "粘贴 API 令牌";
});

$("save").addEventListener("click", async () => {
  const patch = {
    baseUrl: $("baseUrl").value.trim(),
    defaultProjectTitle: $("dpt").value.trim() || "Inbox/Ideas",
  };
  const token = $("token").value.trim();
  if (token) patch.token = token;
  $("s").className = "";
  $("s").textContent = "保存中…";
  try {
    const r = await invoke("save_config", { patch });
    if (r.ok) {
      $("s").className = "ok";
      $("s").textContent = `✓ 已保存并连上（默认项目 #${r.projectId}），本窗口可关闭`;
      if (!$("token").value) $("token").placeholder = "已配置（留空 = 不修改）";
      $("token").value = "";
    } else {
      $("s").className = "err";
      $("s").textContent = `✗ ${r.error}`;
    }
  } catch (err) {
    $("s").className = "err";
    $("s").textContent = `✗ ${err.message || err}`;
  }
});
