use std::path::{Path, PathBuf};

pub fn repo_root() -> PathBuf {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    loop {
        if dir.join("llmanspec").is_dir() {
            return dir;
        }
        assert!(dir.pop(), "找不到含 llmanspec/ 的仓库根");
    }
}

pub fn spec_path(capability: &str) -> PathBuf {
    repo_root()
        .join("llmanspec/specs")
        .join(capability)
        .join(format!("{capability}.feature"))
}

#[derive(Debug, Clone)]
pub struct OutlineTable {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub has_steps: bool,
}

impl OutlineTable {
    pub fn cell<'a>(&self, row: &'a [String], column: &str) -> &'a str {
        let idx = self
            .columns
            .iter()
            .position(|c| c == column)
            .unwrap_or_else(|| panic!("表头缺列 {column}: {:?}", self.columns));
        row.get(idx)
            .map(String::as_str)
            .unwrap_or_else(|| panic!("行缺第 {idx} 列: {row:?}"))
    }
}

fn feature_language(path: &Path) -> &'static str {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("读取 {} 失败: {e}", path.display()));
    for line in text.lines().take(5) {
        if let Some(lang) = line.trim().strip_prefix("# language:") {
            let lang = lang.trim();
            return if lang.starts_with("en") {
                "en"
            } else {
                "zh-CN"
            };
        }
    }
    "zh-CN"
}

pub fn read_outline(path: &Path, outline: &str) -> OutlineTable {
    let env = gherkin::GherkinEnv::new(feature_language(path))
        .unwrap_or_else(|e| panic!("gherkin 语言 {} 不可用: {e}", path.display()));
    let feature = gherkin::Feature::parse_path(path, env)
        .unwrap_or_else(|e| panic!("解析 {} 失败: {e}", path.display()));
    let scenario = feature
        .scenarios
        .iter()
        .find(|s| s.name == outline)
        .unwrap_or_else(|| panic!("{} 缺场景大纲 {outline}", path.display()));
    let table = scenario
        .examples
        .first()
        .and_then(|examples| examples.table.as_ref())
        .unwrap_or_else(|| panic!("{} 的 {outline} 缺例子表", path.display()));
    let columns: Vec<String> = table
        .rows
        .first()
        .unwrap_or_else(|| panic!("{} 的 {outline} 例子表为空", path.display()))
        .iter()
        .map(|c| c.trim().to_string())
        .collect();
    let rows: Vec<Vec<String>> = table
        .rows
        .iter()
        .skip(1)
        .map(|row| row.iter().map(|c| c.trim().to_string()).collect())
        .collect();
    assert!(
        !rows.is_empty(),
        "{} 的 {outline} 例子表无数据行",
        path.display()
    );
    OutlineTable {
        columns,
        rows,
        has_steps: !scenario.steps.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_domain_outline_with_steps() {
        let table = read_outline(&spec_path("agent-runtime"), "阶段转换矩阵");
        assert!(table.has_steps, "阶段转换矩阵 须是带步骤的领域大纲");
        assert_eq!(table.columns, vec!["当前", "触发", "目标", "条件"]);
        assert!(table.rows.len() >= 2);
    }

    #[test]
    fn reads_zero_step_outline_examples() {
        let table = read_outline(&spec_path("agent-runtime"), "中止处理推进");
        assert!(!table.has_steps, "中止处理推进 是 0 步导航图");
        assert_eq!(table.columns, vec!["当前步骤", "分支", "下一步", "条件"]);
        assert!(!table.rows.is_empty(), "0 步大纲的 例子: 仍须可见");
    }
}
