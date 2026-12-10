// dropped_404 计数 + lib.rs bootlog
const fs = require("fs");
const path = require("path");
const root = path.resolve(__dirname, "..");

let m = fs.readFileSync(path.join(root, "src-tauri/src/mirror.rs"), "utf8").replace(/\r\n/g, "\n");
let fail = (x) => { console.error("PATCH FAIL: " + x); process.exit(1); };

const oldS = `    pub pushed: usize,
    pub push_failed: Option<String>,
    pub dropped_conflicts: usize,
}`;
const newS = `    pub pushed: usize,
    pub push_failed: Option<String>,
    pub dropped_conflicts: usize,
    pub dropped_404: usize,
}`;
if (!m.includes(oldS)) fail("outcome");
m = m.split(oldS).join(newS);

// 三处构造点补零值
m = m.replace(
  `return Ok(SyncOutcome { mode: "inc", upserted: rows.len(), deleted: 0, pushed: 0, push_failed: None, dropped_conflicts: 0 });`,
  `return Ok(SyncOutcome { mode: "inc", upserted: rows.len(), deleted: 0, pushed: 0, push_failed: None, dropped_conflicts: 0, dropped_404: 0 });`
);
m = m.replace(
  `Ok(SyncOutcome { mode: "full", upserted: rows.len(), deleted, pushed: 0, push_failed: None, dropped_conflicts: 0 })`,
  `Ok(SyncOutcome { mode: "full", upserted: rows.len(), deleted, pushed: 0, push_failed: None, dropped_conflicts: 0, dropped_404: 0 })`
);
const oldM2 = `        dropped_conflicts,
    })`;
const newM2 = `        dropped_conflicts,
        dropped_404,
    })`;
if (!m.includes(oldM2)) fail("m2-outcome");
m = m.replace(oldM2, newM2);

const oldErr = `            Err(PushErr::Gone(msg)) => {
                eprintln!("[vk-local] push 404: task {} 已删除，op 与镜像行清理（{msg}）", g.task_id);
            }`;
const newErr = `            Err(PushErr::Gone(msg)) => {
                dropped_404 += 1;
                eprintln!("[vk-local] push 404: task {} 已删除，op 与镜像行清理（{msg}）", g.task_id);
            }`;
if (!m.includes(oldErr)) fail("gone-arm");
m = m.replace(oldErr, newErr);
const oldDecl = `    let mut dropped_conflicts = 0usize;`;
const newDecl = `    let mut dropped_conflicts = 0usize;
    let mut dropped_404 = 0usize;`;
if (!m.includes(oldDecl)) fail("decl");
m = m.replace(oldDecl, newDecl);

fs.writeFileSync(path.join(root, "src-tauri/src/mirror.rs"), m);

let s = fs.readFileSync(path.join(root, "src-tauri/src/lib.rs"), "utf8").replace(/\r\n/g, "\n");
const oldLog = `                if outcome.dropped_conflicts > 0 {
                    boot_log(&d, &format!("mirror dropped {} conflicting edit(s) (server newer)", outcome.dropped_conflicts));
                }`;
const newLog = `                if outcome.dropped_conflicts > 0 {
                    boot_log(&d, &format!("mirror dropped {} conflicting edit(s) (server newer)", outcome.dropped_conflicts));
                }
                if outcome.dropped_404 > 0 {
                    boot_log(&d, &format!("mirror dropped {} edit(s) for tasks deleted on server (404)", outcome.dropped_404));
                }`;
if (!s.includes(oldLog)) fail("lib-log");
s = s.replace(oldLog, newLog);
fs.writeFileSync(path.join(root, "src-tauri/src/lib.rs"), s);
console.log("patch 404-count applied");
