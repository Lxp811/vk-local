// 7c-b：测试块包 mod + 助手 pub(crate)
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "flush.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (m) => { console.error("PATCH FAIL: " + m); process.exit(1); };

const marker = "\n// ---------- M1-minors 7c: flush 本地 id + 直投可测核心 ----------";
if (!s.includes(marker)) fail("marker");
const header = "\n// ---------- M1-minors 7c: flush 本地 id + 直投可测核心 ----------\n\n#[cfg(test)]\nmod minors7c {\n    use super::*;\n    use super::tests::{temp_db, StubApi};\n    use crate::api::ApiError;\n    use crate::outbox::Counts;\n    use std::fs;\n    use std::sync::Mutex;\n";
s = s.replace(marker, header);
if (!s.endsWith("\n}\n")) {
  s = s.trimEnd() + "\n}\n";
}

// tests 模块助手对兄弟模块开放
const ups = [
  ["    fn temp_db(tag: &str)", "    pub(crate) fn temp_db(tag: &str)"],
  ["    struct StubApi {", "    pub(crate) struct StubApi {"],
  ["        behavior: Box<dyn Fn(i64, &str, usize) -> Result<i64, ApiError> + Send + Sync>,",
   "        pub(crate) behavior: Box<dyn Fn(i64, &str, usize) -> Result<i64, ApiError> + Send + Sync>,"],
  ["        created: Mutex<Vec<String>>,", "        pub(crate) created: Mutex<Vec<String>>,"],
  ["        fn ok_all() -> Self {", "        pub(crate) fn ok_all() -> Self {"],
  ["        fn fail_first() -> Self {", "        pub(crate) fn fail_first() -> Self {"],
];
for (const [a, b] of ups) {
  if (!s.includes(a)) fail("helper: " + a.slice(0, 30));
  s = s.replace(a, b);
}

fs.writeFileSync(p, s);
console.log("patch 7c-b applied");
