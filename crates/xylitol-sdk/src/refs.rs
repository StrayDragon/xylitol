//! 不可变内容寻址引用、`[[EpochManifest]]`、`[[EpochRollup]]` 与快照锚点类型。

use crate::errors::StorageError;
use crate::facts::SideEffectClass;
use crate::ids::{CheckpointId, FactId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// CAS 分层阈值（64 KiB）：超过此长度必须先原子写盘 BLAKE3+Zstd，绝不内联进 `facts` 表。
pub const CAS_INLINE_THRESHOLD_BYTES: usize = 64 * 1024;

/// 写入账本预览片段的最大 UTF-8 字节预算。
pub const CAS_PREVIEW_MAX_BYTES: usize = 4 * 1024;

/// FTS5 索引写入前的最大 Unicode 字符硬截断上限，防止超大日志卡死分词器。
pub const FTS_MAX_CHARS: usize = 8_192;

/// 按 UTF-8 字符边界安全截断文本预览，并返回 `(preview, truncated)`。
pub fn utf8_preview(bytes: &[u8], max_bytes: usize) -> (String, bool) {
    let text = String::from_utf8_lossy(bytes);
    if text.len() <= max_bytes {
        return (text.into_owned(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

/// 内容寻址对象引用（对应 `cas_blobs` 表中的不可变条目）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CasRef {
    /// 原始未压缩字节的 64 位小写十六进制 BLAKE3 摘要。
    pub blake3: String,
    /// 原始未压缩字节长度。
    pub byte_len: u64,
    /// 供快速展示与投影预览的安全截断文本。
    pub preview: String,
    /// 载荷 MIME 类型（如 `text/plain`、`application/json`）。
    pub content_type: String,
    /// `preview` 是否相对于原始内容做了截断。
    pub truncated: bool,
}

/// 在类型层面机械强制 64 KiB 阈值的载荷容器。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "storage", rename_all = "snake_case")]
pub enum PayloadOrCas {
    /// 不超过 64 KiB 的紧凑内联文本。
    Inline { text: String },
    /// 超过 64 KiB 或显式外置的 CAS 指针。
    Cas(CasRef),
}

impl PayloadOrCas {
    /// 构造内联文本；若超过 64 KiB 则拒绝，逼迫调用方先落盘 CAS。
    pub fn try_inline(text: impl Into<String>) -> Result<Self, StorageError> {
        let text = text.into();
        if text.len() > CAS_INLINE_THRESHOLD_BYTES {
            return Err(StorageError::InvariantViolation(format!(
                "inline payload {} bytes exceeds {} byte CAS threshold",
                text.len(),
                CAS_INLINE_THRESHOLD_BYTES
            )));
        }
        Ok(Self::Inline { text })
    }

    /// 校验内联变体未越过 64 KiB 红线。
    pub fn validate_size(&self) -> Result<(), StorageError> {
        if let Self::Inline { text } = self
            && text.len() > CAS_INLINE_THRESHOLD_BYTES
        {
            return Err(StorageError::InvariantViolation(format!(
                "inline payload {} bytes exceeds {} byte CAS threshold",
                text.len(),
                CAS_INLINE_THRESHOLD_BYTES
            )));
        }
        Ok(())
    }

    /// 若为 CAS 指针则返回其 `blake3` 哈希。
    pub fn cas_hash(&self) -> Option<&str> {
        match self {
            Self::Inline { .. } => None,
            Self::Cas(cas) => Some(cas.blake3.as_str()),
        }
    }

    /// 返回可直接用于摘要或 FTS 索引的文本视图（内联原文或 CAS 预览）。
    pub fn text_or_preview(&self) -> &str {
        match self {
            Self::Inline { text } => text.as_str(),
            Self::Cas(cas) => cas.preview.as_str(),
        }
    }
}

/// 单个工具的不可变描述项，随工具清单快照一起钉死在 `[[EpochManifest]]` 中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDescriptor {
    /// 所属插件标识。
    pub plugin_id: String,
    /// 线协议工具名，语义干净，严禁带版本后缀。
    pub wire_name: String,
    /// 底层工具插件的 SemVer 版本号。
    pub version: String,
    /// 规范化 JSON Schema 与描述正文的内容摘要。
    pub schema_digest: String,
    /// 暴露给模型的工具说明正文。
    pub description: String,
    /// 工具参数 JSON Schema。
    pub json_schema: serde_json::Value,
    /// 副作用分级，决定写前意图与 `[[DecisionGate]]` 路由。
    pub side_effect: SideEffectClass,
    /// 工具是否为幂等操作（崩溃不确定态恢复策略的参考提示）。
    #[serde(default)]
    pub idempotent_hint: bool,
}

/// 单个 `[[ContextEpoch]]` 暴露给模型的不可变工具清单快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolManifestSnapshot {
    /// 快照格式版本号。
    pub schema_version: u32,
    /// 按 `wire_name` 字典序确定性排列的工具列表。
    pub tools: Vec<ToolDescriptor>,
}

impl ToolManifestSnapshot {
    /// 构造按 `wire_name` 确定性排序的工具清单，保证跨进程哈希完全一致。
    pub fn canonical(schema_version: u32, mut tools: Vec<ToolDescriptor>) -> Self {
        tools.sort_by(|a, b| a.wire_name.cmp(&b.wire_name));
        Self {
            schema_version,
            tools,
        }
    }
}

/// `[[EpochManifest]]`：单个 `[[ContextEpoch]]` 钉死的不可变配置与工具清单指纹对。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EpochManifest {
    /// 已解析配置单快照的 CAS `blake3` 哈希。
    pub harness_config_hash: String,
    /// 工具清单快照的 CAS `blake3` 哈希。
    pub tool_manifest_hash: String,
}

/// Prompt Cache 精确前缀指纹（同 `[[ContextEpoch]]` 内严禁漂移）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CachePrefixFingerprint {
    /// 目标模型标识。
    pub model_id: String,
    /// 当前纪元钉死的 `[[EpochManifest]]`。
    pub manifest: EpochManifest,
}

/// 解析并规范化后的配置快照，序列化存入 `cas_blobs` 得 `harness_config_hash`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessConfigSnapshot {
    /// 配置快照格式版本。
    pub schema_version: u32,
    /// 生效的配置档名称（如 `neutral` / `frontier` / `guided`）。
    pub profile_name: String,
    /// 目标模型标识。
    pub model_id: String,
    /// 上下文演进控制模式（OT2 双模）。
    pub context_mode: ContextEvolutionMode,
    /// 硬预算与熔断策略。
    pub budget: BudgetPolicy,
    /// 用户声明式外部钩子清单。
    #[serde(default)]
    pub hooks: Vec<HookSpec>,
    /// 开放扩展配置段：第三方或未来插件按命名空间透传，内核不写死字段。
    #[serde(default)]
    pub extensions: BTreeMap<String, serde_json::Value>,
}

/// 上下文窗口演进控制模式（OT2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextEvolutionMode {
    /// 前沿强模型模式：开放资源仪表与自助精简，Host 保留硬防爆底线。
    Frontier,
    /// 引导模式：Host 在有效窗口阈值确定性接管清理与回水。
    Guided,
    /// 零配置中性默认档。
    Neutral,
}

/// 内核硬预算与熔断器配置（V1 裸奔期同样强制生效）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetPolicy {
    /// 单条 `[[Thread]]` 累计总 token 上限。
    #[serde(default)]
    pub max_total_tokens: Option<u64>,
    /// 单条 `[[Thread]]` 累计总费用上限（微美元，1 USD = 1_000_000 micros）。
    #[serde(default)]
    pub max_cost_micros: Option<u64>,
    /// 单次轮次允许的最大步骤数。
    pub max_steps_per_turn: u32,
    /// 单次轮次最大墙钟耗时（毫秒）。
    pub max_wall_time_ms: u64,
    /// 连续工具失败触发熔断的阈值。
    pub max_consecutive_failures: u32,
    /// 单次模型调用的最大重试次数。
    pub max_provider_retries: u32,
}

impl Default for BudgetPolicy {
    fn default() -> Self {
        Self {
            max_total_tokens: None,
            max_cost_micros: None,
            max_steps_per_turn: 64,
            max_wall_time_ms: 30 * 60 * 1000,
            max_consecutive_failures: 5,
            max_provider_retries: 3,
        }
    }
}

/// `[[EpochRollup]]`：跨 `[[ContextEpoch]]` 累积沉淀的结构化工作记忆，用于新纪元确定性回水。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochRollup {
    /// 当前核心目标。
    #[serde(default)]
    pub goal: String,
    /// 结构化进展条目。
    #[serde(default)]
    pub progress: Vec<RollupProgressItem>,
    /// 关键架构与实现决策。
    #[serde(default)]
    pub decisions: Vec<RollupDecision>,
    /// 与项目检查点绑定的最新验证证据（文件回退时按锚点机械标为失效）。
    #[serde(default)]
    pub verifications: Vec<VerificationEvidence>,
    /// 尚未解决的开放问题。
    #[serde(default)]
    pub open_questions: Vec<String>,
    /// 插件扩展沉淀区。
    #[serde(default)]
    pub extensions: BTreeMap<String, serde_json::Value>,
}

/// 进展沉淀条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollupProgressItem {
    pub id: String,
    pub summary: String,
    pub status: String,
}

/// 关键决策沉淀条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollupDecision {
    pub id: String,
    pub title: String,
    pub rationale: String,
    #[serde(default)]
    pub fact_id: Option<FactId>,
}

/// 验证证据沉淀条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationEvidence {
    pub id: String,
    pub command_or_source: String,
    pub summary: String,
    pub fact_id: FactId,
    /// 产出该验证证据时的项目文件检查点，供回退时判定因果失效。
    #[serde(default)]
    pub checkpoint_id: Option<CheckpointId>,
    pub status: VerificationStatus,
    pub recorded_at_ms: i64,
}

/// 验证证据的有效性状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum VerificationStatus {
    /// 仍与当前项目代码状态一致。
    Valid,
    /// 因项目文件回退而失效，投影层不得再视其为现行通过依据。
    Invalidated { by_fact_id: FactId, reason: String },
}

/// 文件检查点快照锚点元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotAnchor {
    /// 底层快照驱动类型。
    pub backend: SnapshotBackend,
    /// Git 模式为轻量 commit OID；非 Git 模式为清单 JSON 的 CAS `blake3` 哈希。
    pub object_ref: String,
    /// Git 影子引用全名（`refs/agent/checkpoints/<thread_id>/<thread_seq>`）。
    #[serde(default)]
    pub git_ref_name: Option<String>,
    /// 捕获快照时用户仓库的 `HEAD` OID（只读记录，绝不修改）。
    #[serde(default)]
    pub git_head_oid: Option<String>,
    /// 捕获时间戳（毫秒）。
    pub captured_at_ms: i64,
}

/// 快照后端实现类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotBackend {
    /// 隔离 `GIT_INDEX_FILE` + `git write-tree` + `git commit-tree` 影子引用。
    GitShadowIndex,
    /// 非 Git 目录降级使用的 CAS 文件清单。
    CasManifest,
}

/// 两个项目检查点之间的结构化文件差异摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectDiffSummary {
    pub added: Vec<PathBuf>,
    pub modified: Vec<PathBuf>,
    pub deleted: Vec<PathBuf>,
    #[serde(default)]
    pub truncated: bool,
}

/// 用户声明式外部钩子配置（不绑定特定执行载体，V1 支持命令，未来可扩展 webhook 等）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookSpec {
    pub id: String,
    pub trigger: HookTrigger,
    pub command: String,
    #[serde(default = "default_hook_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub on_failure: HookFailureMode,
}

fn default_hook_timeout_ms() -> u64 {
    60_000
}

/// 外部钩子的触发切点。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum HookTrigger {
    AfterTool { wire_names: Vec<String> },
    OnTurnSettling,
    OnProjectRewound,
}

/// 外部钩子失败时的处理策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookFailureMode {
    /// 先落盘为 `ExtensionFact`，再继续循环将失败输出回馈模型。
    #[default]
    FeedBackToModel,
    /// 仅落盘 `ExtensionFact`，不打断收束。
    RecordOnly,
    /// 落盘 `ExtensionFact` 后终止本轮。
    AbortTurn,
}
