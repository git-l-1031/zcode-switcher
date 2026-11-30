//! 订阅额度查询：用解密后的 zcodejwttoken 调 ZCode 的 billing 接口。
//!
//! - GET https://zcode.z.ai/api/v1/zcode-plan/billing/balance?app_version=... → 当前套餐 + 用量/余额

use serde::Deserialize;
use serde_json::Value;

use crate::crypto;

const BASE: &str = "https://zcode.z.ai";
const APP_VERSION_CANDIDATES: &[&str] = &["3.2.5", crate::captcha::ZCODE_APP_VERSION];

/// 单个模型的用量条目（balance.data.balances[]）。
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct BalanceItem {
    #[serde(default)]
    pub show_name: String,
    #[serde(default)]
    pub used_units: f64,
    #[serde(default)]
    pub total_units: f64,
    #[serde(default)]
    pub remaining_units: f64,
    #[serde(default)]
    pub unit_type: Option<String>,
    #[serde(default)]
    pub period: Option<String>,
}

/// 一个账号的订阅/额度汇总（传给前端）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct QuotaInfo {
    pub plan_name: Option<String>,
    pub plan_description: Option<String>,
    pub plan_status: Option<String>,
    /// 套餐到期时间（Unix 秒，0 表示无）
    pub plan_ends_at: Option<f64>,
    pub balances: Vec<BalanceItem>,
}

#[derive(Deserialize)]
struct ApiEnvelope<T> {
    #[serde(default)]
    code: i64,
    #[serde(default)]
    data: Option<T>,
}

#[derive(Deserialize)]
struct PlanInfo {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    priority: Option<i64>,
    #[serde(default)]
    ends_at: Option<f64>,
}

#[derive(Deserialize, Default)]
struct BillingBalanceData {
    #[serde(default)]
    plans: Vec<PlanInfo>,
    #[serde(default)]
    balances: Vec<Value>,
}

fn quota_token(creds_text: &str) -> Result<String, String> {
    let creds: Value =
        serde_json::from_str(creds_text).map_err(|e| format!("解析 credentials 失败：{}", e))?;
    crypto::ensure_supported_credentials(&creds)?;
    crypto::extract_jwt_token(&creds)
        .filter(|token| !token.trim().is_empty())
        .ok_or_else(|| "无法解出 zcodejwttoken".to_string())
}

/// 用某份受支持的凭据查询其额度。不使用未标记账号归属的 ZCode 日志。
pub async fn fetch_quota(creds_text: &str) -> Result<QuotaInfo, String> {
    let token = quota_token(creds_text)?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| format!("HTTP 客户端创建失败：{}", e))?;

    let balance = fetch_billing_balance(&client, &token).await?;
    let (plan_name, plan_description, plan_status, plan_ends_at) = pick_best_plan(balance.plans);
    let balances: Vec<BalanceItem> = balance
        .balances
        .into_iter()
        .filter_map(parse_balance_item)
        .collect();
    if balances.is_empty() {
        return Err("额度接口未返回可显示的模型额度明细".into());
    }

    Ok(QuotaInfo {
        plan_name,
        plan_description,
        plan_status,
        plan_ends_at,
        balances,
    })
}

fn pick_best_plan(
    plans: Vec<PlanInfo>,
) -> (Option<String>, Option<String>, Option<String>, Option<f64>) {
    let best = plans.into_iter().max_by_key(|p| p.priority.unwrap_or(0));
    match best {
        Some(p) => (
            p.name,
            p.description,
            p.status,
            p.ends_at.filter(|v| *v > 0.0),
        ),
        None => (None, None, None, None),
    }
}

fn number_field(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_balance_item(value: Value) -> Option<BalanceItem> {
    let mut item = serde_json::from_value::<BalanceItem>(value.clone()).ok()?;
    if item.show_name.trim().is_empty() {
        item.show_name = string_field(&value, "name")
            .or_else(|| string_field(&value, "entitlement_id"))
            .unwrap_or_else(|| "额度".into());
    }
    item.remaining_units = number_field(&value, "remaining_units")
        .or_else(|| number_field(&value, "available_units"))
        .or_else(|| Some((number_field(&value, "total_units")? - number_field(&value, "used_units")?).max(0.0)))?;
    if item.period.is_none() {
        item.period = string_field(&value, "period");
    }
    Some(item)
}

/// 发起 GET 请求。最多 2 次尝试：
/// - 429：按 Retry-After 头退避后重试一次；
/// - 请求超时 / 连接失败：立即重试一次；
/// - 其它非 2xx 错误：直接报错，不重试。
///
/// 最终若两次都超时，返回错误字符串里含"请求超时"，让前端可以识别成"超时"展示。
async fn get_with_retry(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    label: &str,
) -> Result<reqwest::Response, String> {
    const MAX_ATTEMPTS: usize = 2;
    let mut last_err: Option<String> = None;

    for attempt in 0..MAX_ATTEMPTS {
        let result = client
            .get(url)
            .header("Authorization", format!("Bearer {}", token))
            .send()
            .await;

        match result {
            Ok(resp) => {
                let status = resp.status();
                if status.as_u16() == 429 && attempt + 1 < MAX_ATTEMPTS {
                    // Retry-After 优先识别秒数，缺省 2s，封顶 10s，避免长时间挂起。
                    let wait_secs = resp
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.trim().parse::<u64>().ok())
                        .unwrap_or(2)
                        .clamp(1, 10);
                    drop(resp);
                    tokio::time::sleep(std::time::Duration::from_secs(wait_secs)).await;
                    last_err = Some(format!("{} 限流重试后仍未恢复", label));
                    continue;
                }
                if !status.is_success() {
                    return Err(format!("{} 状态码 {}", label, status));
                }
                return Ok(resp);
            }
            Err(e) => {
                let is_timeout_like = e.is_timeout() || e.is_connect();
                if is_timeout_like && attempt + 1 < MAX_ATTEMPTS {
                    last_err = Some("请求超时".to_string());
                    continue;
                }
                if is_timeout_like {
                    return Err("请求超时".to_string());
                }
                return Err(format!("请求 {} 失败：{}", label, e));
            }
        }
    }

    Err(last_err.unwrap_or_else(|| format!("{} 重试后仍未恢复", label)))
}

async fn fetch_billing_balance(
    client: &reqwest::Client,
    token: &str,
) -> Result<BillingBalanceData, String> {
    let mut last_error = None;
    let mut tried = Vec::new();

    for version in APP_VERSION_CANDIDATES {
        if tried.iter().any(|item| item == version) {
            continue;
        }
        tried.push(*version);
        let url = format!(
            "{}/api/v1/zcode-plan/billing/balance?app_version={}",
            BASE, version
        );
        let label = format!("billing/balance?app_version={}", version);
        let resp = match get_with_retry(client, &url, token, &label).await {
            Ok(resp) => resp,
            Err(e) => {
                last_error = Some(e);
                continue;
            }
        };
        let env: ApiEnvelope<BillingBalanceData> =
            resp.json().await.map_err(|e| format!("解析失败：{}", e))?;
        match (env.code, env.data) {
            (0, Some(data)) => return Ok(data),
            (code, _) => last_error = Some(format!("{} 返回 code={}", label, code)),
        }
    }

    Err(format!(
        "套餐额度刷新失败：{}",
        friendly_balance_error(last_error.as_deref())
    ))
}

fn friendly_balance_error(error: Option<&str>) -> &'static str {
    let Some(error) = error else {
        return "请打开 ZCode 或切换账号后重试";
    };
    if error.contains("请求超时") || error.to_ascii_lowercase().contains("timeout") {
        return "请求超时";
    }
    if error.contains("429") || error.contains("限流") {
        return "请求过于频繁，请稍后重试";
    }
    "请打开 ZCode 或切换账号后重试"
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_start_plan_from_balance_payload() {
        let data: BillingBalanceData = serde_json::from_value(json!({
            "plans": [{
                "name": "ZCode Start Plan",
                "description": "免费 GLM 旗舰模型体验",
                "priority": 100,
                "status": "active",
                "ends_at": 1783785599
            }],
            "balances": [{
                "show_name": "GLM-5.2",
                "total_units": 3000000,
                "used_units": 100000,
                "remaining_units": 2900000,
                "period": "daily"
            }, {
                "show_name": "GLM-5-Turbo",
                "total_units": 2000000,
                "used_units": 0,
                "remaining_units": 2000000,
                "period": "daily"
            }]
        }))
        .unwrap();

        let (name, _, status, ends_at) = pick_best_plan(data.plans);
        let balances: Vec<_> = data
            .balances
            .into_iter()
            .filter_map(parse_balance_item)
            .collect();
        assert_eq!(name.as_deref(), Some("ZCode Start Plan"));
        assert_eq!(status.as_deref(), Some("active"));
        assert_eq!(ends_at, Some(1783785599.0));
        assert_eq!(balances.len(), 2);
        assert_eq!(balances[0].show_name, "GLM-5.2");
        assert_eq!(balances[0].remaining_units, 2_900_000.0);
    }

    #[test]
    fn parse_coding_plan_keeps_returned_quota_items() {
        let data: BillingBalanceData = serde_json::from_value(json!({
            "plans": [{
                "name": "ZCode Coding Plan",
                "description": "Coding Plan 套餐",
                "priority": 200,
                "status": "active"
            }],
            "balances": [{
                "show_name": "每5小时使用额度",
                "total_units": 100,
                "used_units": 100,
                "available_units": 0,
                "period": "5h"
            }, {
                "show_name": "每周使用额度",
                "total_units": 100,
                "used_units": 20,
                "available_units": 80,
                "period": "weekly"
            }, {
                "show_name": "MCP 每月额度",
                "total_units": 100,
                "used_units": 0,
                "available_units": 100,
                "period": "monthly"
            }]
        }))
        .unwrap();

        let (name, _, _, _) = pick_best_plan(data.plans);
        let balances: Vec<_> = data
            .balances
            .into_iter()
            .filter_map(parse_balance_item)
            .collect();
        assert_eq!(name.as_deref(), Some("ZCode Coding Plan"));
        assert_eq!(balances.len(), 3);
        assert_eq!(balances[0].show_name, "每5小时使用额度");
        assert_eq!(balances[1].remaining_units, 80.0);
        assert_eq!(balances[2].period.as_deref(), Some("monthly"));
    }

    #[test]
    fn protected_token_is_rejected_before_making_any_http_request() {
        let data = json!({ "zcodejwttoken": "enc:v2:fixture" });
        assert_eq!(quota_token(&data.to_string()).unwrap_err(), crypto::UNSUPPORTED_CREDENTIAL_FORMAT);
    }

    #[test]
    fn missing_numeric_data_is_not_a_zero_balance() {
        assert!(parse_balance_item(json!({ "show_name": "GLM-5.4" })).is_none());
        assert_eq!(parse_balance_item(json!({ "show_name": "GLM-5.4", "remaining_units": 0 })).unwrap().remaining_units, 0.0);
    }
}
