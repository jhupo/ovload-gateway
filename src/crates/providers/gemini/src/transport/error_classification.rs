//! 三档上游错误分类纯函数（Tier A 沙箱回退 / Tier B 模型组 429 与积分兜底 / Tier C 401/403/400 自愈）

use std::time::Duration;

use serde_json::Value;

/// 上游错误的结构化处置决策
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeminiFailureDisposition {
    /// Tier A：503 / 容量耗尽，在 `NotSent` 边界允许同号切换 `cloudcode-pa.googleapis.com`
    SameAccountProdFallback,
    /// Tier B：429 限流，附带解析出的模型组冷却时长
    ModelGroupRateLimited {
        cooldown: Duration,
        credit_fallback_eligible: bool,
    },
    /// Tier C-1：401 凭据过期，触发该账号单飞 OAuth 刷新
    RefreshOAuthOnce,
    /// Tier C-2：403 `VALIDATION_REQUIRED`，CAS 降级为 `ActionRequired` 并留存 `verify_url`
    AccountActionRequired { verify_url: Option<String> },
    /// Tier C-3：400 `THOUGHT_SIGNATURE_INVALID`，原子驱逐污染 Redis 签名缓存
    ThoughtSignatureCorrupted,
    /// 其他不可重试的客户端或协议错误
    TerminalUpstreamError { status: u16 },
}

/// 纯函数：将 HTTP 状态码与 Google RPC 错误体映射为精准的处置动作
#[must_use]
pub fn classify_upstream_failure(status: u16, body: &[u8]) -> GeminiFailureDisposition {
    let text = String::from_utf8_lossy(body);
    let parsed = serde_json::from_slice::<Value>(body).ok();

    match status {
        502..=504 => GeminiFailureDisposition::SameAccountProdFallback,
        429 => {
            let cooldown = extract_retry_delay(parsed.as_ref()).unwrap_or(Duration::from_secs(60));
            let is_capacity = text.contains("MODEL_CAPACITY_EXHAUSTED");
            GeminiFailureDisposition::ModelGroupRateLimited {
                cooldown,
                credit_fallback_eligible: !is_capacity,
            }
        }
        401 => GeminiFailureDisposition::RefreshOAuthOnce,
        403 => {
            if text.contains("VALIDATION_REQUIRED") {
                let verify_url = extract_validation_url(parsed.as_ref());
                GeminiFailureDisposition::AccountActionRequired { verify_url }
            } else {
                GeminiFailureDisposition::TerminalUpstreamError { status }
            }
        }
        400 => {
            let lower = text.to_ascii_lowercase();
            if lower.contains("thought_signature") || lower.contains("thoughtsignature") {
                GeminiFailureDisposition::ThoughtSignatureCorrupted
            } else {
                GeminiFailureDisposition::TerminalUpstreamError { status }
            }
        }
        _ => GeminiFailureDisposition::TerminalUpstreamError { status },
    }
}

fn extract_retry_delay(parsed: Option<&Value>) -> Option<Duration> {
    let details = parsed?
        .get("error")?
        .get("details")?
        .as_array()?;
    for item in details {
        if let Some(delay_str) = item
            .get("retryDelay")
            .or_else(|| item.get("metadata").and_then(|m| m.get("quotaResetDelay")))
            .and_then(Value::as_str)
            && let Some(secs) = parse_google_duration_secs(delay_str)
        {
            return Some(Duration::from_secs(secs.clamp(1, 3600)));
        }
    }
    None
}

fn extract_validation_url(parsed: Option<&Value>) -> Option<String> {
    let details = parsed?
        .get("error")?
        .get("details")?
        .as_array()?;
    for item in details {
        if let Some(url) = item
            .get("metadata")
            .and_then(|m| m.get("validation_url").or_else(|| m.get("verify_url")))
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
        {
            return Some(url.to_owned());
        }
    }
    None
}

fn parse_google_duration_secs(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if let Some(secs_part) = trimmed.strip_suffix('s') {
        let whole = secs_part.split('.').next()?;
        return whole.parse::<u64>().ok();
    }
    None
}
