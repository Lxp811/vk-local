// review-fixes part7：旧直调测试补 fetcher、guard 解引用、inj move
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "mirror.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (x) => { console.error("PATCH FAIL: " + x); process.exit(1); };

const oldEdit = `        let edits = vec![FieldEdit {
            field: "title".into(),
            base: Some("A".into()),
            new: "\\"B\\"".into(),
            ts_unix: NOW,
        }];`;
if (!s.includes(oldEdit)) fail("edits anchor");
const n = s.split(oldEdit).length - 1;
const newEdit = `        let fetcher = StubFetcher::with(|id| Ok(tr(id, "x", "srv", false)));
` + oldEdit;
s = s.split(oldEdit).join(newEdit);

const g = `assert_eq!(fetcher.calls.lock().unwrap(), vec![42], "行缺失必须 GET 服务器真相");`;
if (!s.includes(g)) fail("guard anchor");
s = s.replace(g, `assert_eq!(*fetcher.calls.lock().unwrap(), vec![42], "行缺失必须 GET 服务器真相");`);

const ic = `        inj.close();`;
if (!s.includes(ic)) fail("inj anchor");
s = s.replace(ic, `        // inj 已 move 进 stub 闭包，随进程结束`);

fs.writeFileSync(p, s);
console.log("part7 applied, fetcher defs added x" + n);
