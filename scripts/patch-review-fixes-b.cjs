// review-fixes part2：push_task_ops 重构（fetcher 行解析 + Superseded + 拒空底）+ is_converged + task_field_value done 校正
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "mirror.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (x) => { console.error("PATCH FAIL: " + x); process.exit(1); };

// 旧 push_task_ops 整体替换
const oldFn = `// 推送一个 task 的幸存 op：POST 前重读 pending（并发 discard 生效）→ 成功删快照 op＋rebase＋行更新
pub async fn push_task_ops<U: crate::api::TaskUpdater>(
    updater: &U,
    mirror: &Mirror,
    task_id: i64,
    edits: &[FieldEdit],
    snapshot_ids: &[i64],
) -> Result<usize, PushErr> {
    let fresh = mirror.pending_ops_for_task(task_id);
    let snap_set: std::collections::HashSet<i64> = snapshot_ids.iter().copied().collect();
    let mut pushed_fields: Vec<&FieldEdit> = Vec::new();
    let mut overrides: Vec<(&str, serde_json::Value)> = Vec::new();
    for fe in edits {
        // 该字段还有任一快照 op 存活才推（期间被 discard 的字段不进载荷）
        let alive = fresh.iter().any(|o| snap_set.contains(&o.id) && o.field == fe.field);
        if !alive {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(&fe.new)
            .unwrap_or(serde_json::Value::String(fe.new.clone()));
        overrides.push((fe.field.as_str(), v));
        pushed_fields.push(fe);
    }
    if pushed_fields.is_empty() {
        return Ok(0);
    }
    // 全三字段载荷（live 验收实锤：省略 due_date = 显式清空）——镜像行值打底，op 值覆盖
    let row = mirror.task_row(task_id);
    let ov = |f: &str| overrides.iter().find(|(k, _)| *k == f).map(|(_, v)| v.clone());`;
const newFn = `// 推送一个 task 的幸存 op：POST 前重读 pending（并发 discard 生效）→ 成功删快照 op＋rebase＋行更新。
// 行解析次序：调用方传入的 fetched（本轮 GET 真相）> 镜像行 > 现场再 GET。
// 镜像行与 fetched 俱缺（孤儿 op，I1）→ 现场裁决，绝不以空底 POST。
pub async fn push_task_ops<U: crate::api::TaskUpdater, F: crate::api::TaskFetcher>(
    updater: &U,
    fetcher: &F,
    mirror: &Mirror,
    task_id: i64,
    edits: &[FieldEdit],
    snapshot_ids: &[i64],
    fetched: Option<crate::api::TaskRow>,
) -> Result<usize, PushErr> {
    let fresh = mirror.pending_ops_for_task(task_id);
    let snap_set: std::collections::HashSet<i64> = snapshot_ids.iter().copied().collect();
    let mut pushed_fields: Vec<&FieldEdit> = Vec::new();
    let mut overrides: Vec<(&str, serde_json::Value)> = Vec::new();
    for fe in edits {
        // 该字段还有任一快照 op 存活才推（期间被 discard 的字段不进载荷）
        let alive = fresh.iter().any(|o| snap_set.contains(&o.id) && o.field == fe.field);
        if !alive {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(&fe.new)
            .unwrap_or(serde_json::Value::String(fe.new.clone()));
        overrides.push((fe.field.as_str(), v));
        pushed_fields.push(fe);
    }
    if pushed_fields.is_empty() {
        return Ok(0);
    }
    // 行真相解析（C1/I1）：fetched > 镜像行 > 现场 GET；全缺 → Gone 清理
    let row = match fetched.or_else(|| mirror.task_row(task_id)) {
        Some(r) => Some(r),
        None => match fetcher.get_task(task_id).await {
            Ok(r) => Some(r),
            Err(e) if e.status == 404 => {
                mirror.delete_task_with_ops(task_id);
                return Err(PushErr::Gone("镜像行缺失且服务器 404".to_string()));
            }
            Err(e) => {
                let msg = e.to_string();
                let ids: Vec<i64> = fresh.iter().filter(|o| snap_set.contains(&o.id)).map(|o| o.id).collect();
                mirror.set_op_errors(&ids, &msg);
                return Err(PushErr::Retry(msg));
            }
        },
    };
    let base_row = row.unwrap();
    // C1：服务器已完成且本次没有撤销 op（done 覆盖）→ title/due 编辑让位，绝不复活
    if base_row.done && !pushed_fields.iter().any(|f| f.field == "done") {
        let ids: Vec<i64> = fresh.iter().filter(|o| snap_set.contains(&o.id)).map(|o| o.id).collect();
        mirror.delete_ops(&ids);
        return Err(PushErr::Superseded(format!(
            "task {} 编辑丢弃：任务已在服务器完成（title/due 保持服务器值）",
            task_id
        )));
    }
    let row_ref = Some(&base_row);
    let ov = |f: &str| overrides.iter().find(|(k, _)| *k == f).map(|(_, v)| v.clone());`;
if (!s.includes(oldFn)) fail("push_fn");
s = s.replace(oldFn, newFn);

// 载荷底的 row 引用改为 base_row
const oldBase = `    payload.insert(
        "title".to_string(),
        ov("title").unwrap_or(serde_json::Value::String(
            row.as_ref().map(|r| r.title.clone()).unwrap_or_default(),
        )),
    );
    payload.insert(
        "due_date".to_string(),
        ov("due_date").unwrap_or_else(|| {
            row.as_ref()
                .and_then(|r| r.due_date.clone())
                .map(serde_json::Value::String)
                .unwrap_or(serde_json::Value::Null)
        }),
    );
    payload.insert(
        "done".to_string(),
        ov("done").unwrap_or(serde_json::Value::Bool(
            row.as_ref().map(|r| r.done).unwrap_or(false),
        )),
    );`;
const newBase = `    payload.insert(
        "title".to_string(),
        ov("title").unwrap_or(serde_json::Value::String(base_row.title.clone())),
    );
    payload.insert(
        "due_date".to_string(),
        ov("due_date").unwrap_or_else(|| {
            base_row
                .due_date
                .clone()
                .map(serde_json::Value::String)
                .unwrap_or(serde_json::Value::Null)
        }),
    );
    payload.insert(
        "done".to_string(),
        ov("done").unwrap_or(serde_json::Value::Bool(base_row.done)),
    );`;
if (!s.includes(oldBase)) fail("payload-base");
s = s.replace(oldBase, newBase);

const oldPayloadLine = `    let resp = match updater.update_task(task_id, &serde_json::Value::Object(payload)).await {`;
if (!s.includes(oldPayloadLine)) fail("post-line");

// PushErr 增加变体
const oldErrEnum = `#[derive(Debug)]
pub enum PushErr {
    Gone(String), // 404：任务已删，op 与镜像行清理
    Retry(String), // 其余失败：op 保留，下轮重试
}`;
const newErrEnum = `#[derive(Debug)]
pub enum PushErr {
    Gone(String), // 404：任务已删，op 与镜像行清理
    Retry(String), // 其余失败：op 保留，下轮重试
    Superseded(String), // 服务器已完成且无撤销 op：编辑让位（C1），行/计数由调用方处理
}`;
if (!s.includes(oldErrEnum)) fail("err-enum");
s = s.replace(oldErrEnum, newErrEnum);

// upsert 成功路径 row_ref 变量原本引用 row——原代码 `std::slice::from_ref(&resp)` 不受影响；
// 删除可能残留的 `let row = mirror.task_row(task_id);` 旧引用已由上方整体替换覆盖。

// is_converged 助手（与 merge_field 规则 2 同一归一，I4）
const anchor = "// new_value 是 JSON：due_date 的服务器值与 JSON 值比较时解码（null → 无日期哨兵）";
if (!s.includes(anchor)) fail("conv-anchor");
const convFn = `// 规则 2 判定（engine 与 merge_field 共用语义）：服务器现值 == 本地新值（due 归一化）
pub fn is_converged(field: &str, new_json: &str, server_now: Option<&str>) -> bool {
    let Some(sn) = server_now else { return false };
    let new_decoded = json_str_or_none(new_json);
    if field == "due_date" {
        norm_due(Some(sn)) == norm_due(new_decoded.as_deref())
    } else {
        new_decoded.as_deref() == Some(sn)
    }
}

${anchor}`;
s = s.replace(anchor, convFn);

// Minor-6（C1 连带校正）：task_field_value done 读实际列值
const oldTfv = `                "done" => {
                    let n: Result<i64, _> = conn.query_row(
                        "SELECT COUNT(*) FROM mirror_tasks WHERE id = ?1",
                        [task_id],
                        |r| r.get(0),
                    );
                    match n {
                        Ok(c) if c > 0 => Some(Some("false".to_string())),
                        _ => None,
                    }
                }`;
const newTfv = `                "done" => {
                    // 读实际 done 列（取消勾选已推送行的 base 必须是 "true"）
                    let v: Result<Option<String>, _> = conn.query_row(
                        "SELECT CASE WHEN done != 0 THEN 'true' ELSE 'false' END FROM mirror_tasks WHERE id = ?1",
                        [task_id],
                        |r| r.get::<_, Option<String>>(0),
                    );
                    match v {
                        Ok(val) => Some(val),
                        Err(_) => None,
                    }
                }`;
if (!s.includes(oldTfv)) fail("tfv");
s = s.replace(oldTfv, newTfv);

fs.writeFileSync(p, s);
console.log("review-fixes part2 applied");
