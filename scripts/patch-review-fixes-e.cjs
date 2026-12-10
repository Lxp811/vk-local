// review-fixes part6：fix 块移出 push_task_ops，独立模块化；push_tests 助手 pub(crate)
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "mirror.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (x) => { console.error("PATCH FAIL: " + x); process.exit(1); };

const marker = "    // ---------- Final review 修复轮：C1 / I1 / I4 ----------";
const mi = s.indexOf(marker);
if (mi < 0) fail("marker");
const skewIdx = s.indexOf("\n#[cfg(test)]\nmod skew_tests");
if (skewIdx < 0) fail("skew");

let head = s.slice(0, mi);                 // …Ok(pushed_fields.len())
let inner = s.slice(mi, skewIdx);          // marker…块…"}"(push_task_ops 闭合)
let rest = s.slice(skewIdx);               // "\n#[cfg(test)]\nmod skew_tests…"

// 1) push_task_ops 闭合还原
head = head.trimEnd() + "\n}\n";
// 2) 块内容去掉末尾函数闭合
inner = inner.trimEnd();
if (!inner.endsWith("}")) fail("inner-tail");
inner = inner.slice(0, inner.lastIndexOf("\n")); // 去掉最后一行 "}"
// 3) 独立模块组装
const mod = "\n#[cfg(test)]\nmod review_fix_tests {\n" +
  "    use super::push_tests::{iso, stub_routes, tasks_body, temp, tr, MiniStub, StubUpdater, NOW};\n" +
  "    use crate::api::{ApiError, TaskRow, VikunjaApi};\n" +
  "    use std::sync::Mutex as StdMutex;\n\n" +
  inner + "\n}\n";
s = head + mod + rest;

// 4) push_tests 助手 pub(crate)
const ups = [
  ["    const NOW: i64 = SERVER_UPDATED + 600;", "    pub(crate) const NOW: i64 = SERVER_UPDATED + 600;"],
  ["    fn temp(tag: &str) -> (std::path::PathBuf, Mirror) {", "    pub(crate) fn temp(tag: &str) -> (std::path::PathBuf, Mirror) {"],
  ["    fn tr(id: i64, title: &str, updated: &str, done: bool) -> TaskRow {", "    pub(crate) fn tr(id: i64, title: &str, updated: &str, done: bool) -> TaskRow {"],
  ["    fn iso(ts: i64) -> String {", "    pub(crate) fn iso(ts: i64) -> String {"],
  ["    fn tasks_body(rows: &[TaskRow]) -> String {", "    pub(crate) fn tasks_body(rows: &[TaskRow]) -> String {"],
  ["    fn stub_routes(full_rows: Vec<TaskRow>) -> MiniStub {", "    pub(crate) fn stub_routes(full_rows: Vec<TaskRow>) -> MiniStub {"],
  ["    struct MiniStub {", "    pub(crate) struct MiniStub {"],
  ["        routes: Box<dyn Fn(&str) -> Option<Result<String, u16>> + Send + Sync>,", "        pub(crate) routes: Box<dyn Fn(&str) -> Option<Result<String, u16>> + Send + Sync>,"],
  ["        calls: StdMutex<Vec<String>>,\n    }\n    impl MiniStub {", "        pub(crate) calls: StdMutex<Vec<String>>,\n    }\n    impl MiniStub {"],
  ["        fn new(routes: impl Fn(&str) -> Option<Result<String, u16>> + Send + Sync + 'static) -> Self {\n            MiniStub { routes: Box::new(routes), calls: StdMutex::new(vec![]) }", "        pub(crate) fn new(routes: impl Fn(&str) -> Option<Result<String, u16>> + Send + Sync + 'static) -> Self {\n            MiniStub { routes: Box::new(routes), calls: StdMutex::new(vec![]) }"],
  ["    struct StubUpdater {", "    pub(crate) struct StubUpdater {"],
  ["        behavior: Box<dyn Fn(i64, String) -> Result<TaskRow, ApiError> + Send + Sync>,", "        pub(crate) behavior: Box<dyn Fn(i64, String) -> Result<TaskRow, ApiError> + Send + Sync>,"],
  ["        calls: StdMutex<Vec<(String, String)>>, // (path, body)", "        pub(crate) calls: StdMutex<Vec<(String, String)>>, // (path, body)"],
  ["        fn ok_all() -> Self {", "        pub(crate) fn ok_all() -> Self {"],
  ["        fn custom(b: impl Fn(i64, String) -> Result<TaskRow, ApiError> + Send + Sync + 'static) -> Self {", "        pub(crate) fn custom(b: impl Fn(i64, String) -> Result<TaskRow, ApiError> + Send + Sync + 'static) -> Self {"],
];
for (const [a, b] of ups) {
  if (!s.includes(a)) fail("helper: " + a.slice(0, 40));
  s = s.replace(a, b);
}

fs.writeFileSync(p, s);
console.log("review-fixes part6 applied");
