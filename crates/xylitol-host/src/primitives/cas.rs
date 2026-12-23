//! `host.cas.*` 原语：64 位小写 BLAKE3 摘要校验与有界读写。

use super::{HostPrimitives, PrimitiveContext, PrimitiveError};
use serde::{Deserialize, Serialize};
use xylitol_sdk::CasRef;

/// `host.cas.get` 入参。
#[derive(Debug, Clone, Deserialize)]
pub struct CasGetRequest {
    pub blake3: String,
    #[serde(default)]
    pub offset: Option<u64>,
    #[serde(default)]
    pub max_bytes: Option<usize>,
}

/// `host.cas.get` 出参。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CasGetResponse {
    pub found: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<usize>,
    pub truncated: bool,
}

/// `host.cas.put` 入参。
#[derive(Debug, Clone, Deserialize)]
pub struct CasPutRequest {
    pub text: String,
    #[serde(default)]
    pub content_type: Option<String>,
}

impl HostPrimitives {
    /// 按 BLAKE3 摘要读取 CAS 文本；单次上限 256 KiB。
    pub async fn cas_get(
        &self,
        ctx: &PrimitiveContext,
        req: CasGetRequest,
    ) -> Result<CasGetResponse, PrimitiveError> {
        if ctx.cancel.is_cancelled() {
            return Err(PrimitiveError::Cancelled);
        }
        validate_blake3(&req.blake3)?;
        let bytes = ctx
            .cas
            .get_bytes(&req.blake3)
            .await
            .map_err(|error| PrimitiveError::Cas(error.to_string()))?;
        let Some(bytes) = bytes else {
            return Ok(CasGetResponse {
                found: false,
                text: None,
                total_bytes: None,
                truncated: false,
            });
        };
        let total = bytes.len();
        let cap = req
            .max_bytes
            .unwrap_or(self.limits.cas_get_hard_bytes)
            .min(self.limits.cas_get_hard_bytes);
        let offset = usize::try_from(req.offset.unwrap_or(0)).unwrap_or(usize::MAX);
        let start = offset.min(total);
        let end = start.saturating_add(cap).min(total);
        let slice = &bytes[start..end];
        let truncated = end < total;
        Ok(CasGetResponse {
            found: true,
            text: Some(String::from_utf8_lossy(slice).into_owned()),
            total_bytes: Some(total),
            truncated,
        })
    }

    /// 将文本写入 CAS；上限 4 MiB，返回不可变 `CasRef`。
    pub async fn cas_put(
        &self,
        ctx: &PrimitiveContext,
        req: CasPutRequest,
    ) -> Result<CasRef, PrimitiveError> {
        if ctx.cancel.is_cancelled() {
            return Err(PrimitiveError::Cancelled);
        }
        let bytes = req.text.as_bytes();
        if bytes.len() > self.limits.cas_put_hard_bytes {
            return Err(PrimitiveError::LimitExceeded(format!(
                "cas payload {} bytes exceeds {} byte limit",
                bytes.len(),
                self.limits.cas_put_hard_bytes
            )));
        }
        let content_type = req.content_type.unwrap_or_else(|| "text/plain".into());
        ctx.cas
            .put_bytes(bytes, &content_type)
            .await
            .map_err(|error| PrimitiveError::Cas(error.to_string()))
    }
}

fn validate_blake3(digest: &str) -> Result<(), PrimitiveError> {
    let valid = digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if valid {
        Ok(())
    } else {
        Err(PrimitiveError::InvalidArgument(format!(
            "invalid blake3 digest `{digest}`: expected 64 lowercase hex characters"
        )))
    }
}
