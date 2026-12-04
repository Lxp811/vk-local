// 主进程用 CJS：require("electron") 才能命中 Electron 内建模块（ESM 下会被
// node_modules 里的 electron 包遮蔽成空对象，探针实证）。业务模块是 ESM，
// 用动态 import() 装载。
const { app, Tray, Menu, globalShortcut, BrowserWindow, ipcMain, nativeImage } = require("electron");
const path = require("node:path");
const fs = require("node:fs");

let Outbox, loadConfig, saveConfig, createApi, flushOnce;
let tray = null;
let quickWin = null;
let settingsWin = null;
let outbox = null;
let api = null;
let config = null;
let projectId = null;
let failureStreak = 0;
let flushTimer = null;
let flushing = false;
let hotkeyOk = false;

// 启动诊断：逐层标记（稳定后删除）
const bootLog = (m) => { try { require("node:fs").appendFileSync(path.join(__dirname, "bootlog.txt"), `${new Date().toISOString()} ${m}\n`); } catch {} };
bootLog("M0: main.cjs 执行");

async function loadModules() {
  ({ Outbox } = await import("./src/outbox.js"));
  ({ loadConfig, saveConfig } = await import("./src/config.js"));
  ({ createApi } = await import("./src/api.js"));
  ({ flushOnce } = await import("./src/flush.js"));
}

const configDir = () => app.getPath("userData");

function initOutbox() {
  fs.mkdirSync(configDir(), { recursive: true }); // 首运行时 userData 目录尚不存在
  outbox = new Outbox(path.join(configDir(), "outbox.db"));
}

function initApi() {
  config = loadConfig(configDir());
  if (!config) return false;
  api = createApi({ baseUrl: config.baseUrl, token: config.token });
  return true;
}

function rebuildTrayMenu() {
  const c = outbox.counts();
  const pendingText = `待同步: ${c.queue}${c.failed ? `（失败 ${c.failed}）` : ""}`;
  const hotkeyLabel = hotkeyOk ? `快速记录 (${HOTKEY})` : `快速记录（快捷键 ${HOTKEY} 被占用，点这里）`;
  tray.setToolTip(`vk-local — ${pendingText}`);
  tray.setContextMenu(Menu.buildFromTemplate([
    { label: hotkeyLabel, click: () => toggleQuickAdd() },
    { label: pendingText, enabled: false },
    { type: "separator" },
    { label: "设置…", click: () => openSettings() },
    { type: "separator" },
    { label: "退出", click: () => app.quit() },
  ]));
}

function createTray() {
  const icon = nativeImage.createFromPath(path.join(app.getAppPath(), "assets", "tray.png"));
  tray = new Tray(icon);
  tray.on("click", () => toggleQuickAdd());
  rebuildTrayMenu();
}

function toggleQuickAdd() {
  if (quickWin && quickWin.isVisible()) { quickWin.hide(); return; }
  showQuickAdd();
}

function showQuickAdd() {
  if (!quickWin) {
    quickWin = new BrowserWindow({
      width: 380, height: 160, show: false, frame: false, alwaysOnTop: true,
      skipTaskbar: true, resizable: false,
      webPreferences: { preload: path.join(app.getAppPath(), "preload.cjs") },
    });
    quickWin.loadFile("quick-add.html");
    quickWin.on("blur", () => quickWin.hide());
  }
  quickWin.show();
  quickWin.focus();
}

function openSettings() {
  if (settingsWin) { settingsWin.show(); settingsWin.focus(); return; }
  settingsWin = new BrowserWindow({
    width: 480, height: 340, resizable: false, alwaysOnTop: true,
    webPreferences: { preload: path.join(app.getAppPath(), "preload.cjs") },
  });
  settingsWin.loadFile("settings.html");
  settingsWin.on("closed", () => { settingsWin = null; });
}

function registerHotkey() {
  hotkeyOk = globalShortcut.register(HOTKEY, () => toggleQuickAdd());
  if (!hotkeyOk && tray?.displayBalloon) {
    tray.displayBalloon({ title: "vk-local", content: `快捷键 ${HOTKEY} 被占用，可从托盘菜单打开快速记录` });
  }
  rebuildTrayMenu();
}

async function updateTray() {
  if (tray) rebuildTrayMenu();
}

async function tryFlush() {
  if (flushing || !outbox || !config) return;
  flushing = true;
  try {
    if (outbox.counts().queue === 0) return;
    if (!projectId) projectId = (await api.resolveDefaultProject(config.defaultProjectTitle)).id;
    const r = await flushOnce({ outbox, api, projectId });
    if (r.failed > 0) failureStreak++; else failureStreak = 0;
    await updateTray();
  } catch (err) {
    failureStreak++;
    console.error("[vk-local] flush:", err.message);
  } finally {
    flushing = false;
  }
  scheduleFlush();
}

function scheduleFlush() {
  if (flushTimer) clearTimeout(flushTimer);
  const delay = Math.min(60000 * 2 ** Math.min(failureStreak, 4), 600000);
  flushTimer = setTimeout(tryFlush, outbox.counts().queue > 0 ? delay : 60000);
}

ipcMain.handle("quick-add", async (_e, title) => {
  const t = String(title ?? "").trim();
  if (!t) return { mode: "empty" };
  const { id } = outbox.enqueue(t);
  let result = { mode: "queued", queue: outbox.counts().queue };
  if (projectId) {
    try {
      const task = await api.createTask({ projectId, title: t });
      outbox.markSent(id);
      result = { mode: "sent", taskId: task.id, id };
    } catch (err) {
      outbox.markFailed(id, err.message);
      result = { mode: "queued", queue: outbox.counts().queue, error: err.message };
    }
  }
  await updateTray();
  if (!projectId) tryFlush();
  return result;
});

ipcMain.handle("get-config", () => ({
  baseUrl: config?.baseUrl ?? "http://100.82.46.2:3456",
  defaultProjectTitle: config?.defaultProjectTitle ?? "Inbox/Ideas",
  hasToken: !!config?.token,
}));
ipcMain.handle("save-config", async (_e, patch) => {
  config = saveConfig(configDir(), patch);
  api = createApi({ baseUrl: config.baseUrl, token: config.token });
  projectId = null;
  failureStreak = 0;
  try {
    projectId = (await api.resolveDefaultProject(config.defaultProjectTitle)).id;
    tryFlush();
    return { ok: true, projectId };
  } catch (err) {
    return { ok: false, error: err.message };
  }
});
ipcMain.handle("counts", () => outbox?.counts() ?? { queue: 0, sent: 0, failed: 0 });

const gotLock = app.requestSingleInstanceLock();
bootLog(`M1: gotLock=${gotLock}`);
if (!gotLock) {
  app.quit();
} else {
  app.on("second-instance", () => toggleQuickAdd());
  app.whenReady().then(async () => {
    bootLog("M2: whenReady");
    await loadModules();
    bootLog("M3: loadModules 完成");
    initOutbox();
    bootLog("M4: initOutbox 完成");
    createTray();
    if (initApi()) {
      registerHotkey();
      tryFlush();
    } else {
      openSettings();
    }
  });
}
app.on("window-all-closed", () => { /* 托盘应用：不随窗口关闭退出 */ });
app.on("will-quit", () => {
  globalShortcut.unregisterAll();
  if (flushTimer) clearTimeout(flushTimer);
  outbox?.close();
});
