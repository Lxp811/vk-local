// 精简自 vikunja-pm/secretary/pm/src/api.mjs（同作者已 TDD 验证），语义不改。
// vk-local M0 只需要：解析默认项目 + 建任务。

export class ApiError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
    this.name = "ApiError";
  }
}

const FRIENDLY = {
  401: "Vikunja 认证失败：检查 VIKUNJA_API_TOKEN",
  403: "Vikunja 拒绝访问：令牌权限不够（需要 tasks/projects 读写）",
};

export function createApi({ baseUrl, token, fetchImpl = fetch }) {
  const base = baseUrl.replace(/\/+$/, "");

  async function call(method, path, body) {
    const res = await fetchImpl(base + path, {
      method,
      headers: {
        Authorization: `Bearer ${token}`,
        "Content-Type": "application/json",
      },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(15000), // 网络调用永不无限挂
    });
    if (!res.ok) {
      const detail = await res.text().catch(() => "");
      const message = FRIENDLY[res.status] || `Vikunja 请求失败 ${method} ${path} -> ${res.status}`;
      throw new ApiError(res.status, detail ? `${message}：${detail.slice(0, 200)}` : message);
    }
    return res.json();
  }

  // 默认项目：标题含斜杠的单项目，全路径精确匹配优先
  async function resolveDefaultProject(title = "Inbox/Ideas") {
    const projects = await call("GET", "/api/v1/projects");
    const exact = projects.find((p) => p.title === title);
    if (!exact) throw new ApiError(500, `找不到默认项目 ${title}（先在服务器上跑种子脚本）`);
    return { id: exact.id };
  }

  async function createTask({ projectId, title }) {
    return call("PUT", `/api/v1/projects/${projectId}/tasks`, { title });
  }

  // 全部未完成任务（含零日期占位；groupTasks 会把 0001-01-01 视为无到期日排除）
  async function listOpenDueTasks() {
    const q = `filter=${encodeURIComponent("done = false")}&per_page=50&page=1`;
    const rows = await call("GET", `/api/v1/tasks?${q}`);
    return rows.filter((t) => t.due_date && !t.due_date.startsWith("0001-01-01"));
  }

  return { resolveDefaultProject, createTask, listOpenDueTasks };
}
