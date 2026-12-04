import { test } from "node:test";
import assert from "node:assert/strict";
import { createApi, ApiError } from "../src/api.js";

function mockFetch(routes) {
  const calls = [];
  const impl = async (url, init = {}) => {
    calls.push({ url, method: init.method || "GET", body: init.body });
    for (const r of routes) if (r.match(url, init)) return { ok: true, status: 200, json: async () => r.body };
    return { ok: false, status: 404, json: async () => ({}), text: async () => "" };
  };
  impl.calls = calls;
  return impl;
}

test("resolveDefaultProject: 精确匹配 Inbox/Ideas（标题含斜杠的单项目）", async () => {
  const f = mockFetch([{ match: (u) => u.includes("/api/v1/projects"), body: [
    { id: 1, title: "Inbox", parent_project_id: 0 },
    { id: 3, title: "Inbox/Ideas", parent_project_id: 0 },
  ] }]);
  const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl: f });
  assert.deepEqual(await api.resolveDefaultProject(), { id: 3 });
});

test("createTask: PUT /projects/{id}/tasks，body 含 title", async () => {
  const f = mockFetch([{ match: () => true, body: { id: 9, title: "周报" } }]);
  const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl: f });
  const task = await api.createTask({ projectId: 3, title: "周报" });
  assert.equal(task.id, 9);
  const c = f.calls[0];
  assert.equal(c.method, "PUT");
  assert.equal(c.url, "http://x/api/v1/projects/3/tasks");
  assert.equal(JSON.parse(c.body).title, "周报");
});

test("401 抛 ApiError，文案精确等于约定", async () => {
  const impl = async () => ({ ok: false, status: 401, json: async () => ({}), text: async () => "" });
  const api = createApi({ baseUrl: "http://x", token: "bad", fetchImpl: impl });
  await assert.rejects(() => api.createTask({ projectId: 1, title: "x" }),
    (err) => err instanceof ApiError && err.status === 401 && err.message === "Vikunja 认证失败：检查 VIKUNJA_API_TOKEN");
});
