// review-fixes part5：fix 块从 skew_tests 移入 push_tests
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "mirror.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (x) => { console.error("PATCH FAIL: " + x); process.exit(1); };

const marker = "    // ---------- Final review 修复轮：C1 / I1 / I4 ----------";
const i = s.indexOf(marker);
if (i < 0) fail("marker");
let block = s.slice(i);           // 含 EOF 的 "}"（原 skew_tests 闭合）
let head = s.slice(0, i);
// 1) head 收尾：闭合 skew_tests
head = head.trimEnd() + "\n}\n";
// 2) block 去掉末尾那个悬挂的 "}"（它原本关 skew_tests；移入 push_tests 后由其原闭合括号关闭）
block = block.replace(/\n}\s*$/, "\n");
// 3) 找 push_tests 的闭合（"}\n\n#[cfg(test)]\nmod skew_tests"）
const pushClose = head.lastIndexOf("}\n\n#[cfg(test)]\nmod skew_tests");
if (pushClose < 0) fail("push-close");
head = head.slice(0, pushClose) + "\n" + block + "\n" + head.slice(pushClose);
fs.writeFileSync(p, head);
console.log("review-fixes part5 applied");
