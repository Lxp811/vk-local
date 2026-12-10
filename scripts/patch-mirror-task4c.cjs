// Task 4c：merge_field 规则2 在解码空间比较（new_value 是 JSON）
const fs = require("fs");
const path = require("path");
const p = path.resolve(__dirname, "..", "src-tauri", "src", "mirror.rs");
let s = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
let fail = (m) => { console.error("PATCH FAIL: " + m); process.exit(1); };

const oldFn = `    let Some(s) = server_now else {
        return MergeVerdict::Keep;
    };
    let eq = if field == "due_date" {
        norm_due(base) == norm_due(Some(s))
    } else {
        base == Some(s)
    };
    if eq {
        return MergeVerdict::Keep; // 远端没动 → 推本地
    }
    let s_eq_new = if field == "due_date" {
        norm_due(Some(s)) == norm_due(json_str_or_none(new).as_deref())
    } else {
        s == new
    };
    if s_eq_new {
        return MergeVerdict::Drop; // 远端已收敛
    }`;
const newFn = `    let Some(s) = server_now else {
        return MergeVerdict::Keep;
    };
    // new_value 是 JSON 编码：统一解码到裸值空间再与服务器值比较
    let new_decoded = json_str_or_none(new);
    let eq_base = if field == "due_date" {
        norm_due(base) == norm_due(Some(s))
    } else {
        base == Some(s)
    };
    if eq_base {
        return MergeVerdict::Keep; // 远端没动 → 推本地
    }
    let s_eq_new = if field == "due_date" {
        norm_due(Some(s)) == norm_due(new_decoded.as_deref())
    } else {
        new_decoded.as_deref() == Some(s)
    };
    if s_eq_new {
        return MergeVerdict::Drop; // 远端已收敛
    }`;
if (!s.includes(oldFn)) fail("merge_field");
s = s.replace(oldFn, newFn);

fs.writeFileSync(p, s);
console.log("patch 4c applied");
