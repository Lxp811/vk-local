// review-fixes part8：inj 用 Arc，闭包用克隆，测试末尾正常 close
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "mirror.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (x) => { console.error("PATCH FAIL: " + x); process.exit(1); };

const a = `        let inj = Mirror::open(&db_path).unwrap(); // 第二连接：模拟 UI 线程轮内入队`;
if (!s.includes(a)) fail("decl");
s = s.replace(a, `        let inj = std::sync::Arc::new(Mirror::open(&db_path).unwrap()); // 第二连接：模拟 UI 线程轮内入队`);

const b = `        let stub = MiniStub::new(move |u| {`;
if (!s.includes(b)) fail("stub");
s = s.replace(b, `        let inj2 = std::sync::Arc::clone(&inj);
        let stub = MiniStub::new(move |u| {`);

const c = `let _ = inj.enqueue_edit(42, "title", Some("写周报"), "\\"v2\\"", "2026-12-10T09:00:00Z");`;
if (!s.includes(c)) fail("enqueue");
s = s.replace(c, `let _ = inj2.enqueue_edit(42, "title", Some("写周报"), "\\"v2\\"", "2026-12-10T09:00:00Z");`);

const d = `        // inj 已 move 进 stub 闭包，随进程结束`;
if (!s.includes(d)) fail("close");
s = s.replace(d, `        inj.close();`);

fs.writeFileSync(p, s);
console.log("part8 applied");
