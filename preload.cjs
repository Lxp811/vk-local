const { contextBridge, ipcRenderer } = require("electron");

contextBridge.exposeInMainWorld("vk", {
  submit: (title) => ipcRenderer.invoke("quick-add", title),
  getConfig: () => ipcRenderer.invoke("get-config"),
  saveConfig: (patch) => ipcRenderer.invoke("save-config", patch),
  counts: () => ipcRenderer.invoke("counts"),
});
