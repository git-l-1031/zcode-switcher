//! ZCode 凭据解密。
//!
//! ZCode 用 AES-256-GCM 加密 credentials.json 里的敏感字段，格式为：
//!   enc:v1:<base64url(nonce)>.<base64url(authTag)>.<base64url(ciphertext)>
//!   enc:v2:<os|env>:<key fingerprint>:<nonce>.<authTag>.<ciphertext>
//! v2 的 os 密钥只从当前用户的系统凭据库读取，不创建或替换 ZCode 密钥。
//!
//! 密钥派生：
//!   - 优先取环境变量 ZCODE_CREDENTIAL_SECRET
//!   - 否则用 fallback：`zcode-credential-fallback:<platform>:<homedir>:<username>`
//!   - 最终 key = SHA256(secret)
//!
//! 这与 ZCode 桌面端 (Electron) out/main 里的实现完全一致，已用真实凭据验证可解密。

use std::env;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::Engine;
use rand::{rngs::OsRng, RngCore};
use serde_json::Value;
use sha2::{Digest, Sha256};

const PREFIX: &str = "enc:v1:";
const OS_PREFIX: &str = "enc:v2:os:";
const ENV_PREFIX: &str = "enc:v2:env:";
const ENCRYPTED_PREFIX: &str = "enc:";
pub const UNSUPPORTED_CREDENTIAL_FORMAT: &str = "UNSUPPORTED_ZCODE_CREDENTIAL_FORMAT";
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const SECRET_ENV: &str = "ZCODE_CREDENTIAL_SECRET";

/// 从当前 OAuth 供应商的新旧 user_info 结构归一化得到的资料。
#[derive(Debug, Clone)]
pub struct UserInfo {
    pub user_id: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub avatar: Option<String>,
    /// 用户设置的显示名（昵称）
    pub name: Option<String>,
}

/// 派生解密密钥，逻辑与 ZCode 的 defaultCredentialSecret 一致。
fn derive_key() -> [u8; 32] {
    let secret: String = match env::var(SECRET_ENV) {
        Ok(v) if !v.is_empty() => v,
        _ => {
            let username = whoami_fallback();
            let platform = platform_name();
            let home = dirs::home_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            format!(
                "zcode-credential-fallback:{}:{}:{}",
                platform, home, username
            )
        }
    };
    let mut hasher = Sha256::new();
    hasher.update(secret.as_bytes());
    let out = hasher.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&out);
    key
}

fn platform_name() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "win32"
    }
    #[cfg(target_os = "macos")]
    {
        "darwin"
    }
    #[cfg(target_os = "linux")]
    {
        "linux"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        "unknown"
    }
}

/// 模拟 Node 的 os.userInfo().username。
fn whoami_fallback() -> String {
    #[cfg(target_os = "windows")]
    {
        env::var("USERNAME")
            .or_else(|_| env::var("USERPROFILE"))
            .unwrap_or_else(|_| "unknown".to_string())
    }
    #[cfg(not(target_os = "windows"))]
    {
        env::var("USER").unwrap_or_else(|_| "unknown".to_string())
    }
}

/// 解密已支持的字段。未知密文格式不能当成明文或发送给上游。
pub fn decrypt(token: &str) -> Result<String, String> {
    if let Some(body) = token.strip_prefix(OS_PREFIX) {
        return decrypt_v2(body, &read_os_key()?);
    }
    if let Some(body) = token.strip_prefix(ENV_PREFIX) {
        return decrypt_v2(body, &managed_key()?);
    }
    if token.starts_with(ENCRYPTED_PREFIX) && !is_encrypted(token) {
        return Err(UNSUPPORTED_CREDENTIAL_FORMAT.into());
    }
    if !token.starts_with(PREFIX) {
        return Ok(token.to_string());
    }
    decrypt_sealed(&token[PREFIX.len()..], &derive_key())
}

fn decrypt_sealed(body: &str, key_bytes: &[u8; 32]) -> Result<String, String> {
    let parts: Vec<&str> = body.split('.').collect();
    if parts.len() != 3 {
        return Err("密文格式非法".into());
    }
    let nonce_b = b64url(parts[0])?;
    let tag_b = b64url(parts[1])?;
    let ct_b = b64url(parts[2])?;
    if nonce_b.len() != NONCE_LEN {
        return Err("IV 长度非法".into());
    }
    if tag_b.len() != TAG_LEN {
        return Err("AuthTag 长度非法".into());
    }
    // aes-gcm crate 要求 ciphertext 末尾拼接 tag
    let mut combined = Vec::with_capacity(ct_b.len() + TAG_LEN);
    combined.extend_from_slice(&ct_b);
    combined.extend_from_slice(&tag_b);

    let key = Key::<Aes256Gcm>::from_slice(key_bytes);
    let cipher = Aes256Gcm::new(key);
    let nonce = Nonce::from_slice(&nonce_b);
    let pt = cipher
        .decrypt(nonce, combined.as_ref())
        .map_err(|_| "解密失败（密钥不匹配？）".to_string())?;
    String::from_utf8(pt).map_err(|e| format!("解出的明文不是 UTF-8：{}", e))
}

fn decrypt_v2(body: &str, key: &[u8; 32]) -> Result<String, String> {
    let (fingerprint, sealed) = body.split_once(':').ok_or("v2 密文格式非法")?;
    if fingerprint.len() != 24
        || !fingerprint
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err("v2 密钥指纹非法".into());
    }
    let actual = format!("{:x}", Sha256::digest(key));
    if fingerprint != &actual[..24] {
        return Err("ZCode 凭据密钥不匹配，请确认使用当前 Windows 用户和原数据目录。".into());
    }
    decrypt_sealed(sealed, key)
}

fn managed_key() -> Result<[u8; 32], String> {
    let secret = env::var(SECRET_ENV).ok().filter(|s| !s.is_empty());
    let file = env::var_os("ZCODE_CREDENTIAL_SECRET_FILE").filter(|s| !s.is_empty());
    if secret.is_some() && file.is_some() {
        return Err("不能同时设置 ZCODE_CREDENTIAL_SECRET 和 ZCODE_CREDENTIAL_SECRET_FILE".into());
    }
    let secret = match secret {
        Some(secret) => secret,
        None => {
            let path = match file {
                Some(path) => std::path::PathBuf::from(path),
                None => crate::profile::credentials_file()
                    .map_err(|e| e.to_string())?
                    .with_file_name("credential-secret"),
            };
            let secret = std::fs::read_to_string(path)
                .map_err(|_| "无法读取 ZCode 凭据密钥文件".to_string())?;
            if !(32..=4096).contains(&secret.len()) {
                return Err("ZCode 凭据密钥文件长度非法".into());
            }
            secret
        }
    };
    Ok(Sha256::digest(secret.as_bytes()).into())
}

#[cfg(windows)]
fn read_os_key() -> Result<[u8; 32], String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Security::Credentials::{
        CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC,
    };

    // @napi-rs/keyring: account = SHA256(path.resolve(credentialsFile));
    // Windows generic credential target = `${account}.${service}`.
    let path = crate::profile::credentials_file().map_err(|e| e.to_string())?;
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let account = format!("{:x}", Sha256::digest(path.to_string_lossy().as_bytes()));
    let target = format!("{}.ZCode Credential Encryption", account);
    let target: Vec<u16> = std::ffi::OsStr::new(&target)
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
    unsafe {
        CredReadW(
            PCWSTR(target.as_ptr()),
            CRED_TYPE_GENERIC,
            0,
            &mut credential,
        )
        .map_err(|_| {
            "无法读取 ZCode 系统凭据密钥，请使用登录 ZCode 的 Windows 用户。".to_string()
        })?;
        let stored = &*credential;
        let encoded = if stored.CredentialBlobSize == 86 && !stored.CredentialBlob.is_null() {
            let blob = std::slice::from_raw_parts(stored.CredentialBlob, 86);
            let utf16: Vec<u16> = blob
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16(&utf16).map_err(|_| "ZCode 系统凭据密钥编码非法".to_string())
        } else {
            Err("ZCode 系统凭据密钥长度非法".to_string())
        };
        CredFree(credential.cast());
        let encoded = encoded?;
        b64url(&encoded)?
            .try_into()
            .map_err(|_| "ZCode 系统凭据密钥长度非法".to_string())
    }
}

#[cfg(not(windows))]
fn read_os_key() -> Result<[u8; 32], String> {
    Err(UNSUPPORTED_CREDENTIAL_FORMAT.into())
}

/// 用与 ZCode 相同的密钥派生方式加密字符串。
pub fn encrypt(plain: &str) -> Result<String, String> {
    let key_bytes = derive_key();
    let key = Key::<Aes256Gcm>::from_slice(&key_bytes);
    let cipher = Aes256Gcm::new(key);

    let mut nonce_bytes = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let combined = cipher
        .encrypt(nonce, plain.as_bytes())
        .map_err(|_| "加密失败".to_string())?;
    if combined.len() < TAG_LEN {
        return Err("加密结果非法".into());
    }
    let split_at = combined.len() - TAG_LEN;
    let (ct, tag) = combined.split_at(split_at);

    let enc = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    Ok(format!(
        "{}{}.{}.{}",
        PREFIX,
        enc.encode(nonce_bytes),
        enc.encode(tag),
        enc.encode(ct)
    ))
}

pub fn is_encrypted(token: &str) -> bool {
    token.starts_with(PREFIX)
        || token.starts_with(ENV_PREFIX)
        || (cfg!(windows) && token.starts_with(OS_PREFIX))
}

pub fn ensure_supported_credentials(creds: &Value) -> Result<(), String> {
    let fields = creds
        .as_object()
        .ok_or_else(|| "credentials 必须是 JSON 对象".to_string())?;
    if fields
        .values()
        .filter_map(Value::as_str)
        .any(|field| field.starts_with(ENCRYPTED_PREFIX) && !is_encrypted(field))
    {
        return Err(UNSUPPORTED_CREDENTIAL_FORMAT.into());
    }
    Ok(())
}

fn b64url(s: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(s))
        .map_err(|e| format!("base64 解码失败：{}", e))
}

/// 保留实际 OAuth 标识以读取对应资料；zai_cn 属于国内 bigmodel family。
fn extract_oauth_provider(creds: &Value) -> Option<String> {
    if let Some(raw) = creds.get("oauth:active_provider") {
        let plain = decrypt(raw.as_str()?).ok()?;
        return match plain.trim() {
            "zai" => Some("zai".into()),
            "bigmodel" => Some("bigmodel".into()),
            "zai_cn" => Some("zai_cn".into()),
            _ => None,
        };
    }
    if creds.get("oauth:zai:user_info").is_some() {
        Some("zai".into())
    } else if creds.get("oauth:zai_cn:user_info").is_some() {
        Some("zai_cn".into())
    } else if creds.get("oauth:bigmodel:user_info").is_some() {
        Some("bigmodel".into())
    } else {
        Some("zai".into())
    }
}

/// 显式指定供应商时只使用该供应商；老凭据没有此字段时兼容 Z.ai。
pub fn extract_provider_family(creds: &Value) -> Option<String> {
    extract_oauth_provider(creds).map(|provider| {
        if provider == "zai_cn" {
            "bigmodel".into()
        } else {
            provider
        }
    })
}

/// 从 credentials.json 解出当前供应商资料，兼容新版 rawProfile 包装。
pub fn extract_user_info(creds: &Value) -> Option<UserInfo> {
    let provider = extract_oauth_provider(creds)?;
    let key = format!("oauth:{}:user_info", provider);
    let raw = creds.get(&key).and_then(Value::as_str)?;
    let dec = decrypt(raw).ok()?;
    let info: Value = serde_json::from_str(&dec).ok()?;
    let pick = |keys: &[&str], allow_number: bool| {
        [&info, &info["rawProfile"]].into_iter().find_map(|source| {
            keys.iter().find_map(|key| match source.get(*key)? {
                Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                Value::Number(n) if allow_number => Some(n.to_string()),
                _ => None,
            })
        })
    };
    Some(UserInfo {
        user_id: pick(&["user_id", "userId", "id", "customerNumber", "sub"], true),
        email: pick(&["email", "mail"], false),
        phone: pick(
            &[
                "phone",
                "phone_number",
                "phoneNumber",
                "mobile",
                "mobile_phone",
                "mobilePhone",
            ],
            false,
        ),
        avatar: pick(&["avatar", "avatarUrl", "picture"], false),
        name: pick(&["displayName", "name", "nickName"], false)
            .or_else(|| pick(&["username"], false)),
    })
}

/// 从 credentials.json 里解出 zcodejwttoken（用于调用 billing 接口）。
pub fn extract_jwt_token(creds: &serde_json::Value) -> Option<String> {
    let raw = creds.get("zcodejwttoken").and_then(|v| v.as_str())?;
    decrypt(raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Produced independently with Node's crypto.createCipheriv('aes-256-gcm').
    const V2_BODY: &str = "4bb06f8e4e3a7715d201d573:AAECAwQFBgcICQoL.Bd9Pyp518lgJtDUMm092cA.fuiRBGh7vGQUx5fuhzYY15RP0_w";

    #[test]
    fn v2_matches_zcode_aes_gcm_and_checks_key_fingerprint() {
        assert_eq!(
            decrypt_v2(V2_BODY, &[7; 32]).unwrap(),
            "fixture-current-user"
        );
        assert!(decrypt_v2(V2_BODY, &[8; 32]).is_err());
        assert!(decrypt_v2(&V2_BODY.replace("4bb06f", "invalid"), &[7; 32]).is_err());
        assert!(decrypt_v2(&V2_BODY.replace("Bd9P", "Ad9P"), &[7; 32]).is_err());
        assert!(decrypt_v2(&V2_BODY.replace("fuiR", "euiR"), &[7; 32]).is_err());
        assert!(decrypt_v2("missing-envelope", &[7; 32]).is_err());
    }

    #[test]
    fn legacy_credentials_still_roundtrip_and_unknown_formats_stay_blocked() {
        let encrypted = encrypt("旧账号 fixture").unwrap();
        assert!(encrypted.starts_with(PREFIX));
        assert_eq!(decrypt(&encrypted).unwrap(), "旧账号 fixture");
        for token in ["enc:v2:fixture", "enc:v2:unknown:fixture", "enc:v3:fixture"] {
            assert_eq!(decrypt(token).unwrap_err(), UNSUPPORTED_CREDENTIAL_FORMAT);
            assert!(ensure_supported_credentials(&serde_json::json!({ "token": token })).is_err());
        }
    }
}
