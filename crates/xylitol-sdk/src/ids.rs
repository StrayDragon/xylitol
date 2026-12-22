//! 强类型标识符定义。

use serde::{Deserialize, Serialize};
use std::fmt;

macro_rules! define_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// 以字符串视图访问底层标识。
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

define_id!(
    /// 面向用户与外部协议的 `[[Session]]` 句柄标识，托管 1 或 N 条内部 `[[Thread]]`。
    SessionId
);
define_id!(
    /// 内核中最小单写者持久化执行流 `[[Thread]]` 的唯一标识。
    ThreadId
);
define_id!(
    /// 不可变账本条目 `[[Fact]]` 的全局唯一标识。
    FactId
);
define_id!(
    /// 穿透一次用户提交及其派生子任务的根目标归因标识。
    CorrelationId
);
define_id!(
    /// 幂等键，用于写前意图去重、外部执行尝试隔离与客户端重试短路。
    IdempotencyKey
);
define_id!(
    /// 单次工具调用在 `[[Thread]]` 内的逻辑唯一标识。
    ToolCallId
);
define_id!(
    /// `[[DecisionGate]]` 零算力挂起与唤醒的唯一决策令牌。
    DecisionToken
);
define_id!(
    /// `[[ContextEpoch]]` 唯一标识。
    EpochId
);
define_id!(
    /// 工作区文件检查点锚点标识。
    CheckpointId
);
