// Vikunja REST 客户端（语义平移自 src/api.js，精简自 vikunja-pm secretary）。
// M0 需要：解析默认项目 + 建任务。HTTP 走 Transport trait（async，静态泛型分发）
// 以便测试注入 stub；生产实现 ReqwestTransport（15s 超时——网络调用永不无限挂）。

pub const FRIENDLY_401: &str = "Vikunja 认证失败：检查 VIKUNJA_API_TOKEN";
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
    http: T,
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
        if resp.status != 200 {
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
        if resp.status != 200 {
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

    struct Stub {
        routes: Box<dyn Fn(&str, &str, Option<&str>) -> Option<Resp> + Send + Sync>,
        calls: std::sync::Mutex<Vec<(String, String, Option<String>, String)>>, // method,url,body,token
    }

    impl Stub {
        fn new(routes: impl Fn(&str, &str, Option<&str>) -> Option<Resp> + Send + Sync + 'static) -> Self {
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

    fn ok(body: &str) -> Option<Resp> {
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
