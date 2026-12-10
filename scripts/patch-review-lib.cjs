// review-fixes part3：lib.rs sync_mirror 五参 + drop_details 逐行 bootlog
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "lib.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (x) => { console.error("PATCH FAIL: " + x); process.exit(1); };

const oldCall = `    match mirror::sync_once(api.as_ref(), api.as_ref(), mirror.as_ref(), now).await {`;
const newCall = `    match mirror::sync_once(api.as_ref(), api.as_ref(), api.as_ref(), mirror.as_ref(), now).await {`;
if (!s.includes(oldCall)) fail("call");
s = s.replace(oldCall, newCall);

const oldLog = `                if outcome.dropped_404 > 0 {
                    boot_log(&d, &format!("mirror dropped {} edit(s) for tasks deleted on server (404)", outcome.dropped_404));
                }`;
const newLog = `                if outcome.dropped_404 > 0 {
                    boot_log(&d, &format!("mirror dropped {} edit(s) for tasks deleted on server (404)", outcome.dropped_404));
                }
                for line in &outcome.drop_details {
                    boot_log(&d, &format!("mirror edit dropped: {line}"));
                }`;
if (!s.includes(oldLog)) fail("log");
s = s.replace(oldLog, newLog);

fs.writeFileSync(p, s);
console.log("review-fixes part3 applied");
