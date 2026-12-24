//! `$skill` 渐进式披露传感器：极简目录索引 + 命中触发时的尾部按需读取指引。

use crate::assembly::HostError;
use crate::protocol::SkillSummary;
use crate::sensors::envelope::{
    ContextDeltaEnvelope, ContextSensor, DeltaAction, SensorContext, previous_context_delta,
};
use crate::skills::{discover_skills, parse_skill_triggers};
use async_trait::async_trait;
use std::path::PathBuf;

/// 技能目录索引的字节硬顶。
pub const SKILL_INDEX_MAX_BYTES: usize = 4 * 1024;
/// 技能目录索引的 `context.delta` 键。
pub const SKILL_INDEX_KEY: &str = "skill_index";
/// 目录索引扩展事实类型。
pub const SKILL_INDEX_EXT_TYPE: &str = "skill_index";
/// 触发词扩展事实类型。
pub const SKILL_TRIGGER_EXT_TYPE: &str = "skill_trigger";

/// 仅注入技能名称与单行描述的目录索引传感器。
pub struct SkillIndexSensor {
    home_dir: Option<PathBuf>,
}

impl SkillIndexSensor {
    /// 以显式用户主目录构造传感器（测试可注入临时目录）。
    pub fn with_home_dir(home_dir: Option<PathBuf>) -> Self {
        Self { home_dir }
    }

    /// 从进程环境解析用户主目录。
    pub fn from_env() -> Self {
        Self {
            home_dir: std::env::var_os("HOME").map(PathBuf::from),
        }
    }

    /// 构造目录索引正文，总字节硬顶 `SKILL_INDEX_MAX_BYTES`。
    pub fn render_index(skills: &[SkillSummary]) -> String {
        let header = "Available skills (invoke with $name; read SKILL.md on demand):\n";
        if skills.is_empty() {
            return String::new();
        }
        let mut rendered = String::from(header);
        for skill in skills {
            let line = format!("- ${}: {}\n", skill.name, skill.description);
            if rendered.len() + line.len() > SKILL_INDEX_MAX_BYTES {
                break;
            }
            rendered.push_str(&line);
        }
        if rendered.len() > SKILL_INDEX_MAX_BYTES {
            let mut end = SKILL_INDEX_MAX_BYTES;
            while end > 0 && !rendered.is_char_boundary(end) {
                end -= 1;
            }
            rendered.truncate(end);
        }
        rendered
    }
}

impl Default for SkillIndexSensor {
    fn default() -> Self {
        Self::from_env()
    }
}

#[async_trait]
impl ContextSensor for SkillIndexSensor {
    fn id(&self) -> &str {
        SKILL_INDEX_EXT_TYPE
    }

    async fn sample(
        &self,
        ctx: &SensorContext<'_>,
    ) -> Result<Vec<ContextDeltaEnvelope>, HostError> {
        let skills = discover_skills(ctx.effective_project_root, self.home_dir.as_deref());
        let mut envelopes = Vec::new();

        let rendered = Self::render_index(&skills);
        let index_hash = blake3::hash(rendered.as_bytes()).to_hex().to_string();
        let previous_index =
            previous_context_delta(ctx.epoch_facts, ctx.active_epoch, SKILL_INDEX_KEY);
        let previous_hash = previous_index
            .as_ref()
            .and_then(|data| data.get("content_hash"))
            .and_then(|value| value.as_str());
        if (!skills.is_empty() || previous_index.is_some())
            && previous_hash != Some(index_hash.as_str())
        {
            let action = if previous_index.is_some() {
                DeltaAction::Supersede
            } else {
                DeltaAction::Update
            };
            envelopes.push(ContextDeltaEnvelope {
                key: SKILL_INDEX_KEY.into(),
                action,
                content_hash: index_hash,
                rendered_text: rendered,
                meta: Some(serde_json::json!({
                    "ext_type": SKILL_INDEX_EXT_TYPE,
                })),
            });
        }

        for name in parse_skill_triggers(ctx.user_input) {
            let Some(skill) = skills.iter().find(|skill| skill.name == name) else {
                continue;
            };
            let key = format!("skill:{name}");
            let rendered_text = format!(
                "Skill `${name}` was referenced. Read its instructions on demand with the `read` tool at `{}` before applying it; the skill body is not inlined here.",
                skill.path
            );
            let content_hash = blake3::hash(rendered_text.as_bytes()).to_hex().to_string();
            let previous = previous_context_delta(ctx.epoch_facts, ctx.active_epoch, &key);
            let previous_hash = previous
                .as_ref()
                .and_then(|data| data.get("content_hash"))
                .and_then(|value| value.as_str());
            if previous_hash == Some(content_hash.as_str()) {
                continue;
            }
            let action = if previous.is_some() {
                DeltaAction::Supersede
            } else {
                DeltaAction::Update
            };
            envelopes.push(ContextDeltaEnvelope {
                key,
                action,
                content_hash,
                rendered_text,
                meta: Some(serde_json::json!({
                    "ext_type": SKILL_TRIGGER_EXT_TYPE,
                    "skill": skill.name,
                    "path": skill.path,
                })),
            });
        }

        Ok(envelopes)
    }
}
