// Vikunja REST 客户端（语义平移自 src/api.js，精简自 vikunja-pm secretary）。
// M0 需要：解析默认项目 + 建任务。HTTP 走 Transport trait（async，静态泛型分发）
// 以便测试注入 stub；生产实现 ReqwestTransport（15s 超时——网络调用永不无限挂）。

pub const FRIENDLY_401: &str = "Vikunja 认证失败：检查 VIKUNJA_API_TOKEN";

use std::sync::Arc;
pub const FRIENDLY_403: &str = "Vikunja 拒绝访问：令牌权限不够（需要 tasks/projects 读写）";

#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

#[derive(Debug)]
pub struct Resp {
    pub status: u16,
    pub body: String,
}

pub trait Transport: Send + Sync {
    // method: "GET"/"PUT"/…；url 完整地址；token 由调用方传入（Bearer）
    fn send(
        &self,
        method: &str,
        url: &str,
        token: &str,
        body: Option<String>,
    ) -> impl std::future::Future<Output = Result<Resp, String>> + Send;
}

// 友好文案：401/403 精确约定；其余通用句式；有响应体时追加前 200 字节细节
// 成功判定按 2xx 族（Vikunja 建任务实际返回 201 Created——验收实锤）
fn is_success(status: u16) -> bool {
    (200..300).contains(&status)
}

pub fn friendly_error(status: u16, method: &str, path: &str, detail: &str) -> ApiError {
    let message = match status {
        401 => FRIENDLY_401.to_string(),
        403 => FRIENDLY_403.to_string(),
        _ => format!("Vikunja 请求失败 {method} {path} -> {status}"),
    };
    let message = if detail.is_empty() {
        message
    } else {
        // 按字符截断（字节切片会切进多字节字符 panic——审查 I2）
        let head: String = detail.chars().take(200).collect();
        format!("{message}：{head}")
    };
    ApiError { status, message }
}

pub struct VikunjaApi<T: Transport> {
    base: String,
    token: String,
    pub(crate) http: T,
}

impl<T: Transport> VikunjaApi<T> {
    pub fn new(base_url: &str, token: &str, http: T) -> Self {
        VikunjaApi {
            base: base_url.trim_end_matches('/').to_string(),
            token: token.to_string(),
            http,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    // 默认项目：标题含斜杠的单项目，全路径精确匹配优先
    pub async fn resolve_default_project(&self, title: &str) -> Result<i64, ApiError> {
        let path = "/api/v1/projects";
        let resp = self
            .http
            .send("GET", &self.url(path), &self.token, None)
            .await
            .map_err(|e| ApiError { status: 0, message: e })?;
        if !is_success(resp.status) {
            return Err(friendly_error(resp.status, "GET", path, &resp.body));
        }
        let projects: Vec<serde_json::Value> =
            serde_json::from_str(&resp.body).map_err(|e| ApiError { status: 0, message: e.to_string() })?;
        let exact = projects.iter().find(|p| p["title"] == serde_json::json!(title));
        match exact {
            Some(p) => Ok(p["id"].as_i64().expect("project id")),
            None => Err(ApiError {
                status: 500,
                message: format!("找不到默认项目 {title}（先在服务器上跑种子脚本）"),
            }),
        }
    }

    // 建任务，返回服务器侧 task id
    pub async fn create_task(&self, project_id: i64, title: &str) -> Result<i64, ApiError> {
        let path = format!("/api/v1/projects/{project_id}/tasks");
        let body = serde_json::json!({ "title": title }).to_string();
        let resp = self
            .http
            .send("PUT", &self.url(&path), &self.token, Some(body))
            .await
            .map_err(|e| ApiError { status: 0, message: e })?;
        if !is_success(resp.status) {
            return Err(friendly_error(resp.status, "PUT", &path, &resp.body));
        }
        let task: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|e| ApiError { status: 0, message: e.to_string() })?;
        Ok(task["id"].as_i64().expect("task id"))
    }
}

// 生产传输：reqwest + 15s 超时
pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    pub fn new() -> Self {
        ReqwestTransport {
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .expect("reqwest client"),
        }
    }
}

impl Default for ReqwestTransport {
    fn default() -> Self {
        Self::new()
    }
}

// 补投循环对 api 的最小依赖面（Task 5 引入；stub 测试也实现它）
pub trait TaskCreator {
    fn create_task(
        &self,
        project_id: i64,
        title: &str,
    ) -> impl std::future::Future<Output = Result<i64, ApiError>> + Send;
}

impl<T: Transport> TaskCreator for VikunjaApi<T> {
    async fn create_task(&self, project_id: i64, title: &str) -> Result<i64, ApiError> {
        // 显式调用固有方法，避免与 trait 同名方法歧义
        VikunjaApi::create_task(self, project_id, title).await
    }
}

impl Transport for ReqwestTransport {
    async fn send(
        &self,
        method: &str,
        url: &str,
        token: &str,
        body: Option<String>,
    ) -> Result<Resp, String> {
        let m = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
        let mut req = self
            .client
            .request(m, url)
            .header("Authorization", format!("Bearer {token}"))
            .header("Content-Type", "application/json");
        if let Some(b) = body {
            req = req.body(b);
        }
        let resp = req.send().await.map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(|e| e.to_string())?;
        Ok(Resp { status, body: text })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) struct Stub {
        routes: Box<dyn Fn(&str, &str, Option<&str>) -> Option<Resp> + Send + Sync>,
        pub(crate) calls: std::sync::Mutex<Vec<(String, String, Option<String>, String)>>, // method,url,body,token
    }

    impl Stub {
        pub(crate) fn new(routes: impl Fn(&str, &str, Option<&str>) -> Option<Resp> + Send + Sync + 'static) -> Self {
            Stub { routes: Box::new(routes), calls: std::sync::Mutex::new(vec![]) }
        }
        fn not_found() -> Resp {
            Resp { status: 404, body: String::new() }
        }
    }

    impl Transport for Stub {
        async fn send(
            &self,
            method: &str,
            url: &str,
            token: &str,
            body: Option<String>,
        ) -> Result<Resp, String> {
            self.calls.lock().unwrap().push((
                method.to_string(),
                url.to_string(),
                body.clone(),
                token.to_string(),
            ));
            Ok((self.routes)(method, url, body.as_deref()).unwrap_or_else(Self::not_found))
        }
    }

    pub(crate) fn ok(body: &str) -> Option<Resp> {
        Some(Resp { status: 200, body: body.to_string() })
    }

    // 平移自 test/api.test.mjs + 文案规格
    #[tokio::test]
    async fn resolve_default_project_exact_match_slashed_title() {
        let stub = Stub::new(|_m, u, _b| {
            if u.contains("/api/v1/projects") {
                ok(r#"[{"id":1,"title":"Inbox"},{"id":3,"title":"Inbox/Ideas"}]"#)
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        assert_eq!(api.resolve_default_project("Inbox/Ideas").await.unwrap(), 3);
    }

    #[tokio::test]
    async fn resolve_default_project_missing_yields_seeded_error() {
        let stub = Stub::new(|_m, u, _b| {
            if u.contains("/api/v1/projects") {
                ok(r#"[{"id":1,"title":"Inbox"}]"#)
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let err = api.resolve_default_project("Inbox/Ideas").await.unwrap_err();
        assert!(err.message.contains("找不到默认项目 Inbox/Ideas"));
    }

    #[tokio::test]
    async fn create_task_puts_json_body_and_returns_server_id() {
        let stub = Stub::new(|_m, _u, _b| ok(r#"{"id":9,"title":"周报"}"#));
        let api = VikunjaApi::new("http://x", "t", stub);
        let id = api.create_task(3, "周报").await.unwrap();
        assert_eq!(id, 9);
        let calls = api.http.calls.lock().unwrap();
        assert_eq!(calls[0].0, "PUT");
        assert_eq!(calls[0].1, "http://x/api/v1/projects/3/tasks");
        let body: serde_json::Value = serde_json::from_str(calls[0].2.as_ref().unwrap()).unwrap();
        assert_eq!(body["title"], "周报");
    }

    // 验收实锤（2026-12-10）：Vikunja v2.8 PUT /projects/{id}/tasks 返回 201 Created，
    // 旧判定 `!= 200` 把成功当失败 → mark_failed → 退避轮询无限重投（NAS 堆重复任务）
    #[tokio::test]
    async fn create_task_accepts_201_created_with_body() {
        let stub = Stub::new(|_m, _u, _b| {
            Some(Resp {
                status: 201,
                body: r#"{"id":19,"title":"x","project_id":3}"#.to_string(),
            })
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let id = api.create_task(3, "x").await.unwrap();
        assert_eq!(id, 19);
    }

    #[tokio::test]
    async fn unauthorized_message_exactly_matches_convention() {
        let stub = Stub::new(|_m, _u, _b| Some(Resp { status: 401, body: String::new() }));
        let api = VikunjaApi::new("http://x", "bad", stub);
        let err = api.create_task(1, "x").await.unwrap_err();
        assert_eq!(err.status, 401);
        // 字面量与生产常量解耦（同义反复的测试咬不住文案改动）
        assert_eq!(err.to_string(), "Vikunja 认证失败：检查 VIKUNJA_API_TOKEN");
    }

    #[tokio::test]
    async fn forbidden_message_matches_convention() {
        let stub = Stub::new(|_m, _u, _b| Some(Resp { status: 403, body: String::new() }));
        let api = VikunjaApi::new("http://x", "bad", stub);
        let err = api.create_task(1, "x").await.unwrap_err();
        assert_eq!(err.to_string(), "Vikunja 拒绝访问：令牌权限不够（需要 tasks/projects 读写）");
    }

    #[tokio::test]
    async fn error_appends_response_detail_when_present() {
        let stub = Stub::new(|_m, _u, _b| {
            Some(Resp { status: 500, body: "boom detail".to_string() })
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let err = api.create_task(1, "x").await.unwrap_err();
        assert!(err
            .to_string()
            .contains("Vikunja 请求失败 PUT /api/v1/projects/1/tasks -> 500"));
        assert!(err.to_string().contains("boom detail"));
    }

    // 审查 I2：错误体按字节截断会切进多字节字符 panic（panic=abort 下等于进程死亡）
    #[test]
    fn friendly_error_handles_multibyte_detail_without_panic() {
        let e = friendly_error(500, "PUT", "/x", &"错".repeat(200));
        assert!(e.message.contains("Vikunja 请求失败"));
        let e2 = friendly_error(500, "PUT", "/x", &"a".repeat(500));
        assert!(e2.message.chars().count() > 200);
    }

    #[tokio::test]
    async fn trailing_slash_in_base_url_does_not_double_slash() {
        let stub = Stub::new(|_m, _u, _b| ok(r#"[{"id":3,"title":"Inbox/Ideas"}]"#));
        let api = VikunjaApi::new("http://x/", "t", stub);
        api.resolve_default_project("Inbox/Ideas").await.unwrap();
        let calls = api.http.calls.lock().unwrap();
        assert_eq!(calls[0].1, "http://x/api/v1/projects");
    }
}

// ---------- M1: 分页拉取（Task 1） ----------

#[derive(Debug, Clone, PartialEq)]
pub struct TaskRow {
    pub id: i64,
    pub project_id: i64,
    pub title: String,
    pub due_date: Option<String>,
    pub updated: String,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectRow {
    pub id: i64,
    pub title: String,
    pub parent_project_id: Option<i64>,
}

// query 值的百分号编码（Transport 只收 URL 字符串；reqwest 编码在 .query() 里用不上）
fn enc_query(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

async fn fetch_page<T: Transport>(
    api: &VikunjaApi<T>,
    path: &str,
) -> Result<Vec<serde_json::Value>, ApiError> {
    let resp = api
        .http
        .send("GET", &api.url(path), &api.token, None)
        .await
        .map_err(|e| ApiError { status: 0, message: e })?;
    if !is_success(resp.status) {
        return Err(friendly_error(resp.status, "GET", path, &resp.body));
    }
    serde_json::from_str(&resp.body)
        .map_err(|e| ApiError { status: 0, message: e.to_string() })
}

impl<T: Transport> VikunjaApi<T> {
    pub async fn list_tasks(&self, filter: &str) -> Result<Vec<TaskRow>, ApiError> {
        let mut out = Vec::new();
        let mut page = 1i64;
        loop {
            let path = format!(
                "/api/v1/tasks?filter={}&page={page}&per_page=50",
                enc_query(filter)
            );
            let arr = fetch_page(self, &path).await?;
            let n = arr.len();
            for v in arr {
                out.push(TaskRow {
                    id: v["id"].as_i64().unwrap_or(0),
                    project_id: v["project_id"].as_i64().unwrap_or(0),
                    title: v["title"].as_str().unwrap_or_default().to_string(),
                    due_date: v["due_date"].as_str().map(|s| s.to_string()),
                    updated: v["updated"].as_str().unwrap_or_default().to_string(),
                    done: v["done"].as_bool().unwrap_or(false),
                });
            }
            if n == 0 || page >= 200 {
                break; // 空页终止；页数上限兜底服务器无视 per_page 的情形（审查 M2）
            }
            page += 1;
        }
        Ok(out)
    }

    pub async fn list_projects(&self) -> Result<Vec<ProjectRow>, ApiError> {
        let mut out: Vec<ProjectRow> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut page = 1i64;
        loop {
            let path = format!("/api/v1/projects?page={page}&per_page=50");
            let arr = fetch_page(self, &path).await?;
            let n = arr.len();
            for v in arr {
                let row = ProjectRow {
                    id: v["id"].as_i64().unwrap_or(0),
                    title: v["title"].as_str().unwrap_or_default().to_string(),
                    parent_project_id: v["parent_project_id"].as_i64(),
                };
                if seen.insert(row.id) {
                    out.push(row); // v2.8 虚拟项目 id=-2 每页混入，按 id 去重
                }
            }
            // 空页不再可靠（虚拟项目每页混入）：当页不满 per_page 即最后一页；
            // 页数上限兜底（审查 M2 的假想场景仍被上限覆盖）
            if n == 0 || n < 50 || page >= 200 {
                break;
            }
            page += 1;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod m1_tests {
    use super::tests::{ok, Stub};
    use super::*;

    fn task_json(id: i64, due: &str) -> String {
        let due_val = if due.is_empty() { "null".to_string() } else { format!(r#""{due}""#) };
        format!(r#"{{"id":{id},"project_id":3,"title":"t{id}","due_date":{due_val},"updated":"2026-12-09T00:00:00Z"}}"#)
    }

    fn tasks_page(ids: impl Iterator<Item = i64>, due: &str) -> String {
        let items: Vec<String> = ids.map(|i| task_json(i, due)).collect();
        format!("[{}]", items.join(","))
    }

    fn project_json(id: i64, parent: Option<i64>) -> String {
        let p = parent.map(|v| v.to_string()).unwrap_or_else(|| "null".into());
        format!(r#"{{"id":{id},"title":"p{id}","parent_project_id":{p}}}"#)
    }

    // 验收实锤（2026-12-10 生产）：v2.8 /projects 每页都混入虚拟项目 id=-2（My Open
    // Tasks）——实测 page=2/3 都返回 [-2]，空页永不出现 → 「空页终止」翻满 200 页、
    // rows 里 -2 重复 200 次 → replace_projects UNIQUE 炸 → 全量永失败、水位停摆。
    // 终止恢复「当页不满 per_page 即最后一页」，并按 id 去重兜住重复的虚拟行。
    #[tokio::test]
    async fn list_projects_stops_on_underfilled_page_and_dedupes() {
        let stub = Stub::new(|_m, u, _b| {
            if u.contains("page=1") {
                ok(&format!("[{},{}]", project_json(3, None), project_json(-2, None)))
            } else {
                ok(&format!("[{}]", project_json(-2, None))) // page=2+ 只有虚拟项目（真实服务器实测）
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let rows = api.list_projects().await.unwrap();
        let mut ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        ids.sort();
        assert_eq!(ids, vec![-2, 3], "虚拟行每页重复，去重后恰两个项目");
        let calls = api.http.calls.lock().unwrap();
        assert_eq!(
            calls.len(),
            1,
            "page=1 只有 2 条 < per_page=50 即最后一页（实际 {} 次请求）",
            calls.len()
        );
    }

    #[tokio::test]
    async fn list_projects_full_page_then_underfill_dedupes_virtual_row() {
        let p1: Vec<String> = (1..=50).map(|i| project_json(i, None)).collect();
        let stub = Stub::new(move |_m, u, _b| {
            if u.contains("page=1") {
                ok(&format!("[{},{}]", p1.join(","), project_json(-2, None)))
            } else {
                ok(&format!("[{}]", project_json(-2, None)))
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let rows = api.list_projects().await.unwrap();
        assert_eq!(rows.len(), 51, "50 真实项目 + 去重后的 -2");
        let calls = api.http.calls.lock().unwrap();
        assert_eq!(calls.len(), 2, "满页翻到 page=2（1 条 < 50）终止");
    }

    fn projects_page(count: i64, parent: Option<i64>) -> String {
        let items: Vec<String> = (1..=count).map(|i| project_json(i, parent)).collect();
        format!("[{}]", items.join(","))
    }

    #[tokio::test]
    async fn list_tasks_paginates_until_short_page() {
        let stub = Stub::new(move |_m, u, _b| {
            if u.contains("page=1") {
                ok(&tasks_page(1..=50, "2026-12-15T00:00:00+08:00"))
            } else if u.contains("page=2") {
                ok(&tasks_page(51..=51, ""))
            } else if u.contains("page=3") {
                ok("[]")
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let rows = api.list_tasks("done = false").await.unwrap();
        assert_eq!(rows.len(), 51);
        assert_eq!(rows[0].id, 1);
        assert_eq!(rows[0].due_date.as_deref(), Some("2026-12-15T00:00:00+08:00"));
        assert_eq!(rows[50].id, 51);
        assert!(rows[50].due_date.is_none()); // null → None
        let calls = api.http.calls.lock().unwrap();
        assert!(calls[0].1.contains("page=1") && calls[0].1.contains("per_page=50"));
        assert!(calls[1].1.contains("page=2"));
        assert!(calls[0].1.contains("filter=done")); // filter 参数在位（URL 编码后）
    }

    // 审查 M2：服务器无视 per_page 定长返回时必须拉全（空页终止 + 页数上限）
    #[tokio::test]
    async fn list_tasks_handles_fixed_size_pages() {
        let stub = Stub::new(move |_m, u, _b| {
            if u.contains("page=1") {
                ok(&tasks_page(1..=25, ""))
            } else if u.contains("page=2") {
                ok(&tasks_page(26..=50, ""))
            } else if u.contains("page=3") {
                ok(&tasks_page(51..=75, ""))
            } else if u.contains("page=4") {
                ok("[]")
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let rows = api.list_tasks("done = false").await.unwrap();
        assert_eq!(rows.len(), 75);
    }

    #[tokio::test]
    async fn list_projects_parses_parent_and_paginates() {
        let stub = Stub::new(|_m, u, _b| {
            if u.contains("page=1") {
                ok(&projects_page(50, Some(2)))
            } else if u.contains("page=2") {
                ok(&format!("[{}]", project_json(51, None)))
            } else if u.contains("page=3") {
                ok("[]")
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let rows = api.list_projects().await.unwrap();
        assert_eq!(rows.len(), 51);
        assert_eq!(rows[0].parent_project_id, Some(2)); // 有父
        assert_eq!(rows[50].parent_project_id, None); // 无父 → None
        assert_eq!(rows[0].title, "p1");
    }
}

// ---------- M2 Task 1: 更新任务端点 ----------

#[cfg(test)]
mod m2_tests {
    use super::tests::{ok, Stub};
    use super::*;

    #[tokio::test]
    async fn update_task_posts_partial_payload_and_parses_row() {
        let stub = Stub::new(|_m, _u, _b| {
            ok(r#"{"id":9,"project_id":3,"title":"B","due_date":"2026-12-20T00:00:00+08:00","done":false,"updated":"2026-12-10T07:00:00Z"}"#)
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let row = api
            .update_task(9, &serde_json::json!({"title": "B"}))
            .await
            .unwrap();
        assert_eq!(row.id, 9);
        assert_eq!(row.title, "B");
        assert_eq!(row.due_date.as_deref(), Some("2026-12-20T00:00:00+08:00"));
        assert!(!row.done);
        let calls = api.http.calls.lock().unwrap();
        assert_eq!(calls[0].0, "POST");
        assert_eq!(calls[0].1, "http://x/api/v1/tasks/9");
        let body: serde_json::Value = serde_json::from_str(calls[0].2.as_ref().unwrap()).unwrap();
        assert_eq!(body, serde_json::json!({"title": "B"}));
    }

    #[tokio::test]
    async fn update_task_accepts_2xx_and_parses_zero_due() {
        let stub = Stub::new(|_m, _u, _b| {
            Some(Resp {
                status: 201,
                body: r#"{"id":9,"project_id":3,"title":"x","due_date":"0001-01-01T00:00:00Z","done":true,"updated":"2026-12-10T07:00:00Z"}"#.to_string(),
            })
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let row = api
            .update_task(9, &serde_json::json!({"done": true}))
            .await
            .unwrap();
        assert!(row.done);
        assert_eq!(row.due_date.as_deref(), Some("0001-01-01T00:00:00Z"));
    }

    #[tokio::test]
    async fn update_task_404_maps_to_api_error() {
        let stub = Stub::new(|_m, _u, _b| Some(Resp { status: 404, body: String::new() }));
        let api = VikunjaApi::new("http://x", "t", stub);
        let err = api
            .update_task(9, &serde_json::json!({"title": "x"}))
            .await
            .unwrap_err();
        assert_eq!(err.status, 404);
    }

    #[tokio::test]
    async fn update_task_401_message_matches_convention() {
        let stub = Stub::new(|_m, _u, _b| Some(Resp { status: 401, body: String::new() }));
        let api = VikunjaApi::new("http://x", "bad", stub);
        let err = api
            .update_task(9, &serde_json::json!({"title": "x"}))
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "Vikunja 认证失败：检查 VIKUNJA_API_TOKEN");
    }
}

// ---------- M2 Task 1: 更新任务端点（POST /api/v1/tasks/{id}，live 已验证部分字段语义） ----------

impl<T: Transport> VikunjaApi<T> {
    // M3.1：删除任务。2xx=已删；404 保留状态码（含义=服务器本无此任务，命令层据此照常清本地）。
    pub async fn delete_task(&self, id: i64) -> Result<(), ApiError> {
        let path = format!("/api/v1/tasks/{id}");
        let resp = self
            .http
            .send("DELETE", &self.url(&path), &self.token, None)
            .await
            .map_err(|e| ApiError { status: 0, message: e })?;
        if !is_success(resp.status) {
            return Err(friendly_error(resp.status, "DELETE", &path, &resp.body));
        }
        Ok(())
    }

    // M3：建项目（含子项目）。顶级 parent_project_id 发 0（服务器顶级即 0——AGENTS.md 实锤）。
    // 探针 3（2026-12-11）：返回 201，回显 id 与 parent_project_id。
    pub async fn create_project(
        &self,
        title: &str,
        parent_project_id: Option<i64>,
    ) -> Result<ProjectRow, ApiError> {
        let path = "/api/v1/projects";
        let body = serde_json::json!({
            "title": title,
            "parent_project_id": parent_project_id.unwrap_or(0),
        })
        .to_string();
        let resp = self
            .http
            .send("PUT", &self.url(path), &self.token, Some(body))
            .await
            .map_err(|e| ApiError { status: 0, message: e })?;
        if !is_success(resp.status) {
            return Err(friendly_error(resp.status, "PUT", path, &resp.body));
        }
        let v: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|e| ApiError { status: 0, message: e.to_string() })?;
        Ok(ProjectRow {
            id: v["id"].as_i64().unwrap_or(0),
            title: v["title"].as_str().unwrap_or_default().to_string(),
            parent_project_id: v["parent_project_id"].as_i64(),
        })
    }

    pub async fn update_task(&self, id: i64, payload: &serde_json::Value) -> Result<TaskRow, ApiError> {
        let path = format!("/api/v1/tasks/{id}");
        let resp = self
            .http
            .send("POST", &self.url(&path), &self.token, Some(payload.to_string()))
            .await
            .map_err(|e| ApiError { status: 0, message: e })?;
        if !is_success(resp.status) {
            return Err(friendly_error(resp.status, "POST", &path, &resp.body));
        }
        let v: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|e| ApiError { status: 0, message: e.to_string() })?;
        Ok(TaskRow {
            id: v["id"].as_i64().unwrap_or(id),
            project_id: v["project_id"].as_i64().unwrap_or(0),
            title: v["title"].as_str().unwrap_or_default().to_string(),
            due_date: v["due_date"].as_str().map(|s| s.to_string()),
            updated: v["updated"].as_str().unwrap_or_default().to_string(),
            done: v["done"].as_bool().unwrap_or(false),
        })
    }
}

// 推送引擎对 api 的最小依赖面（stub 测试实现它；模式同 TaskCreator）
pub trait TaskUpdater {
    fn update_task(
        &self,
        id: i64,
        payload: &serde_json::Value,
    ) -> impl std::future::Future<Output = Result<TaskRow, ApiError>> + Send;
}

impl<T: Transport> TaskUpdater for VikunjaApi<T> {
    fn update_task(
        &self,
        id: i64,
        payload: &serde_json::Value,
    ) -> impl std::future::Future<Output = Result<TaskRow, ApiError>> + Send {
        // 显式调用固有方法，避免与 trait 同名方法歧义
        VikunjaApi::update_task(self, id, payload)
    }
}

impl<V: TaskUpdater + ?Sized> TaskUpdater for Arc<V> {
    fn update_task(
        &self,
        id: i64,
        payload: &serde_json::Value,
    ) -> impl std::future::Future<Output = Result<TaskRow, ApiError>> + Send {
        V::update_task(self.as_ref(), id, payload)
    }
}


#[cfg(test)]
mod fix_tests {
    use super::tests::{ok, Stub};
    use super::*;

    // ---------- Final review C1 修复：get_task ----------

    #[tokio::test]
    async fn get_task_parses_row() {
        let stub = Stub::new(|_m, u, _b| {
            if u.contains("/api/v1/tasks/42") {
                ok(r#"{"id":42,"project_id":3,"title":"服务器新标题","due_date":"2026-12-25T00:00:00+08:00","done":true,"updated":"2026-12-10T09:00:00Z"}"#)
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let row = api.get_task(42).await.unwrap();
        assert_eq!(row.id, 42);
        assert!(row.done);
        assert_eq!(row.title, "服务器新标题");
        let calls = api.http.calls.lock().unwrap();
        assert_eq!(calls[0].0, "GET");
        assert_eq!(calls[0].1, "http://x/api/v1/tasks/42");
    }

    #[tokio::test]
    async fn get_task_404_maps_to_error() {
        let stub = Stub::new(|_m, _u, _b| Some(Resp { status: 404, body: String::new() }));
        let api = VikunjaApi::new("http://x", "t", stub);
        let err = api.get_task(42).await.unwrap_err();
        assert_eq!(err.status, 404);
    }
}

// ---------- Final review C1: 单任务读取（服务器行缺失时取真相） ----------

impl<T: Transport> VikunjaApi<T> {
    pub async fn get_task(&self, id: i64) -> Result<TaskRow, ApiError> {
        let path = format!("/api/v1/tasks/{id}");
        let resp = self
            .http
            .send("GET", &self.url(&path), &self.token, None)
            .await
            .map_err(|e| ApiError { status: 0, message: e })?;
        if !is_success(resp.status) {
            return Err(friendly_error(resp.status, "GET", &path, &resp.body));
        }
        let v: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|e| ApiError { status: 0, message: e.to_string() })?;
        Ok(TaskRow {
            id: v["id"].as_i64().unwrap_or(id),
            project_id: v["project_id"].as_i64().unwrap_or(0),
            title: v["title"].as_str().unwrap_or_default().to_string(),
            due_date: v["due_date"].as_str().map(|s| s.to_string()),
            updated: v["updated"].as_str().unwrap_or_default().to_string(),
            done: v["done"].as_bool().unwrap_or(false),
        })
    }
}

pub trait TaskFetcher {
    fn get_task(&self, id: i64) -> impl std::future::Future<Output = Result<TaskRow, ApiError>> + Send;
}

impl<T: Transport> TaskFetcher for VikunjaApi<T> {
    fn get_task(&self, id: i64) -> impl std::future::Future<Output = Result<TaskRow, ApiError>> + Send {
        VikunjaApi::get_task(self, id)
    }
}

impl<V: TaskFetcher + ?Sized> TaskFetcher for Arc<V> {
    fn get_task(&self, id: i64) -> impl std::future::Future<Output = Result<TaskRow, ApiError>> + Send {
        V::get_task(self.as_ref(), id)
    }
}

// ---------- M3 Task 5: 建项目 ----------

#[cfg(test)]
mod m3_project_tests {
    use super::tests::{ok, Stub};
    use super::*;

    #[tokio::test]
    async fn create_project_puts_title_and_parent() {
        let stub = Stub::new(|_m, _u, _b| ok(r#"{"id":12,"title":"x","parent_project_id":7}"#));
        let api = VikunjaApi::new("http://x", "t", stub);
        let p = api.create_project("x", Some(7)).await.unwrap();
        assert_eq!(p.id, 12);
        assert_eq!(p.title, "x");
        assert_eq!(p.parent_project_id, Some(7));
        let calls = api.http.calls.lock().unwrap();
        assert_eq!(calls[0].0, "PUT");
        assert_eq!(calls[0].1, "http://x/api/v1/projects");
        let body: serde_json::Value = serde_json::from_str(calls[0].2.as_ref().unwrap()).unwrap();
        assert_eq!(body, serde_json::json!({"title": "x", "parent_project_id": 7}));
    }

    // 顶级发 0（服务器顶级项目 parent 即 0——AGENTS.md 实锤；探针 3 回显亦 0）
    #[tokio::test]
    async fn create_project_top_level_sends_zero_parent() {
        let stub = Stub::new(|_m, _u, _b| ok(r#"{"id":12,"title":"x","parent_project_id":0}"#));
        let api = VikunjaApi::new("http://x", "t", stub);
        let p = api.create_project("x", None).await.unwrap();
        assert_eq!(p.parent_project_id, Some(0), "回显 0 原样解析（与 list_projects 同形）");
        let calls = api.http.calls.lock().unwrap();
        let body: serde_json::Value = serde_json::from_str(calls[0].2.as_ref().unwrap()).unwrap();
        assert_eq!(body["parent_project_id"], serde_json::json!(0));
    }

    // 探针 3 实锤：建项目返回 201（2xx 族判定覆盖）
    #[tokio::test]
    async fn create_project_accepts_201() {
        let stub = Stub::new(|_m, _u, _b| {
            Some(Resp { status: 201, body: r#"{"id":9,"title":"vk-local 验收-探针A"}"#.to_string() })
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        let p = api.create_project("vk-local 验收-探针A", None).await.unwrap();
        assert_eq!(p.id, 9);
    }

    #[tokio::test]
    async fn create_project_401_matches_convention() {
        let stub = Stub::new(|_m, _u, _b| Some(Resp { status: 401, body: String::new() }));
        let api = VikunjaApi::new("http://x", "bad", stub);
        let err = api.create_project("x", None).await.unwrap_err();
        assert_eq!(err.to_string(), "Vikunja 认证失败：检查 VIKUNJA_API_TOKEN");
    }

    // ---------- M3.1: 删除任务 ----------

    #[tokio::test]
    async fn delete_task_sends_delete_and_ok_on_2xx() {
        let stub = Stub::new(|_m, u, _b| {
            if u.contains("/api/v1/tasks/42") {
                ok(r#"{"id":42}"#)
            } else {
                None
            }
        });
        let api = VikunjaApi::new("http://x", "t", stub);
        api.delete_task(42).await.unwrap();
        let calls = api.http.calls.lock().unwrap();
        assert_eq!(calls[0].0, "DELETE");
        assert_eq!(calls[0].1, "http://x/api/v1/tasks/42");
        assert!(calls[0].3.contains("t"), "token 在位");
    }

    // 404 保留状态码给命令层裁决（服务器本无此任务 → 本地照样清理），文案走通用句式
    #[tokio::test]
    async fn delete_task_404_keeps_status() {
        let stub = Stub::new(|_m, _u, _b| Some(Resp { status: 404, body: String::new() }));
        let api = VikunjaApi::new("http://x", "t", stub);
        let err = api.delete_task(42).await.unwrap_err();
        assert_eq!(err.status, 404);
    }

    #[tokio::test]
    async fn delete_task_401_matches_convention() {
        let stub = Stub::new(|_m, _u, _b| Some(Resp { status: 401, body: String::new() }));
        let api = VikunjaApi::new("http://x", "bad", stub);
        let err = api.delete_task(42).await.unwrap_err();
        assert_eq!(err.to_string(), "Vikunja 认证失败：检查 VIKUNJA_API_TOKEN");
    }
}
