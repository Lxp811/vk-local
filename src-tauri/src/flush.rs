// 保序补投（语义平移自 src/flush.js）：queue 按 id 升序逐条投递；一条失败即停本轮
// （后面保持原状，下轮从头重试——失败的排在前，顺序语义不破坏）。任何 api 错误都
// 转成 failed 标记，不向外抛。async：reqwest 是异步 API（见 ledger Task 4 裁定）。

use crate::api::TaskCreator;
use crate::outbox::Outbox;

#[derive(Debug, Clone, PartialEq)]
pub struct FlushResult {
    pub flushed: usize,
    pub failed: usize,
    pub stopped: bool,
    pub sent_pairs: Vec<(i64, i64)>, // (本地 outbox id, 服务器 task id)——M1 遗留：结果可对上行
    pub retargeted: Vec<i64>, // M3：404 毒行被重定向到默认项目的本地行 id（lib.rs bootlog）
}

// M3：逐行投递——行自带目标项目（离线录入时所选），NULL=默认项目（旧行兼容）。
// 唯一的停轮例外：目标项目已被服务器删除（404，探针 4 实锤）→ 重定向默认项目，
// 立即重投同一行、本轮继续——毒行不得楔死录入主链路（spec §5.4 Q1 裁定）。
pub async fn flush_once(outbox: &Outbox, api: &impl TaskCreator, default_project_id: i64) -> FlushResult {
    let queue = outbox.queue();
    if queue.is_empty() {
        return FlushResult { flushed: 0, failed: 0, stopped: false, sent_pairs: vec![], retargeted: vec![] };
    }
    let mut flushed = 0usize;
    let mut failed = 0usize;
    let mut sent_pairs = Vec::new();
    let mut retargeted = Vec::new();
    for row in queue {
        let pid = row.project_id.unwrap_or(default_project_id);
        match api.create_task(pid, &row.title).await {
            Ok(server_id) => {
                outbox.mark_sent(row.id);
                sent_pairs.push((row.id, server_id));
                flushed += 1;
            }
            Err(err) if err.status == 404 && row.project_id.is_some() => {
                outbox.clear_project(row.id);
                retargeted.push(row.id);
                match api.create_task(default_project_id, &row.title).await {
                    Ok(server_id) => {
                        outbox.mark_sent(row.id);
                        sent_pairs.push((row.id, server_id));
                        flushed += 1;
                    }
                    Err(retry_err) => {
                        outbox.mark_failed(row.id, &retry_err.message);
                        failed += 1;
                        return FlushResult { flushed, failed, stopped: true, sent_pairs, retargeted };
                    }
                }
            }
            Err(err) => {
                outbox.mark_failed(row.id, &err.message);
                failed += 1;
                return FlushResult { flushed, failed, stopped: true, sent_pairs, retargeted };
            }
        }
    }
    FlushResult { flushed, failed, stopped: false, sent_pairs, retargeted }
}

// 直投核心（quick_add 在线分支）：入队→直投→标记。返回 (本地 id, 模式, 服务器 id, 错误)。
// 抽出为可测单元（M1 遗留：直投失败路径无组件级测试）。
pub async fn capture_direct(
    ob: &Outbox,
    api: &impl TaskCreator,
    project_id: i64,
    title: &str,
) -> (i64, &'static str, Option<i64>, Option<String>) {
    let id = ob.enqueue(title, Some(project_id));
    match api.create_task(project_id, title).await {
        Ok(task_id) => {
            ob.mark_sent(id);
            (id, "sent", Some(task_id), None)
        }
        Err(e) => {
            ob.mark_failed(id, &e.message);
            (id, "queued", None, Some(e.message))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ApiError;
    use crate::outbox::Outbox;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Mutex;

    pub(crate) fn temp_db(tag: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("vk-flush-test-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("outbox.db");
        (dir, path)
    }

    pub(crate) struct StubApi {
        pub(crate) behavior: Box<dyn Fn(i64, &str, usize) -> Result<i64, ApiError> + Send + Sync>,
        pub(crate) created: Mutex<Vec<(i64, String)>>, // (project_id, title)
    }

    impl StubApi {
        pub(crate) fn ok_all() -> Self {
            StubApi {
                behavior: Box::new(|_, _, n| Ok((n + 1) as i64)),
                created: Mutex::new(vec![]),
            }
        }
        pub(crate) fn fail_first() -> Self {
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
        // M3：仅对指定 project_id 返回 404（毒行重定向触发器；探针 4 实锤 404 语义）
        pub(crate) fn fail_404_for(bad_pid: i64) -> Self {
            StubApi {
                behavior: Box::new(move |pid, _, n| {
                    if pid == bad_pid {
                        Err(ApiError { status: 404, message: format!("Vikunja 请求失败 PUT /api/v1/projects/{bad_pid}/tasks -> 404") })
                    } else {
                        Ok((n + 1) as i64)
                    }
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
                c.push((_project_id, title.to_string()));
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
        assert_eq!(r, FlushResult { flushed: 0, failed: 0, stopped: false, sent_pairs: vec![], retargeted: vec![] });
        assert!(api.created.lock().unwrap().is_empty()); // api 不被调用
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[tokio::test]
    async fn two_successes_mark_sent_in_order() {
        let (_dir, path) = temp_db("all-ok");
        let ob = Outbox::open(&path).unwrap();
        ob.enqueue("a", None);
        ob.enqueue("b", None);
        let api = StubApi::ok_all();
        let r = flush_once(&ob, &api, 3).await;
        assert_eq!(r.flushed, 2);
        assert_eq!(*api.created.lock().unwrap(), vec![(3, "a".to_string()), (3, "b".to_string())]); // 保序且都投默认项目 3
        assert_eq!(ob.counts(), crate::outbox::Counts { queue: 0, sent: 2, failed: 0 });
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[tokio::test]
    async fn first_failure_stops_round_keeps_rest_pending() {
        let (_dir, path) = temp_db("stop");
        let ob = Outbox::open(&path).unwrap();
        ob.enqueue("会炸的", None);
        ob.enqueue("后面的", None);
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
        ob.enqueue("x", None);
        let api = StubApi::fail_401();
        let r = flush_once(&ob, &api, 3).await; // 不外抛
        assert_eq!(r.failed, 1);
        let q = ob.queue();
        assert!(q[0].error.as_deref().unwrap().contains("VIKUNJA_API_TOKEN"));
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    // ---------- M3 Task 3: 逐行投递＋404 重定向 ----------

    #[tokio::test]
    async fn null_row_flushes_to_default() {
        let (_dir, path) = temp_db("nullrow");
        let ob = Outbox::open(&path).unwrap();
        ob.enqueue("旧行", None);
        let api = StubApi::ok_all();
        let r = flush_once(&ob, &api, 3).await;
        assert_eq!(r.flushed, 1);
        assert_eq!(*api.created.lock().unwrap(), vec![(3, "旧行".to_string())]);
        assert!(r.retargeted.is_empty());
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[tokio::test]
    async fn row_with_project_flushes_to_it() {
        let (_dir, path) = temp_db("pidrow");
        let ob = Outbox::open(&path).unwrap();
        ob.enqueue("换目标的", Some(9));
        let api = StubApi::ok_all();
        let r = flush_once(&ob, &api, 3).await;
        assert_eq!(r.flushed, 1);
        assert_eq!(*api.created.lock().unwrap(), vec![(9, "换目标的".to_string())]);
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    // Review Focus 4：毒行 404 → 重定向默认项目＋本轮继续，绝不楔死队列
    #[tokio::test]
    async fn project_404_retargets_to_default_and_continues() {
        let (_dir, path) = temp_db("retarget");
        let ob = Outbox::open(&path).unwrap();
        let poisoned = ob.enqueue("毒行", Some(9)); // 目标项目已被服务器删除
        ob.enqueue("后续录入", None);
        let api = StubApi::fail_404_for(9);
        let r = flush_once(&ob, &api, 3).await;
        assert_eq!(r.flushed, 2, "毒行重定向后与后续行都投出");
        assert_eq!(r.failed, 0);
        assert!(!r.stopped);
        assert_eq!(r.retargeted, vec![poisoned]);
        let calls = api.created.lock().unwrap();
        assert_eq!(calls.len(), 3, "毒行先试 9（404）再试 3，后续行试 3");
        assert_eq!(calls[0], (9, "毒行".to_string()));
        assert_eq!(calls[1], (3, "毒行".to_string()));
        assert_eq!(calls[2], (3, "后续录入".to_string()));
        drop(calls);
        assert_eq!(ob.counts(), crate::outbox::Counts { queue: 0, sent: 2, failed: 0 });
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }

    #[tokio::test]
    async fn non_404_failure_stops_round_unchanged() {
        let (_dir, path) = temp_db("non404stop");
        let ob = Outbox::open(&path).unwrap();
        ob.enqueue("毒行", Some(9));
        ob.enqueue("后续", None);
        let api = StubApi::fail_401(); // 非 404：不做重定向，停轮语义与旧一致
        let r = flush_once(&ob, &api, 3).await;
        assert_eq!(r.flushed, 0);
        assert_eq!(r.failed, 1);
        assert!(r.stopped);
        assert!(r.retargeted.is_empty(), "非 404 不重定向");
        let q = ob.queue();
        assert_eq!(q.len(), 2, "后续行保持 pending");
        ob.close();
        fs::remove_dir_all(&_dir).unwrap();
    }
}

// ---------- M1-minors 7c: flush 本地 id + 直投可测核心 ----------

#[cfg(test)]
mod minors7c {
    use super::*;
    use super::tests::{temp_db, StubApi};
    use crate::api::ApiError;
    use crate::outbox::Counts;
    use std::fs;
    use std::sync::Mutex;


#[tokio::test]
async fn flush_result_reports_local_server_pairs() {
    let (_dir, path) = temp_db("pairs");
    let ob = Outbox::open(&path).unwrap();
    let a = ob.enqueue("第一条", None);
    let b = ob.enqueue("第二条", None);
    let counter = std::sync::atomic::AtomicUsize::new(0);
    let api = StubApi {
        behavior: Box::new(move |_, _, _| {
            let n = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            Ok(100 + n as i64)
        }),
        created: Mutex::new(vec![]),
    };
    let r = flush_once(&ob, &api, 3).await;
    assert_eq!(r.sent_pairs, vec![(a, 101), (b, 102)], "按序报告 (local, server) 对");
    assert_eq!(r.flushed, 2);
    ob.close();
    fs::remove_dir_all(&_dir).unwrap();
}

#[tokio::test]
async fn flush_failure_keeps_pairs_empty_but_prior_pairs_kept() {
    let (_dir, path) = temp_db("pairsfail");
    let ob = Outbox::open(&path).unwrap();
    ob.enqueue("会炸的", None);
    ob.enqueue("第二条", None);
    let api = StubApi::fail_first();
    let r = flush_once(&ob, &api, 3).await;
    assert_eq!(r.flushed, 0);
    assert_eq!(r.failed, 1);
    assert!(r.sent_pairs.is_empty(), "失败轮无成功对");
    ob.close();
    fs::remove_dir_all(&_dir).unwrap();
}

#[tokio::test]
async fn capture_direct_sent_marks_sent_with_ids() {
    let (_dir, path) = temp_db("direct-ok");
    let ob = Outbox::open(&path).unwrap();
    let api = StubApi::ok_all();
    let (id, mode, task_id, err) = capture_direct(&ob, &api, 3, "直投成功").await;
    assert_eq!(mode, "sent");
    assert_eq!(task_id, Some(1));
    assert!(err.is_none());
    assert_eq!(ob.counts(), Counts { queue: 0, sent: 1, failed: 0 });
    assert!(id > 0);
    ob.close();
    fs::remove_dir_all(&_dir).unwrap();
}

#[tokio::test]
async fn capture_direct_failure_marks_failed_and_stays_queued() {
    let (_dir, path) = temp_db("direct-fail");
    let ob = Outbox::open(&path).unwrap();
    let api = StubApi {
        behavior: Box::new(|_, _, _| Err(ApiError { status: 500, message: "网络炸了".into() })),
        created: Mutex::new(vec![]),
    };
    let (_id, mode, task_id, err) = capture_direct(&ob, &api, 3, "直投失败").await;
    assert_eq!(mode, "queued");
    assert_eq!(task_id, None);
    assert_eq!(err.as_deref(), Some("网络炸了"));
    let q = ob.queue();
    assert_eq!(q.len(), 1, "失败任务留在队列");
    assert_eq!(q[0].status, "failed");
    ob.close();
    fs::remove_dir_all(&_dir).unwrap();
}
}
