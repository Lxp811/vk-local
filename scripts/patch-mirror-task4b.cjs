// Task 4b：PushErr Debug + ViewRow.updated
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "mirror.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (m) => { console.error("PATCH FAIL: " + m); process.exit(1); };

if (!s.includes("pub enum PushErr {")) fail("pusherr-missing");
s = s.replace("pub enum PushErr {", "#[derive(Debug)]\npub enum PushErr {");

const oldStruct = `    pub done: bool,
    pub edited: bool,
    pub done_pending: bool,
}`;
const newStruct = `    pub done: bool,
    pub updated: String,
    pub edited: bool,
    pub done_pending: bool,
}`;
if (!s.includes(oldStruct)) fail("viewrow");
s = s.replace(oldStruct, newStruct);

const oldSel = `"SELECT t.id, t.project_id, t.title, t.due_date, p.title, t.done
                 FROM mirror_tasks t LEFT JOIN mirror_projects p ON p.id = t.project_id",`;
const newSel = `"SELECT t.id, t.project_id, t.title, t.due_date, p.title, t.done, t.updated
                 FROM mirror_tasks t LEFT JOIN mirror_projects p ON p.id = t.project_id",`;
if (!s.includes(oldSel)) fail("select");
s = s.replace(oldSel, newSel);

const oldMap = `                        done: r.get::<_, i64>(5)? != 0,
                        edited: false,
                        done_pending: false,`;
const newMap = `                        done: r.get::<_, i64>(5)? != 0,
                        updated: r.get(6)?,
                        edited: false,
                        done_pending: false,`;
if (!s.includes(oldMap)) fail("querymap");
s = s.replace(oldMap, newMap);

fs.writeFileSync(p, s);
console.log("patch 4b applied");
