// Task 8 验收发现修复：①合并时钟偏差容忍窗 ②推送载荷全三字段（镜像行+op 覆盖）
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "mirror.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (m) => { console.error("PATCH FAIL: " + m); process.exit(1); };

// ① 偏差容忍：本地 ts +2s ≥ server updated → 本地胜（单机 NTP 偏差实测实锤）
const oldCmp = `    if ts_unix >= server_updated_unix {
        MergeVerdict::Keep
    } else {
        MergeVerdict::Drop
    }
}`;
const newCmp = `    // 时钟偏差容忍（验收实锤：NAS 时钟略快导致本地新编辑被判负）：
    // 本地 ts +2s 之内视同平手，归本地（用户意图优先）
    const SKEW_TOLERANCE_S: i64 = 2;
    if ts_unix + SKEW_TOLERANCE_S >= server_updated_unix {
        MergeVerdict::Keep
    } else {
        MergeVerdict::Drop
    }
}`;
if (!s.includes(oldCmp)) fail("merge-cmp");
s = s.replace(oldCmp, newCmp);

// ② Mirror::task_row 供载荷取镜像现值
const anchor = "    // 编辑录入用：读镜像行现值（base）。done 恒 \"false\"（只镜像 done=false）。";
if (!s.includes(anchor)) fail("taskrow-anchor");
const taskRowFn = `    // 推送载荷用：读整行镜像值（TaskRow 形状）
    pub fn task_row(&self, id: i64) -> Option<crate::api::TaskRow> {
        with_conn!(self, conn, {
            conn.query_row(
                "SELECT id, project_id, title, due_date, updated, done FROM mirror_tasks WHERE id = ?1",
                [id],
                |r| {
                    Ok(crate::api::TaskRow {
                        id: r.get(0)?,
                        project_id: r.get(1)?,
                        title: r.get(2)?,
                        due_date: r.get(3)?,
                        updated: r.get(4)?,
                        done: r.get::<_, i64>(5)? != 0,
                    })
                },
            )
            .ok()
        })
    }

${anchor}`;
s = s.replace(anchor, taskRowFn);

// ③ push_task_ops：全三字段载荷（镜像行值 + op 覆盖）
const oldPayload = `    let fresh = mirror.pending_ops_for_task(task_id);
    let snap_set: std::collections::HashSet<i64> = snapshot_ids.iter().copied().collect();
    let mut payload = serde_json::Map::new();
    let mut pushed_fields: Vec<&FieldEdit> = Vec::new();
    for fe in edits {
        // 该字段还有任一快照 op 存活才推（期间被 discard 的字段不进载荷）
        let alive = fresh.iter().any(|o| snap_set.contains(&o.id) && o.field == fe.field);
        if !alive {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(&fe.new)
            .unwrap_or(serde_json::Value::String(fe.new.clone()));
        payload.insert(fe.field.clone(), v);
        pushed_fields.push(fe);
    }
    if payload.is_empty() {
        return Ok(0);
    }`;
const newPayload = `    let fresh = mirror.pending_ops_for_task(task_id);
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
    let ov = |f: &str| overrides.iter().find(|(k, _)| *k == f).map(|(_, v)| v.clone());
    let mut payload = serde_json::Map::new();
    payload.insert(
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
if (!s.includes(oldPayload)) fail("payload");
s = s.replace(oldPayload, newPayload);

fs.writeFileSync(p, s);
console.log("patch task8-fixes applied");
