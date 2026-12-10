// review-fixes part4 v2：测试块并入 push_tests + inc 构造点补字段
const fs = require("fs");
const path = require("path");
const root = path.resolve(__dirname, "..");
let fail = (x) => { console.error("PATCH FAIL: " + x); process.exit(1); };

// api.rs：追加块包 mod（顶层的裸测试块）
let a = fs.readFileSync(path.join(root, "src-tauri/src/api.rs"), "utf8").replace(/\r\n/g, "\n");
if (!a.includes("mod fix_tests")) {
  const apiMarker = "    // ---------- Final review C1 修复：get_task ----------";
  if (!a.includes(apiMarker)) fail("api-marker");
  const apiHeader = "#[cfg(test)]\nmod fix_tests {\n    use super::tests::{ok, Stub};\n    use super::*;\n\n    // ---------- Final review C1 修复：get_task ----------";
  a = a.replace(apiMarker, apiHeader);
  if (!a.endsWith("\n}\n")) {
    a = a.trimEnd() + "\n}\n";
  }
  fs.writeFileSync(path.join(root, "src-tauri/src/api.rs"), a);
  console.log("api wrapped");
}

// mirror.rs：去掉块前 push_tests 的闭括号，EOF 补闭
let m = fs.readFileSync(path.join(root, "src-tauri/src/mirror.rs"), "utf8").replace(/\r\n/g, "\n");
const closeMarker = "}\n\n    // ---------- Final review 修复轮：C1 / I1 / I4 ----------";
if (m.includes(closeMarker)) {
  m = m.replace(closeMarker, "\n    // ---------- Final review 修复轮：C1 / I1 / I4 ----------");
  if (!m.endsWith("\n}\n")) {
    m = m.trimEnd() + "\n}\n";
  }
  console.log("mirror unwrapped-closed");
}
// inc 构造点补 drop_details
const oldInc = `return Ok(SyncOutcome { mode: "inc", upserted: rows.len(), deleted: 0, pushed: 0, push_failed: None, dropped_conflicts: 0, dropped_404: 0 });`;
const newInc = `return Ok(SyncOutcome { mode: "inc", upserted: rows.len(), deleted: 0, pushed: 0, push_failed: None, dropped_conflicts: 0, dropped_404: 0, drop_details: vec![] });`;
if (!m.includes(oldInc)) fail("inc-ctor");
m = m.replace(oldInc, newInc);
fs.writeFileSync(path.join(root, "src-tauri/src/mirror.rs"), m);

console.log("review-fixes part4v2 applied");
