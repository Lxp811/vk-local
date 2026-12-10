// config.json 读写（语义平移自 main.cjs 的 readConfig/writeConfigFile 与 src/config.js）。
// 键名延续现状 camelCase：baseUrl / token / defaultProjectTitle / outboxDb。
// 读取剥 UTF-8 BOM（Set-Content -Encoding utf8 的历史坑）。

use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::path::Path;

pub const DEFAULT_BASE_URL: &str = "http://100.82.46.2:3456";
pub const DEFAULT_PROJECT_TITLE: &str = "Inbox/Ideas";
const FILE: &str = "config.json";

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub base_url: String,
    pub token: Option<String>,
    pub default_project_title: String,
    pub outbox_db: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            base_url: DEFAULT_BASE_URL.to_string(),
            token: None,
            default_project_title: DEFAULT_PROJECT_TITLE.to_string(),
            outbox_db: None,
        }
    }
}

// 文件缺失 / 坏 JSON → None（首运行状态，由壳层引导设置）
pub fn load(dir: &Path) -> Option<Config> {
    let raw = fs::read_to_string(dir.join(FILE)).ok()?;
    let raw = raw.trim_start_matches('\u{FEFF}');
    serde_json::from_str(raw).ok()
}

// 合并写：patch 只覆盖给出的键，落盘 pretty JSON，父目录不存在则建。
// 语义与 Electron writeConfigFile 等义：默认值由 load 侧兜底，不注入文件——
// 所以合并发生在原始 JSON map 上，不经过填过默认值的 Config。
pub fn save(dir: &Path, patch: &[(String, Value)]) -> Config {
    let _ = fs::create_dir_all(dir);
    let mut merged: serde_json::Map<String, Value> = fs::read_to_string(dir.join(FILE))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(raw.trim_start_matches('\u{FEFF}')).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for (k, v) in patch {
        merged.insert(k.clone(), v.clone());
    }
    let out = Value::Object(merged);
    let _ = fs::write(dir.join(FILE), serde_json::to_string_pretty(&out).unwrap());
    serde_json::from_value(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vk-config-test-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn bom_prefixed_config_loads() {
        let dir = temp_dir("bom");
        // Set-Content -Encoding utf8 写出的历史坑：带 BOM
        fs::write(
            dir.join(FILE),
            "\u{FEFF}{\"baseUrl\":\"http://x\",\"token\":\"t\"}",
        )
        .unwrap();
        let c = load(&dir).expect("BOM 文件应能解析");
        assert_eq!(c.token.as_deref(), Some("t"));
        assert_eq!(c.base_url, "http://x");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_keys_fall_back_to_defaults() {
        let dir = temp_dir("defaults");
        fs::write(dir.join(FILE), "{\"token\":\"t\"}").unwrap();
        let c = load(&dir).unwrap();
        assert_eq!(c.default_project_title, DEFAULT_PROJECT_TITLE);
        assert_eq!(c.base_url, DEFAULT_BASE_URL);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_merges_patch_and_creates_missing_dirs() {
        let dir = temp_dir("save");
        let nested = dir.join("a").join("b"); // 父目录不存在
        let c = save(&nested, &[("token".into(), serde_json::json!("tk"))]);
        assert_eq!(c.token.as_deref(), Some("tk"));
        assert_eq!(c.base_url, DEFAULT_BASE_URL); // 返回值落默认（读取侧兜底）
        // 文件语义与 Electron writeConfigFile 等义：空目录只写 patch 键，默认值不落盘
        let raw = fs::read_to_string(nested.join(FILE)).unwrap();
        let back: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.get("token"), Some(&serde_json::json!("tk")));
        assert!(back.get("baseUrl").is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    // 审查 I6 补测（回归钉，原 JS 用例「只改 token 不丢 baseUrl」的平移）
    #[test]
    fn save_patch_keeps_existing_keys() {
        let dir = temp_dir("merge");
        fs::write(
            dir.join(FILE),
            "{\"baseUrl\":\"http://keep\",\"token\":\"old\"}",
        )
        .unwrap();
        let c = save(&dir, &[("token".into(), serde_json::json!("new"))]);
        assert_eq!(c.token.as_deref(), Some("new"));
        let raw = fs::read_to_string(dir.join(FILE)).unwrap();
        let back: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(back["baseUrl"], "http://keep");
        assert_eq!(back["token"], "new");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_missing_file_returns_none() {
        let dir = temp_dir("none");
        assert!(load(&dir).is_none());
        fs::remove_dir_all(&dir).unwrap();
    }
}
