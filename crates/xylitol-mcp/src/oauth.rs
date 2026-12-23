//! 非阻塞 OAuth 2.1（PKCE S256 + `state` + `iss` 校验与 RFC 9728 资源元数据发现）。
//!
//! 后台预热阶段收到 401/403 仅标为 `NeedsAuth`，绝不抢焦点弹窗或强拉浏览器；
//! 仅在用户显式调用 `xylitol mcp auth <id>` 时生成 PKCE 挑战并校验回环回调。

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use url::Url;
use uuid::Uuid;

/// OAuth 2.1 PKCE（`S256`）挑战对。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkceChallenge {
    pub verifier: String,
    pub challenge: String,
    pub method: &'static str,
}

impl PkceChallenge {
    /// 生成新的随机高熵 PKCE 挑战对（使用两个 UUID v7/随机熵拼接，满足 RFC 7636 43–128 字符要求）。
    pub fn generate() -> Self {
        let seed = format!("{}{}", Uuid::now_v7().simple(), Uuid::new_v4().simple());
        Self::from_verifier(seed)
    }

    /// 由指定 `verifier` 确定性推导 `S256` challenge（便于单测复现）。
    pub fn from_verifier(verifier: impl Into<String>) -> Self {
        let verifier = verifier.into();
        let digest = Sha256::digest(verifier.as_bytes());
        let challenge = URL_SAFE_NO_PAD.encode(digest);
        Self {
            verifier,
            challenge,
            method: "S256",
        }
    }
}

/// 单次 OAuth 2.1 授权事务期望校验状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthSessionState {
    pub state: String,
    pub expected_iss: Option<String>,
    pub redirect_uri: String,
    pub pkce: PkceChallenge,
}

impl OAuthSessionState {
    /// 构造一次新授权事务状态。
    pub fn new(redirect_uri: impl Into<String>, expected_iss: Option<String>) -> Self {
        Self {
            state: format!("st_{}", Uuid::now_v7().simple()),
            expected_iss,
            redirect_uri: redirect_uri.into(),
            pkce: PkceChallenge::generate(),
        }
    }
}

/// 后台预热命中 HTTP 401/403 时附带的非阻塞鉴权提示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthRequiredInfo {
    pub status_code: u16,
    pub resource_metadata_url: Option<String>,
    pub detail: String,
}

/// 构造带 PKCE (`S256`)、`state` 与 `redirect_uri` 的 OAuth 2.1 授权链接。
pub fn build_authorization_url(
    authorization_endpoint: &str,
    client_id: &str,
    scope: Option<&str>,
    session: &OAuthSessionState,
) -> Result<String, String> {
    let mut url = Url::parse(authorization_endpoint)
        .map_err(|e| format!("invalid authorization_endpoint: {e}"))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("response_type", "code");
        q.append_pair("client_id", client_id);
        q.append_pair("redirect_uri", &session.redirect_uri);
        q.append_pair("state", &session.state);
        q.append_pair("code_challenge", &session.pkce.challenge);
        q.append_pair("code_challenge_method", session.pkce.method);
        if let Some(s) = scope
            && !s.is_empty()
        {
            q.append_pair("scope", s);
        }
    }
    Ok(url.into())
}

/// 校验回环回调查询参数中的 `state`、`iss` 与授权码 `code`，杜绝 CSRF 与 Mix-up 攻击。
pub fn validate_callback_query(
    query: &str,
    expected: &OAuthSessionState,
) -> Result<String, String> {
    let params: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();

    if let Some(err) = params.get("error") {
        let desc = params.get("error_description").cloned().unwrap_or_default();
        return Err(format!("oauth authorization error `{err}`: {desc}"));
    }

    let got_state = params
        .get("state")
        .ok_or_else(|| "missing oauth callback `state`".to_owned())?;
    if got_state != &expected.state {
        return Err("oauth callback `state` mismatch".into());
    }

    if let Some(expected_iss) = &expected.expected_iss {
        let got_iss = params
            .get("iss")
            .ok_or_else(|| "missing oauth callback `iss` parameter".to_owned())?;
        if got_iss != expected_iss {
            return Err(format!(
                "oauth callback `iss` mismatch: expected `{expected_iss}`, got `{got_iss}`"
            ));
        }
    }

    params
        .get("code")
        .filter(|c| !c.is_empty())
        .cloned()
        .ok_or_else(|| "missing oauth callback `code`".to_owned())
}

/// 解析 `WWW-Authenticate` 头中的 RFC 9728 `resource_metadata="..."` 发现地址。
pub fn parse_www_authenticate_resource_metadata(header: &str) -> Option<String> {
    let key = "resource_metadata=";
    let idx = header.find(key)?;
    let rest = &header[idx + key.len()..];
    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        Some(quoted[..end].to_owned())
    } else {
        let end = rest
            .find(|c: char| c == ',' || c.is_whitespace())
            .unwrap_or(rest.len());
        let val = &rest[..end];
        (!val.is_empty()).then(|| val.to_owned())
    }
}
