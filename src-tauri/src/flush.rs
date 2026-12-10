// 保序补投（语义平移自 src/flush.js）：queue 按 id 升序逐条投递；一条失败即停本轮
// （后面保持原状，下轮从头重试——失败的排在前，顺序语义不破坏）。任何 api 错误都
// 转成 failed 标记，不向外抛。async：reqwest 是异步 API（见 ledger Task 4 裁定）。

use crate::api::TaskCreator;
use crate::outbox::Outbox;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlushResult {
    pub flushed: usize,
    pub failed: usize,
    pub stopped: bool,
}

pub async fn flush_once(outbox: &Outbox, api: &impl TaskCreator, project_id: i64) -> FlushResult {
    let queue = outbox.queue();
    if queue.is_empty() {
        return FlushResult { flushed: 0, failed: 0, stopped: false };
    }
    let mut flushed = 0usize;
    let mut failed = 0usize;
    for row in queue {
        match api.create_task(project_id, &row.title).await {
            Ok(_) => {
                outbox.mark_sent(row.id);
                flushed += 1;
            }
            Err(err) => {
                outbox.mark_failed(row.id, &err.message);
                failed += 1;
                return FlushResult { flushed, failed, stopped: true };
            }
        }
    }
    FlushResult { flushed, failed, stopped: false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ApiError;
    use crate::outbox::Outbox;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Mutex;

    fn temp_db(tag: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("vk-flush-test-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("outbox.db");
        (dir, path)
    }

    struct StubApi {
        behavior: Box<dyn Fn(i64, &str, usize) -> Result<i64, ApiError> + Send + Sync>,
        created: Mutex<Vec<String>>,
    }

    impl StubApi {
        fn ok_all() -> Self {
            StubApi {
                behavior: Box::new(|_, _, n| Ok((n + 1) as i64)),
                created: Mutex::new(vec![]),
            }
        }
        fn fail_first() -> Self {
            StubApi {
                behavior: Box::new(|_, _, n| {
                    if n == 0 {
                        Err(ApiError { status: 500, message: "boom".into() })
                    } else {
                        Ok((n + 1) as i64)
                    }
                }),
                created: Mutex::new(vec![]),
            }
        }
        fn fail_401() -> Self {
            StubApi {
                behavior: Box::new(|_, _, _| {
                    Err(ApiError { status: 401, message: "Vikunja 认证失败：检查 VIKUNJA_API_TOKEN".into() })
                }),
                created: Mutex::new(vec![]),
            }
        }
    }

    impl TaskCreator for StubApi {
        fn create_task(
            &self,
            _project_id: i64,
            title: &str,
        ) -> impl std::future::Future<Output = Result<i64, ApiError>> + Send {
            let n = {
                let mut c = self.created.lock().unwrap();
                c.push(title.to_string());
                c.len() - 1
            };
            let result = (self.behavior)(_project_id, title, n);
            std::future::ready(result)
        }
    }

    // 断言平移自 test/flush.test.mjs
    #[tokio::test]
    async fn empty_queue_flushes_nothing_and_api_not_called() {
        let (_dir, path) = temp_db("empty");
        let ob = Outbox::open(&path).unwrap();
        let api = StubApi::ok_all();
        let r = flush_once(&ob, &api, 3).await;
        assert_eq!(r, FlushResult { flushed: 0, failed: 0, stopped: false });
        assert!(api.created.lock().unwrap().is_empty()); // api 不被调用
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[tokio::test]
    async fn two_successes_mark_sent_in_order() {
        let (_dir, path) = temp_db("all-ok");
        let ob = Outbox::open(&path).unwrap();
        ob.enqueue("a");
        ob.enqueue("b");
        let api = StubApi::ok_all();
        let r = flush_once(&ob, &api, 3).await;
        assert_eq!(r.flushed, 2);
        assert_eq!(*api.created.lock().unwrap(), vec!["a".to_string(), "b".to_string()]); // 保序
        assert_eq!(ob.counts(), crate::outbox::Counts { queue: 0, sent: 2, failed: 0 });
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[tokio::test]
    async fn first_failure_stops_round_keeps_rest_pending() {
        let (_dir, path) = temp_db("stop");
        let ob = Outbox::open(&path).unwrap();
        ob.enqueue("会炸的");
        ob.enqueue("后面的");
        let api = StubApi::fail_first();
        let r = flush_once(&ob, &api, 3).await;
        assert_eq!(r.flushed, 0);
        assert_eq!(r.failed, 1);
        assert!(r.stopped);
        let q = ob.queue();
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].status, "failed");
        assert!(q[0].error.as_deref().unwrap().contains("boom"));
        assert_eq!(q[1].status, "pending"); // 保持原状
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[tokio::test]
    async fn unauthorized_lands_in_error_field_not_propagated() {
        let (_dir, path) = temp_db("401");
        let ob = Outbox::open(&path).unwrap();
        ob.enqueue("x");
        let api = StubApi::fail_401();
        let r = flush_once(&ob, &api, 3).await; // 不外抛
        assert_eq!(r.failed, 1);
        let q = ob.queue();
        assert!(q[0].error.as_deref().unwrap().contains("VIKUNJA_API_TOKEN"));
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }
}
