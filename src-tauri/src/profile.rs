//! 账号档案库：读取/写入 credentials.json 的快照。
//!
//! 路径与数据格式与 Python 版完全一致，已保存的档案可被任一版本接管：
//!   - 凭据文件:  ~/.zcode/v2/credentials.json
//!   - 身份指纹:  当前供应商 user_info / zcodejwttoken 中的账号标识
//!   - 档案库:    ~/.zcode/v2/account-profiles/profiles.json (+ credentials.{id}.json)
//!   - 备份:      ~/.zcode/v2/account-backups/credentials.switch.{ts}.json

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::{crypto, jwt};

/// 命令错误类型：Tauri 2 要求返回的错误实现 Serialize + Into<InvokeError>。
/// 这里把错误序列化成字符串返回给前端。
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    Msg(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.to_string().as_ref())
    }
}

/// 把任何可显示的错误转成 AppError::Msg
fn err<E: std::fmt::Display>(e: E) -> AppError {
    AppError::Msg(e.to_string())
}

type R<T> = std::result::Result<T, AppError>;

// --------------------------------------------------------------------------- //
//  路径
//
//  ZCode 把"设置目录"和"数据目录"拆成两套（见 out/main/index.js）：
//    - setting.json        → getSettingsDir() = (HOME‖USERPROFILE)/.zcode/v2
//                            **永远 home 基址，不受 dataBaseDir 影响**
//    - credentials.json    → getCredentialsFile = J() = getDataBaseDir()/.zcode/v2
//      config.json         → J() 同上
//
//  getDataBaseDir() = dataBaseDir(读 setting.json) ‖ ZCODE_DATA_BASE_DIR 环境变量
//                     ‖ HOME 环境变量 ‖ os.homedir()
//
//  **为什么必须这样**：用户可以在 ZCode 设置里把数据目录改到别的盘（如
//  `dataBaseDir: "D:\\AppGallery\\Zcode"`），于是 ZCode 把 credentials/config 读写到
//  `D:\AppGallery\Zcode\.zcode\v2`，但 setting.json 仍在 `C:\Users\xxx\.zcode\v2`。
//  之前 switcher 把所有文件写死到 home，导致 credentials/config 落到 ZCode 看不到的盘 ——
//  表现为"任何账号都切不了"（自己的、导入的、所有模式都一样）。
//
//  注意：加密密钥派生用的是 os.homedir()（= USERPROFILE），所以 crypto.rs 仍用
//  dirs::home_dir()，**不要**改成这里的函数。
// --------------------------------------------------------------------------- //

/// home 基址：HOME 环境变量 → USERPROFILE 环境变量 → dirs::home_dir()
/// （对应 ZCode 的 resolveUserHomeDir：`process.env.HOME || process.env.USERPROFILE || homedir`）
fn home_base_dir() -> R<PathBuf> {
    for key in ["HOME", "USERPROFILE"] {
        if let Ok(v) = std::env::var(key) {
            let t = v.trim();
            if !t.is_empty() && looks_like_native_path(t) {
                return Ok(PathBuf::from(t));
            }
        }
    }
    dirs::home_dir().ok_or_else(|| AppError::Msg("找不到用户主目录".into()))
}

/// 设置目录：跟 ZCode getSettingsDir 一致 = home/.zcode/v2。setting.json 永远在这里。
pub fn zcode_settings_dir() -> R<PathBuf> {
    Ok(home_base_dir()?.join(".zcode").join("v2"))
}

/// 从 setting.json 读 `dataBaseDir`（ZCode 设置里的"数据目录"覆盖）。没有/读不到/空 → None。
fn data_base_dir_from_setting() -> Option<PathBuf> {
    let path = zcode_settings_dir().ok()?.join("setting.json");
    let text = fs::read_to_string(&path).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let d = v.get("dataBaseDir")?.as_str()?.trim();
    if d.is_empty() || !looks_like_native_path(d) {
        None
    } else {
        Some(PathBuf::from(d))
    }
}

/// 数据基址：跟 ZCode getDataBaseDir 一致
///   dataBaseDir(setting.json) → ZCODE_DATA_BASE_DIR 环境变量 → HOME → USERPROFILE → homedir
pub fn zcode_data_base_dir() -> R<PathBuf> {
    if let Some(d) = data_base_dir_from_setting() {
        return Ok(d);
    }
    if let Ok(v) = std::env::var("ZCODE_DATA_BASE_DIR") {
        let t = v.trim();
        if !t.is_empty() && looks_like_native_path(t) {
            return Ok(PathBuf::from(t));
        }
    }
    home_base_dir()
}

/// 是否是原生路径（Windows 下要求带盘符 `C:\` 或 UNC `\\`，避免把 git-bash 的
/// MSYS 风格 `/c/Users/xxx` 误当成可用路径——ZCode（GUI 启动）也只会看到原生路径）。
/// 非 Windows 平台一律放行（绝对路径即可）。
fn looks_like_native_path(p: &str) -> bool {
    #[cfg(windows)]
    {
        let bytes = p.as_bytes();
        let drive = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/');
        let unc = p.starts_with("\\\\");
        drive || unc
    }
    #[cfg(not(windows))]
    {
        p.starts_with('/')
    }
}

/// 数据目录：credentials.json / config.json / 我们的档案库 / 备份都在这里。
pub fn zcode_v2_dir() -> R<PathBuf> {
    Ok(zcode_data_base_dir()?.join(".zcode").join("v2"))
}

/// setting.json 的完整路径（设置目录，home 基址）。
pub fn setting_file() -> R<PathBuf> {
    Ok(zcode_settings_dir()?.join("setting.json"))
}

pub fn credentials_file() -> R<PathBuf> {
    Ok(zcode_v2_dir()?.join("credentials.json"))
}

fn config_file() -> R<PathBuf> {
    Ok(zcode_v2_dir()?.join("config.json"))
}

/// 档案库放在**设置目录（home，稳定）**而非数据目录：
/// 这样用户即便改了 ZCode 的 dataBaseDir，已保存的账号档案也不会丢；
/// 且老版本本就把档案写在 home，升级后能继续看到原有档案。
fn profiles_dir() -> R<PathBuf> {
    Ok(zcode_settings_dir()?.join("account-profiles"))
}

fn profiles_index() -> R<PathBuf> {
    Ok(profiles_dir()?.join("profiles.json"))
}

fn backup_dir() -> R<PathBuf> {
    Ok(zcode_settings_dir()?.join("account-backups"))
}

// --------------------------------------------------------------------------- //
//  数据结构
// --------------------------------------------------------------------------- //
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub avatar: String,
    pub cred_hash: String,
    #[serde(default)]
    pub cred_file: String,
    pub created_at: f64,
    pub updated_at: f64,

    /// `"zai"` | `"bigmodel"` —— 这个账号在 ZCode 里属于哪条 provider family。
    /// 用于切号时把 `setting.json.providerFamilyDomain` 锁回对应值。
    /// 老档案没这字段，按"zai"兜底。
    #[serde(default)]
    pub family: String,

    /// `"oauth"` | `"apikey"` —— 这个账号的登录方式。
    /// - `oauth`：credentials.json 里有 zcodejwttoken，apiKey 由 ZCode 自己从凭据派生
    /// - `apikey`：用户自带 Z.ai / BigModel API Key，apiKey 直接存在 config.json 里
    /// 老档案没这字段，按"oauth"兜底。
    #[serde(default)]
    pub mode: String,

    /// 捕获时刻 `config.json.provider.<id>.options.apiKey` 的快照，覆盖 ZCode 6 条内置
    /// provider。切号时按存的值原样写回。仅 apikey 模式真正会用到这里的值；oauth 模式
    /// 切号仍以 credentials.json 解出的 JWT 为准（不依赖这个快照），但这里也会存以便回溯。
    #[serde(default)]
    pub provider_api_keys: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileView {
    #[serde(flatten)]
    pub profile: Profile,
    pub active: bool,
    /// 显示用的短 id
    pub short_id: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PortableAccount {
    pub schema: String,
    pub exported_at: f64,
    pub profile: PortableProfile,
    pub credentials: Value,
    /// `"zai"` | `"bigmodel"` —— 老导出 JSON 没这字段，导入时按 credentials 现场推断。
    #[serde(default)]
    pub family: String,
    /// `"oauth"` | `"apikey"` —— 同上。
    #[serde(default)]
    pub mode: String,
    /// 老导出 JSON 没这字段，导入时空 map；apikey 账号靠这里才能还原 apiKey。
    #[serde(default)]
    pub provider_api_keys: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PortableAccountBundle {
    pub schema: String,
    pub exported_at: f64,
    pub accounts: Vec<PortableAccount>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PortableProfile {
    pub name: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub avatar: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BatchImportReport {
    pub imported: usize,
    pub skipped: usize,
    pub failed: usize,
    pub messages: Vec<String>,
}

// --------------------------------------------------------------------------- //
//  工具函数
// --------------------------------------------------------------------------- //
fn now_ts() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

fn safe_export_file_name(name: &str, fallback: &str, index: usize) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push('_');
        }
    }
    let base = if out.trim_matches('_').is_empty() {
        fallback.to_string()
    } else {
        out.trim_matches('_').chars().take(36).collect()
    };
    format!("{:03}-{}-{}.json", index + 1, base, fallback)
}

fn short_id(uid: &str) -> String {
    if uid.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = uid.chars().collect();
    if chars.len() <= 10 {
        uid.to_string()
    } else {
        let head: String = chars[..6].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{}…{}", head, tail)
    }
}

#[derive(Debug, Clone, Default)]
struct AccountIdentity {
    family: String,
    user_id: String,
    name: String,
    email: String,
    phone: String,
    avatar: String,
}

impl AccountIdentity {
    fn key(&self) -> Option<String> {
        let key = identity_key(&self.email, &self.phone).or_else(|| {
            let user_id = self.user_id.trim();
            (!user_id.is_empty()).then(|| format!("uid:{}", user_id))
        })?;
        // 保留旧 Z.ai 档案的 ID 算法，其他供应商使用独立命名空间。
        if self.family.is_empty() || self.family == "zai" {
            Some(key)
        } else {
            Some(format!("{}:{}", self.family, key))
        }
    }

    fn matches_profile(&self, profile: &Profile) -> bool {
        let family = if profile.family.is_empty() {
            "zai"
        } else {
            &profile.family
        };
        if self.family != family {
            return false;
        }
        if !self.user_id.is_empty() && self.user_id == profile.user_id {
            return true;
        }
        // 旧档案可能从 config.json 留下了过期 user_id，仍兼容原来的联系方式匹配。
        let Some(key) = identity_key(&self.email, &self.phone) else {
            return false;
        };
        identity_key(&profile.email, &profile.phone).as_deref() == Some(key.as_str())
    }
}

/// ZCode 6 条内置 provider，按 family 分组。
/// 每个 family 三条：无后缀（自带 API Key 入口）/ -start-plan / -coding-plan。
const BUILTIN_PROVIDERS_BY_FAMILY: &[(&str, [&str; 3])] = &[
    (
        "zai",
        [
            "builtin:zai",
            "builtin:zai-start-plan",
            "builtin:zai-coding-plan",
        ],
    ),
    (
        "bigmodel",
        [
            "builtin:bigmodel",
            "builtin:bigmodel-start-plan",
            "builtin:bigmodel-coding-plan",
        ],
    ),
];

fn all_builtin_provider_ids() -> impl Iterator<Item = &'static str> {
    BUILTIN_PROVIDERS_BY_FAMILY
        .iter()
        .flat_map(|(_, ids)| ids.iter().copied())
}

/// 从 credentials.json 字节里读出 `oauth:active_provider`，得到当前账号属于哪条 family。
/// 返回 `"zai"`/`"bigmodel"`，无法识别返回 None。
fn extract_active_provider_family(cred_bytes: &[u8]) -> Option<String> {
    let creds: Value = serde_json::from_slice(cred_bytes).ok()?;
    crate::crypto::extract_provider_family(&creds)
}

/// 读当前 `~/.zcode/v2/config.json`，把 6 条 builtin provider 的 `options.apiKey`
/// 拍成 `provider_id -> apiKey` 的 map（空字符串也照存）。读不到返回空 map。
fn read_current_provider_api_keys() -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(path) = config_file() else {
        return out;
    };
    let Ok(text) = fs::read_to_string(&path) else {
        return out;
    };
    let Ok(cfg) = serde_json::from_str::<Value>(&text) else {
        return out;
    };
    let Some(providers) = cfg.get("provider").and_then(|v| v.as_object()) else {
        return out;
    };
    for id in all_builtin_provider_ids() {
        let Some(prov) = providers.get(id) else {
            continue;
        };
        let api_key = prov
            .get("options")
            .and_then(|v| v.get("apiKey"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        out.insert(id.to_string(), api_key);
    }
    out
}

/// 账号元数据：决定切号时怎么写 config.json 和 setting.json。
#[derive(Debug, Clone)]
struct AccountMetadata {
    /// `"zai"` | `"bigmodel"` —— 没识别出来就是空串（兜底当 zai）。
    family: String,
    /// `"oauth"` | `"apikey"` —— 没识别出来就是空串（兜底当 oauth）。
    mode: String,
    /// 当时 config.json 里 6 条 builtin provider 的 apiKey 快照（空字符串也存）。
    provider_api_keys: std::collections::BTreeMap<String, String>,
}

/// 综合 credentials.json + 当前 config.json 判断这个账号的 family / mode / 各 provider apiKey 快照。
///
/// 优先级：
/// 1. credentials 有可解密 JWT → mode=oauth；family 取 `oauth:active_provider`（兜底 zai）
/// 2. 没 JWT，但 `builtin:zai.options.apiKey` 非空 → mode=apikey, family=zai
/// 3. 没 JWT，但 `builtin:bigmodel.options.apiKey` 非空 → mode=apikey, family=bigmodel
/// 4. 都没有 → 空（按 oauth/zai 兜底，跟老版本行为一致）
fn detect_account_metadata(cred_bytes: &[u8]) -> AccountMetadata {
    let provider_api_keys = read_current_provider_api_keys();
    let has_jwt = matches!(zcode_jwt_from_credentials(cred_bytes), Ok(Some(_)));

    let (family, mode) = if has_jwt {
        let fam = extract_active_provider_family(cred_bytes).unwrap_or_else(|| "zai".to_string());
        (fam, "oauth".to_string())
    } else if provider_api_keys
        .get("builtin:zai")
        .map(|s| !s.is_empty())
        .unwrap_or(false)
    {
        ("zai".to_string(), "apikey".to_string())
    } else if provider_api_keys
        .get("builtin:bigmodel")
        .map(|s| !s.is_empty())
        .unwrap_or(false)
    {
        ("bigmodel".to_string(), "apikey".to_string())
    } else {
        (String::new(), String::new())
    };

    AccountMetadata {
        family,
        mode,
        provider_api_keys,
    }
}

/// 从 Profile 字段（含老档案兜底）反推切号要用的 family/mode。
fn effective_family_mode(profile: &Profile) -> (String, String) {
    let family = if profile.family.is_empty() {
        "zai".to_string()
    } else {
        profile.family.clone()
    };
    let mode = if profile.mode.is_empty() {
        "oauth".to_string()
    } else {
        profile.mode.clone()
    };
    (family, mode)
}

/// 从 credentials.json 字节里解密出账号身份。
fn extract_identity_from_credentials(cred_bytes: &[u8]) -> AccountIdentity {
    let Ok(creds) = serde_json::from_slice::<Value>(cred_bytes) else {
        return AccountIdentity::default();
    };
    let Some(family) = crate::crypto::extract_provider_family(&creds) else {
        return AccountIdentity::default();
    };
    let mut identity = AccountIdentity {
        family,
        ..AccountIdentity::default()
    };
    if let Some(info) = crate::crypto::extract_user_info(&creds) {
        identity.user_id = info.user_id.unwrap_or_default();
        identity.name = info.name.unwrap_or_default();
        identity.email = info.email.unwrap_or_default();
        identity.phone = info.phone.unwrap_or_default();
        identity.avatar = info.avatar.unwrap_or_default();
    }
    if identity.user_id.is_empty() {
        identity.user_id = crate::crypto::extract_jwt_token(&creds)
            .and_then(|token| jwt::extract_user_id(&token))
            .unwrap_or_default();
    }
    identity
}

fn decrypt_portable_credentials(value: Value) -> R<Value> {
    crypto::ensure_supported_credentials(&value).map_err(AppError::Msg)?;
    let Value::Object(map) = value else {
        return Err(AppError::Msg("credentials 必须是 JSON 对象".into()));
    };
    let mut out = Map::with_capacity(map.len());
    for (key, value) in map {
        let converted = match value {
            Value::String(s) if crate::crypto::is_encrypted(&s) => {
                Value::String(crate::crypto::decrypt(&s).map_err(AppError::Msg)?)
            }
            other => other,
        };
        out.insert(key, converted);
    }
    Ok(Value::Object(out))
}

fn encrypt_portable_credentials(value: Value) -> R<Vec<u8>> {
    crypto::ensure_supported_credentials(&value).map_err(AppError::Msg)?;
    let Value::Object(map) = value else {
        return Err(AppError::Msg("credentials 必须是 JSON 对象".into()));
    };
    let mut out = Map::with_capacity(map.len());
    for (key, value) in map {
        let converted = match value {
            Value::String(s) => Value::String(crate::crypto::encrypt(&s).map_err(AppError::Msg)?),
            other => other,
        };
        out.insert(key, converted);
    }
    serde_json::to_vec_pretty(&Value::Object(out)).map_err(AppError::from)
}

/// 默认账号名：优先用户名(name)，其次邮箱名（@ 前部分），再其次手机号，最后短 user_id。
fn default_name(name: &str, email: &str, phone: &str, user_id: &str) -> String {
    let n = name.trim();
    if !n.is_empty() {
        return n.to_string();
    }
    if let Some(at) = email.find('@') {
        return email[..at].to_string();
    }
    if !email.is_empty() {
        return email.to_string();
    }
    if !phone.is_empty() {
        return format!("账号 {}", phone);
    }
    if !user_id.is_empty() {
        return format!("账号 {}", short_id(user_id));
    }
    format!("账号 {}", chrono::Local::now().format("%m%d-%H%M"))
}

fn normalize_email(email: &str) -> String {
    email.trim().to_ascii_lowercase()
}

fn normalize_phone(phone: &str) -> String {
    phone.chars().filter(|ch| ch.is_ascii_digit()).collect()
}

fn identity_key(email: &str, phone: &str) -> Option<String> {
    let email = normalize_email(email);
    if !email.is_empty() {
        return Some(format!("email:{}", email));
    }
    let phone = normalize_phone(phone);
    if !phone.is_empty() {
        return Some(format!("phone:{}", phone));
    }
    None
}

fn account_label(identity: &AccountIdentity) -> String {
    let email = normalize_email(&identity.email);
    if !email.is_empty() {
        return format!("邮箱 {}", email);
    }
    let phone = normalize_phone(&identity.phone);
    if !phone.is_empty() {
        return format!("手机号 {}", phone);
    }
    if !identity.user_id.is_empty() {
        return format!("用户 ID {}", short_id(&identity.user_id));
    }
    "未知账号".to_string()
}

/// 原子写入：先写 .tmp 再 rename，避免写一半导致文件损坏。
fn atomic_write(path: &Path, data: &[u8]) -> R<()> {
    let mut tmp = path.to_path_buf();
    tmp.set_extension("tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// 原地 truncate + 写入新内容，**不**用 tmp+rename。
///
/// 用途：让 ZCode 的 fs.watch（chokidar 类）识别成"同一个文件 modify"，
/// 等同于用户在 notepad 里 Ctrl+S 的事件。atomic rename 会换 inode，
/// 部分 watcher 实现会因此漏掉变化。
///
/// 代价：写到一半崩溃可能让 config.json 残缺。对于切号场景，这点损失换无感切换值得；
/// 真坏了再次启动 ZCode 会失败，用户重切一次就好。
fn write_in_place(path: &Path, data: &[u8]) -> R<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)?;
    f.write_all(data)?;
    f.sync_all()?;
    Ok(())
}

// --------------------------------------------------------------------------- //
//  仓库操作
// --------------------------------------------------------------------------- //

/// 读取索引；文件不存在或损坏则返回空列表。
fn load_index() -> Vec<Profile> {
    profiles_dir()
        .and_then(|dir| load_index_at(&dir))
        .unwrap_or_default()
}

fn load_index_at(dir: &Path) -> R<Vec<Profile>> {
    match fs::read(dir.join("profiles.json")) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

fn save_index(profiles: &[Profile]) -> R<()> {
    save_index_at(&profiles_dir()?, profiles)
}

fn save_index_at(dir: &Path, profiles: &[Profile]) -> R<()> {
    fs::create_dir_all(dir)?;
    let data = serde_json::to_string_pretty(profiles)?;
    atomic_write(&dir.join("profiles.json"), data.as_bytes())
}

fn current_identity() -> Option<AccountIdentity> {
    let cred_bytes = fs::read(credentials_file().ok()?).ok()?;
    let (state, identity) = inspect_current_credentials(&cred_bytes);
    matches!(state, CredentialState::Ready).then_some(identity)
}

fn find_profile_by_identity<'a>(
    profiles: &'a [Profile],
    identity: &AccountIdentity,
) -> Option<&'a Profile> {
    profiles.iter().find(|p| identity.matches_profile(p))
}

fn update_profile_from_capture(
    dir: &Path,
    profile: &mut Profile,
    final_name: String,
    user_id: String,
    email: String,
    phone: String,
    avatar: String,
    cred_hash: String,
    cred_bytes: &[u8],
    metadata: &AccountMetadata,
) -> R<Profile> {
    if !profile.cred_file.is_empty() {
        fs::write(dir.join(&profile.cred_file), cred_bytes)?;
    }
    profile.name = final_name;
    profile.user_id = user_id;
    profile.email = email;
    profile.phone = phone;
    if !avatar.is_empty() {
        profile.avatar = avatar;
    }
    profile.cred_hash = cred_hash;
    profile.updated_at = now_ts();
    // 重新捕获也刷新登录方式 / 各 provider apiKey 快照（覆盖旧值，因为这次才是最新状态）
    profile.family = metadata.family.clone();
    profile.mode = metadata.mode.clone();
    profile.provider_api_keys = metadata.provider_api_keys.clone();
    Ok(profile.clone())
}

fn read_optional(path: &Path) -> R<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn validate_switch_credentials(target: &[u8], previous: Option<&[u8]>) -> R<()> {
    for bytes in std::iter::once(target).chain(previous) {
        let parsed = serde_json::from_slice(bytes)?;
        crypto::ensure_supported_credentials(&parsed).map_err(AppError::Msg)?;
    }
    Ok(())
}

struct FileChange {
    path: PathBuf,
    old: Option<Vec<u8>>,
    new: Vec<u8>,
    in_place: bool,
}

impl FileChange {
    fn write(&self, bytes: &[u8]) -> R<()> {
        if self.in_place {
            write_in_place(&self.path, bytes)
        } else {
            atomic_write(&self.path, bytes)
        }
    }

    fn restore(&self) -> R<()> {
        match &self.old {
            Some(bytes) => self.write(bytes),
            None => match fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.into()),
            },
        }
    }
}

fn apply_switch_changes(changes: &[FileChange]) -> R<()> {
    for change in changes {
        if read_optional(&change.path)? != change.old {
            return Err(AppError::Msg("切换期间 ZCode 配置已变化，请重试。".into()));
        }
    }
    for (idx, change) in changes.iter().enumerate() {
        if let Err(error) = change.write(&change.new) {
            // An in-place write can fail after truncation. Restore it as well as earlier writes.
            let restore_count = idx + usize::from(change.in_place);
            let restore_failed = changes[..restore_count]
                .iter()
                .rev()
                .fold(false, |failed, change| change.restore().is_err() || failed);
            if restore_failed {
                return Err(AppError::Msg(format!(
                    "{error}；部分文件未能回滚，请检查 account-backups。"
                )));
            }
            return Err(error);
        }
    }
    Ok(())
}

fn zcode_jwt_from_credentials(cred_bytes: &[u8]) -> R<Option<String>> {
    let creds: Value = serde_json::from_slice(cred_bytes)?;
    Ok(crate::crypto::extract_jwt_token(&creds)
        .map(|token| token.trim().to_string())
        .filter(|token| token.starts_with("eyJ")))
}

/// 切号时把 config.json 里目标 family 的 builtin provider apiKey 改成对的值。
///
/// **endpoint 关键区别**（jq 实测两条 provider 名字都叫 "Z.ai - Coding Plan"，靠 baseURL 区分）：
///   - `builtin:{family}-start-plan` → `zcode.z.ai/.../zcode-plan/anthropic`：**plan 入口**，
///     用 zcodejwttoken。无论买的是 Start 还是 Coding Plan 都走这条，等级由服务端按 token 判定。
///   - `builtin:{family}-coding-plan` → `api.z.ai/api/anthropic`：**自带 API Key 入口**，
///     塞 zcodejwttoken 不工作，还会冒出一个重复的 "Coding Plan" 条目。
///   - `builtin:{family}`（无后缀）→ 同为自带 API Key 入口。
///
/// - `mode == "oauth"`：JWT **只写 start-plan**。同时清空 coding-plan / 无后缀入口的
///   apiKey。ZCode 3.1.4 在 oauth 模式下仍会优先选择带非空 apiKey 的 coding-plan，
///   如果这里保留旧 API Key，就会切到新账号后仍走旧账号/旧额度状态。
/// - `mode == "apikey"`：从 profile 存的 `stored_keys` 里取 `builtin:{family}` 的值写回。
///
/// 其它 family 的 provider 一律不动。
fn prepare_config_provider_keys_update(
    cred_bytes: &[u8],
    family: &str,
    mode: &str,
    stored_keys: &std::collections::BTreeMap<String, String>,
) -> R<Option<FileChange>> {
    let path = config_file()?;
    if !path.exists() {
        return Ok(None);
    }

    // (provider_id, 要写入的 apiKey)；另有切到 oauth 时必须清空的 API Key 入口。
    let mut target_writes: Vec<(String, String)> = Vec::new();
    let mut clear_api_key_targets: Vec<String> = Vec::new();
    let plan_start = format!("builtin:{}-start-plan", family);
    let plan_coding = format!("builtin:{}-coding-plan", family);
    let plain_key = format!("builtin:{}", family);

    if mode == "oauth" {
        let Some(jwt) = zcode_jwt_from_credentials(cred_bytes)? else {
            return Ok(None);
        };
        target_writes.push((plan_start, jwt));
        // coding-plan / 无后缀 都是 api.z.ai 入口；oauth 切号时不能保留旧 API Key，
        // 否则 ZCode 会优先走 coding-plan 而不是 start-plan。
        clear_api_key_targets.push(plan_coding);
        clear_api_key_targets.push(plain_key);
    } else if mode == "apikey" {
        let Some(apikey) = stored_keys.get(&plain_key) else {
            return Ok(None);
        };
        if apikey.is_empty() {
            return Ok(None);
        }
        target_writes.push((plain_key, apikey.clone()));
    } else {
        return Ok(None);
    }

    let old = fs::read(&path)?;
    let mut cfg: Value = serde_json::from_slice(&old)?;
    let Some(providers) = cfg.get_mut("provider").and_then(Value::as_object_mut) else {
        return Ok(None);
    };

    let mut changed = false;
    for (target_id, target_val) in &target_writes {
        let Some(prov) = providers.get_mut(target_id) else {
            continue;
        };
        let Some(options) = prov.get_mut("options").and_then(Value::as_object_mut) else {
            continue;
        };
        if options.get("apiKey").and_then(Value::as_str) == Some(target_val.as_str()) {
            continue;
        }
        options.insert("apiKey".to_string(), Value::String(target_val.clone()));
        changed = true;
    }
    for target_id in &clear_api_key_targets {
        let Some(prov) = providers.get_mut(target_id) else {
            continue;
        };
        let Some(options) = prov.get_mut("options").and_then(Value::as_object_mut) else {
            continue;
        };
        let has_api_key = options
            .get("apiKey")
            .and_then(Value::as_str)
            .map(|k| !k.is_empty())
            .unwrap_or(false);
        if has_api_key {
            options.insert("apiKey".to_string(), Value::String(String::new()));
            changed = true;
        }
    }

    if !changed {
        return Ok(None);
    }
    let new = serde_json::to_vec_pretty(&cfg)?;
    Ok(Some(FileChange {
        path,
        old: Some(old),
        new,
        in_place: true,
    }))
}

/// 按账号的 family/mode patch `setting.json`：
/// - `providerFamilyDomain = family`：让 ZCode 不禁用本 family 的 provider
/// - `modelProviderFamilyModes[family]`：ZCode 的 `m5` filter 用这个值决定走 plan 还是
///   apikey provider —— `"oauth"` 走 `builtin:<family>-start-plan`；**任何其它值或缺失**
///   都走 `builtin:<family>`（apikey 入口）
///   - oauth 模式 → 强制写入 `"oauth"`
///   - apikey 模式 → 主动**删掉**该 key（包括之前 oauth 切号时写入的"oauth"），让 ZCode
///     退回 apikey 路由
///
/// 已经一致或 setting.json 不存在就跳过；存在但不可解析时不切换。
fn prepare_setting_route_update(family: &str, mode: &str) -> R<Option<FileChange>> {
    if family.is_empty() {
        return Ok(None);
    }
    // setting.json 在设置目录（home 基址），跟数据目录可能不同盘。
    let path = setting_file()?;
    if !path.exists() {
        return Ok(None);
    }
    let old = fs::read(&path)?;
    let mut s: Value = serde_json::from_slice(&old)?;
    let obj = s
        .as_object_mut()
        .ok_or_else(|| AppError::Msg("ZCode 设置格式无效。".into()))?;

    let mut changed = false;

    // providerFamilyDomain = family
    if obj.get("providerFamilyDomain").and_then(Value::as_str) != Some(family) {
        obj.insert(
            "providerFamilyDomain".to_string(),
            Value::String(family.to_string()),
        );
        changed = true;
    }

    // modelProviderFamilyModes[family]
    match mode {
        "oauth" => {
            let modes = obj
                .entry("modelProviderFamilyModes".to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            let modes_obj = modes
                .as_object_mut()
                .ok_or_else(|| AppError::Msg("ZCode 供应商设置格式无效。".into()))?;
            if modes_obj.get(family).and_then(Value::as_str) != Some("oauth") {
                modes_obj.insert(family.to_string(), Value::String("oauth".into()));
                changed = true;
            }
        }
        "apikey" => {
            // 主动删 family 那一项，让 ZCode 退回 apikey 路由
            if let Some(modes_obj) = obj
                .get_mut("modelProviderFamilyModes")
                .and_then(Value::as_object_mut)
            {
                if modes_obj.remove(family).is_some() {
                    changed = true;
                }
            }
        }
        _ => {}
    }

    if !changed {
        return Ok(None);
    }
    let new = serde_json::to_vec_pretty(&s)?;
    Ok(Some(FileChange {
        path,
        old: Some(old),
        new,
        in_place: true,
    }))
}

// --------------------------------------------------------------------------- //
//  对外命令
// --------------------------------------------------------------------------- //

/// 列出所有档案，并标记当前活跃的那个。
#[tauri::command]
pub fn list_profiles() -> R<Vec<ProfileView>> {
    let profiles = load_index();
    let identity = current_identity();
    let views = profiles
        .into_iter()
        .map(|p| {
            let active = identity
                .as_ref()
                .map(|identity| identity.matches_profile(&p))
                .unwrap_or(false);
            let short_id = short_id(&p.user_id);
            ProfileView {
                profile: p,
                active,
                short_id,
            }
        })
        .collect();
    Ok(views)
}

/// 返回当前登录状态：是否已登录、当前账号名（若已识别）。
#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CredentialState {
    Missing,
    Ready,
    UnsupportedFormat,
    Unrecognized,
}

fn inspect_current_credentials(bytes: &[u8]) -> (CredentialState, AccountIdentity) {
    let Ok(creds) = serde_json::from_slice(bytes) else {
        return (CredentialState::Unrecognized, AccountIdentity::default());
    };
    if let Err(error) = crypto::ensure_supported_credentials(&creds) {
        let state = if error == crypto::UNSUPPORTED_CREDENTIAL_FORMAT {
            CredentialState::UnsupportedFormat
        } else {
            CredentialState::Unrecognized
        };
        return (state, AccountIdentity::default());
    }
    let identity = extract_identity_from_credentials(bytes);
    let state = if identity.key().is_some() {
        CredentialState::Ready
    } else {
        CredentialState::Unrecognized
    };
    (state, identity)
}

#[derive(Serialize)]
pub struct CurrentStatus {
    pub logged_in: bool,
    pub credential_state: CredentialState,
    pub active_profile_id: Option<String>,
    pub active_profile_name: Option<String>,
    pub current_username: String,
    pub current_email: String,
    pub current_phone: String,
}

#[tauri::command]
pub fn current_status() -> R<CurrentStatus> {
    let cur = credentials_file()?;
    let (credential_state, identity) = match fs::read(&cur) {
        Ok(bytes) => inspect_current_credentials(&bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (CredentialState::Missing, AccountIdentity::default())
        }
        Err(error) => return Err(error.into()),
    };
    let logged_in = credential_state == CredentialState::Ready;
    let profiles = if logged_in { load_index() } else { Vec::new() };
    let matched = logged_in
        .then(|| find_profile_by_identity(&profiles, &identity))
        .flatten();
    Ok(CurrentStatus {
        logged_in,
        credential_state,
        active_profile_id: matched.map(|p| p.id.clone()),
        active_profile_name: matched.map(|p| p.name.clone()),
        current_username: identity.name,
        current_email: identity.email,
        current_phone: identity.phone,
    })
}

/// 把当前 credentials.json 保存为账号档案。
/// 优先联系方式，无联系方式时用供应商内的用户 ID；再次保存同账号时更新已有档案。
#[tauri::command]
pub fn capture_current(name: String) -> R<Profile> {
    let cur = credentials_file()?;
    if !cur.exists() {
        return Err(AppError::Msg(
            "找不到 credentials.json，请先在 ZCode 登录。".into(),
        ));
    }
    let cred_bytes = fs::read(&cur)?;
    let metadata = detect_account_metadata(&cred_bytes);
    capture_snapshot(name, &cred_bytes, &profiles_dir()?, &metadata)
}

fn capture_snapshot(
    name: String,
    cred_bytes: &[u8],
    dir: &Path,
    metadata: &AccountMetadata,
) -> R<Profile> {
    let (state, identity) = inspect_current_credentials(cred_bytes);
    if state == CredentialState::UnsupportedFormat {
        return Err(AppError::Msg(crypto::UNSUPPORTED_CREDENTIAL_FORMAT.into()));
    }
    let cred_hash = sha256_bytes(cred_bytes);

    let user_id = identity.user_id.clone();
    let Some(key) = identity.key() else {
        return Err(AppError::Msg(
            "未识别到当前账号邮箱、手机号或用户 ID，无法确认唯一账号。请先在 ZCode 重新登录后再保存。"
                .into(),
        ));
    };
    // 默认名字：若用户没自定义，优先用用户名(name)，其次邮箱名或手机号。
    let final_name = if name.trim().is_empty() {
        default_name(&identity.name, &identity.email, &identity.phone, &user_id)
    } else {
        name
    };

    let mut profiles = load_index_at(dir)?;

    // 同一供应商内匹配联系方式或用户 ID，资料补全后仍更新原档案。
    if let Some(p) = profiles.iter_mut().find(|p| identity.matches_profile(p)) {
        let saved = update_profile_from_capture(
            dir,
            p,
            final_name,
            user_id.clone(),
            identity.email.clone(),
            identity.phone.clone(),
            identity.avatar.clone(),
            cred_hash,
            cred_bytes,
            metadata,
        )?;
        save_index_at(dir, &profiles)?;
        return Ok(saved);
    }

    // 新建：内部 id 使用唯一身份 hash，避免依赖不稳定身份字段。
    let id = sha256_bytes(key.as_bytes())[..12].to_string();
    let cred_file_name = format!("credentials.{}.json", id);
    fs::create_dir_all(dir)?;
    fs::write(dir.join(&cred_file_name), cred_bytes)?;

    let profile = Profile {
        id: id.clone(),
        name: final_name,
        user_id,
        email: identity.email,
        phone: identity.phone,
        avatar: identity.avatar,
        cred_hash,
        cred_file: cred_file_name,
        created_at: now_ts(),
        updated_at: now_ts(),
        family: metadata.family.clone(),
        mode: metadata.mode.clone(),
        provider_api_keys: metadata.provider_api_keys.clone(),
    };
    profiles.push(profile.clone());
    save_index_at(dir, &profiles)?;
    Ok(profile)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum SwitchActivation {
    LocalOnly,
    RestartStarted,
    RestartFailed,
}

#[derive(Debug, Serialize)]
pub struct SwitchResult {
    id: String,
    name: String,
    activation: SwitchActivation,
    restart_error: Option<String>,
}

/// 校验和备份先于退出进程；本地写入并不能证明 ZCode 已使用新账号。
#[tauri::command]
pub async fn switch_to(
    id: String,
    try_no_restart: Option<bool>,
    restart: Option<bool>,
) -> R<SwitchResult> {
    tauri::async_runtime::spawn_blocking(move || {
        let no_restart = try_no_restart.unwrap_or(false);
        switch_profile(id, no_restart, !no_restart && restart.unwrap_or(false))
    })
    .await
    .map_err(err)?
}

fn switch_profile(id: String, try_no_restart: bool, restart: bool) -> R<SwitchResult> {
    static SWITCH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _lock = SWITCH_LOCK
        .lock()
        .map_err(|_| AppError::Msg("无法锁定切换操作。".into()))?;
    let index_path = profiles_index()?;
    let index_old =
        read_optional(&index_path)?.ok_or_else(|| AppError::Msg("档案不存在".into()))?;
    let mut profiles: Vec<Profile> = serde_json::from_slice(&index_old)?;
    let idx = profiles
        .iter()
        .position(|p| p.id == id)
        .ok_or_else(|| AppError::Msg("档案不存在".into()))?;
    let profile = profiles[idx].clone();

    // 找凭据副本
    let dir = profiles_dir()?;
    let cred_path = dir.join(&profile.cred_file);
    if !cred_path.exists() {
        return Err(AppError::Msg(
            "该档案缺少凭据副本，无法切换。请重新捕获。".into(),
        ));
    }
    let cred_bytes = fs::read(&cred_path)?;
    let active_credentials = credentials_file()?;
    let previous = read_optional(&active_credentials)?;
    validate_switch_credentials(&cred_bytes, previous.as_deref())?;
    let (family, mode) = effective_family_mode(&profile);
    let config_update = prepare_config_provider_keys_update(
        &cred_bytes,
        &family,
        &mode,
        &profile.provider_api_keys,
    )?;
    let setting_update = prepare_setting_route_update(&family, &mode)?;
    let should_refresh_zcode_balance = config_update.is_some() || setting_update.is_some();

    let mut changes = vec![FileChange {
        path: active_credentials,
        old: previous,
        new: cred_bytes,
        in_place: false,
    }];
    // Config updates keep the original file identity for the legacy ZCode file watcher.
    changes.extend(config_update.into_iter().chain(setting_update));
    let backup_dir = backup_dir()?;
    fs::create_dir_all(&backup_dir)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S%.9f");
    for change in &changes {
        if let Some(old) = &change.old {
            let name = change
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("config");
            let mut backup = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(backup_dir.join(format!("{name}.switch.{stamp}.json")))?;
            backup.write_all(old)?;
            backup.sync_all()?;
        }
    }
    profiles[idx].updated_at = now_ts();
    changes.push(FileChange {
        old: Some(index_old),
        path: index_path,
        new: serde_json::to_vec_pretty(&profiles)?,
        in_place: false,
    });
    fs::create_dir_all(zcode_v2_dir()?)?;
    if restart {
        crate::restart::kill_zcode_for_switch()?;
    }
    if let Err(error) = apply_switch_changes(&changes) {
        if restart {
            let _ = crate::restart::restart_zcode();
        }
        return Err(error);
    }

    // 删掉 coding-plan 权益缓存：它记录的是上一个账号买的是 Start Plan 还是 Coding Plan，
    // 切号后若不清，ZCode 会按旧账号的 entitlement 显示/启用 provider（典型：切到 Start Plan
    // 账号却仍显示 Coding Plan）。删除后 ZCode 会按新账号重新拉权益、显示正确的 plan。
    if mode == "oauth" {
        if let Ok(cache) = zcode_v2_dir().map(|d| d.join("coding-plan-cache.json")) {
            let _ = fs::remove_file(&cache);
        }
    }

    if try_no_restart && should_refresh_zcode_balance {
        // CDP 无感切号：配置、路由与旧权益缓存都处理完后，再通过 Chrome DevTools Protocol
        // 触发 ZCode 内部 provider/权益刷新，避免今日余额面板继续读切换前的快照。
        crate::zcode_cdp::schedule_post_switch_refresh();
    }

    let (activation, restart_error) = if restart {
        match crate::restart::restart_zcode() {
            Ok(()) => (SwitchActivation::RestartStarted, None),
            Err(error) => (SwitchActivation::RestartFailed, Some(error.to_string())),
        }
    } else {
        (SwitchActivation::LocalOnly, None)
    };
    Ok(SwitchResult {
        id: profile.id,
        name: profile.name,
        activation,
        restart_error,
    })
}

/// 重命名档案。
#[tauri::command]
pub fn rename_profile(id: String, name: String) -> R<bool> {
    let mut profiles = load_index();
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::Msg("名称不能为空".into()));
    }
    for p in profiles.iter_mut() {
        if p.id == id {
            p.name = trimmed.to_string();
            p.updated_at = now_ts();
            save_index(&profiles)?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// 删除档案（禁止删除当前活跃的）。
#[tauri::command]
pub fn delete_profile(id: String) -> R<bool> {
    let mut profiles = load_index();

    // 不允许删除当前正在使用的账号
    if let Some(identity) = current_identity() {
        let is_active = profiles
            .iter()
            .any(|p| p.id == id && identity.matches_profile(p));
        if is_active {
            return Err(AppError::Msg("不能删除当前正在使用的账号".into()));
        }
    }

    let before = profiles.len();
    // 先删凭据副本（取出文件名再 remove，避免借用冲突）
    let cred_file = profiles
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.cred_file.clone());
    if let Some(cf) = cred_file {
        if !cf.is_empty() {
            let fp = profiles_dir()?.join(&cf);
            let _ = fs::remove_file(fp);
        }
    }
    profiles.retain(|p| p.id != id);
    let changed = profiles.len() != before;
    save_index(&profiles)?;
    Ok(changed)
}

#[tauri::command]
pub fn export_profile_json(id: String) -> R<String> {
    let profiles = load_index();
    let profile = profiles
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| AppError::Msg("档案不存在".into()))?;
    let portable = portable_account_from_profile(profile)?;
    serde_json::to_string_pretty(&portable).map_err(AppError::from)
}

fn portable_account_from_profile(profile: Profile) -> R<PortableAccount> {
    if profile.cred_file.is_empty() {
        return Err(AppError::Msg("该档案缺少凭据副本".into()));
    }
    let cred_path = profiles_dir()?.join(&profile.cred_file);
    if !cred_path.exists() {
        return Err(AppError::Msg("该档案缺少凭据副本，无法导出。".into()));
    }
    let cred_value: Value = serde_json::from_slice(&fs::read(&cred_path)?)?;
    Ok(PortableAccount {
        schema: "zcode-switcher-account/v1".to_string(),
        exported_at: now_ts(),
        profile: PortableProfile {
            name: profile.name,
            user_id: profile.user_id,
            email: profile.email,
            phone: profile.phone,
            avatar: profile.avatar,
        },
        credentials: decrypt_portable_credentials(cred_value)?,
        family: profile.family,
        mode: profile.mode,
        provider_api_keys: profile.provider_api_keys,
    })
}

#[tauri::command]
pub fn import_profile_json(json_text: String) -> R<Profile> {
    let portable: PortableAccount = serde_json::from_str(&json_text)?;
    if portable.schema != "zcode-switcher-account/v1" {
        return Err(AppError::Msg("不支持的账号 JSON 格式".into()));
    }
    import_portable_account(portable)
}

fn import_portable_account(portable: PortableAccount) -> R<Profile> {
    let portable_family = portable.family.clone();
    let portable_mode = portable.mode.clone();
    let portable_keys = portable.provider_api_keys.clone();

    let cred_bytes = encrypt_portable_credentials(portable.credentials)?;
    let cred_hash = sha256_bytes(&cred_bytes);

    // family/mode：优先用导出 JSON 自带的；缺则按 credentials 现场推断。
    // 老导出 JSON 没这些字段 → 退回基于 credentials 的推断。
    let (family, mode) = if !portable_family.is_empty() && !portable_mode.is_empty() {
        (portable_family, portable_mode)
    } else {
        let active = extract_active_provider_family(&cred_bytes).unwrap_or_default();
        let has_jwt = matches!(zcode_jwt_from_credentials(&cred_bytes), Ok(Some(_)));
        let f = if !active.is_empty() {
            active
        } else if has_jwt {
            "zai".to_string()
        } else {
            String::new()
        };
        let m = if has_jwt {
            "oauth".to_string()
        } else if !portable_keys
            .get("builtin:zai")
            .map(|s| s.is_empty())
            .unwrap_or(true)
            || !portable_keys
                .get("builtin:bigmodel")
                .map(|s| s.is_empty())
                .unwrap_or(true)
        {
            "apikey".to_string()
        } else {
            String::new()
        };
        (f, m)
    };

    let mut identity = extract_identity_from_credentials(&cred_bytes);
    if !family.is_empty() {
        identity.family = family.clone();
    }
    if identity.user_id.is_empty() {
        identity.user_id = portable.profile.user_id.trim().to_string();
    }
    if identity.email.is_empty() {
        identity.email = portable.profile.email.trim().to_string();
    }
    if identity.phone.is_empty() {
        identity.phone = portable.profile.phone.trim().to_string();
    }
    let Some(key) = identity.key() else {
        return Err(AppError::Msg(
            "未识别到账号邮箱、手机号或用户 ID，无法确认唯一账号，未导入。".into(),
        ));
    };
    let avatar = if !portable.profile.avatar.trim().is_empty() {
        portable.profile.avatar.trim().to_string()
    } else {
        identity.avatar.clone()
    };
    let final_name = if portable.profile.name.trim().is_empty() {
        default_name(
            &identity.name,
            &identity.email,
            &identity.phone,
            &identity.user_id,
        )
    } else {
        portable.profile.name.trim().to_string()
    };

    let mut profiles = load_index();
    if let Some(existing) = find_profile_by_identity(&profiles, &identity) {
        return Err(AppError::Msg(format!(
            "账号标识 {} 已存在于账号「{}」，未重复导入。",
            account_label(&identity),
            existing.name
        )));
    }

    let id = sha256_bytes(key.as_bytes())[..12].to_string();
    let cred_file_name = format!("credentials.{}.json", id);
    let dir = profiles_dir()?;
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(&cred_file_name), &cred_bytes)?;

    let profile = Profile {
        id: id.clone(),
        name: final_name,
        user_id: identity.user_id,
        email: identity.email,
        phone: identity.phone,
        avatar,
        cred_hash,
        cred_file: cred_file_name,
        created_at: now_ts(),
        updated_at: now_ts(),
        family,
        mode,
        provider_api_keys: portable_keys,
    };
    profiles.push(profile.clone());
    save_index(&profiles)?;
    Ok(profile)
}

#[tauri::command]
pub fn export_profiles_bundle_to_file(path: String) -> R<()> {
    let profiles = load_index();
    if profiles.is_empty() {
        return Err(AppError::Msg("没有可导出的账号".into()));
    }
    write_profiles_zip(profiles, path)
}

/// 按给定 id 列表导出账号压缩包（支持选择）。
#[tauri::command]
pub fn export_profiles_to_file(ids: Vec<String>, path: String) -> R<()> {
    if ids.is_empty() {
        return Err(AppError::Msg("未选择任何账号".into()));
    }
    let all = load_index();
    let id_set: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
    let selected: Vec<Profile> = all
        .into_iter()
        .filter(|p| id_set.contains(p.id.as_str()))
        .collect();
    if selected.is_empty() {
        return Err(AppError::Msg("未找到匹配的账号".into()));
    }
    write_profiles_zip(selected, path)
}

/// 把账号列表写成 zip（每个账号一个 JSON 文件）。
fn write_profiles_zip(profiles: Vec<Profile>, path: String) -> R<()> {
    let file = fs::File::create(path)?;
    let mut zip = ZipWriter::new(file);
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);
    for (index, profile) in profiles.into_iter().enumerate() {
        let fallback = if !profile.user_id.is_empty() {
            profile.user_id.chars().take(12).collect::<String>()
        } else if !profile.id.is_empty() {
            profile.id.chars().take(12).collect::<String>()
        } else {
            profile.cred_hash.chars().take(12).collect::<String>()
        };
        let file_name = safe_export_file_name(&profile.name, &fallback, index);
        let account = portable_account_from_profile(profile)?;
        let json = serde_json::to_string_pretty(&account)?;
        zip.start_file(file_name, options).map_err(err)?;
        zip.write_all(json.as_bytes())?;
    }
    zip.finish().map_err(err)?;
    Ok(())
}

fn import_json_into_report(json: &str, source: &str, report: &mut BatchImportReport) {
    let Ok(value) = serde_json::from_str::<Value>(json) else {
        report.failed += 1;
        report.messages.push(format!("{}：JSON 格式无效", source));
        return;
    };
    let schema = value
        .get("schema")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let accounts = if schema == "zcode-switcher-accounts/v1" {
        match serde_json::from_value::<PortableAccountBundle>(value) {
            Ok(bundle) => bundle.accounts,
            Err(e) => {
                report.failed += 1;
                report
                    .messages
                    .push(format!("{}：账号包格式无效：{}", source, e));
                return;
            }
        }
    } else if schema == "zcode-switcher-account/v1" {
        match serde_json::from_value::<PortableAccount>(value) {
            Ok(account) => vec![account],
            Err(e) => {
                report.failed += 1;
                report
                    .messages
                    .push(format!("{}：账号格式无效：{}", source, e));
                return;
            }
        }
    } else {
        report.failed += 1;
        report
            .messages
            .push(format!("{}：不支持的账号 JSON 格式", source));
        return;
    };

    for account in accounts {
        let name = account.profile.name.clone();
        if account.schema != "zcode-switcher-account/v1" {
            report.failed += 1;
            let label = if name.trim().is_empty() {
                source
            } else {
                name.as_str()
            };
            report
                .messages
                .push(format!("{}：不支持的账号 JSON 格式", label));
            continue;
        }
        match import_portable_account(account) {
            Ok(_) => report.imported += 1,
            Err(e) => {
                let msg = e.to_string();
                if msg.contains("已存在") || msg.contains("重复导入") {
                    report.skipped += 1;
                } else {
                    report.failed += 1;
                }
                let label = if name.trim().is_empty() {
                    source
                } else {
                    name.as_str()
                };
                report.messages.push(format!("{}：{}", label, msg));
            }
        }
    }
}

#[tauri::command]
pub fn import_profiles_from_files(paths: Vec<String>) -> R<BatchImportReport> {
    if paths.is_empty() {
        return Err(AppError::Msg("请选择要导入的 JSON 文件".into()));
    }
    let mut report = BatchImportReport {
        imported: 0,
        skipped: 0,
        failed: 0,
        messages: Vec::new(),
    };
    for path in paths {
        if path.to_lowercase().ends_with(".zip") {
            match fs::File::open(&path)
                .map_err(AppError::from)
                .and_then(|file| ZipArchive::new(file).map_err(err))
            {
                Ok(mut archive) => {
                    for i in 0..archive.len() {
                        match archive.by_index(i).map_err(err) {
                            Ok(mut file) => {
                                let name = file.name().to_string();
                                if !name.to_lowercase().ends_with(".json") {
                                    continue;
                                }
                                let mut json = String::new();
                                match file.read_to_string(&mut json) {
                                    Ok(_) => {
                                        let source = format!("{}:{}", path, name);
                                        import_json_into_report(&json, &source, &mut report);
                                    }
                                    Err(e) => {
                                        report.failed += 1;
                                        report.messages.push(format!("{}:{}：{}", path, name, e));
                                    }
                                }
                            }
                            Err(e) => {
                                report.failed += 1;
                                report.messages.push(format!("{}：{}", path, e));
                            }
                        }
                    }
                }
                Err(e) => {
                    report.failed += 1;
                    report.messages.push(format!("{}：{}", path, e));
                }
            }
        } else {
            match fs::read_to_string(&path) {
                Ok(json) => import_json_into_report(&json, &path, &mut report),
                Err(e) => {
                    report.failed += 1;
                    report.messages.push(format!("{}：{}", path, e));
                }
            }
        }
    }
    Ok(report)
}

#[tauri::command]
pub fn export_profile_to_file(id: String, path: String) -> R<()> {
    let json = export_profile_json(id)?;
    fs::write(path, json.as_bytes())?;
    Ok(())
}

#[tauri::command]
pub fn import_profile_from_file(path: String) -> R<Profile> {
    let json = fs::read_to_string(path)?;
    import_profile_json(json)
}

pub fn profile_credentials_text(id: &str) -> R<String> {
    let profiles = load_index();
    let p = profiles
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| AppError::Msg("档案不存在".into()))?;
    if p.cred_file.is_empty() {
        return Err(AppError::Msg("该档案缺少凭据副本".into()));
    }
    let bytes = fs::read(profiles_dir()?.join(&p.cred_file))?;
    String::from_utf8(bytes).map_err(|e| AppError::Msg(format!("credentials 不是 UTF-8：{}", e)))
}

/// 在系统文件管理器里打开 ZCode 配置目录。
#[tauri::command]
pub fn open_config_dir() -> R<()> {
    let dir = zcode_v2_dir()?;
    #[cfg(target_os = "windows")]
    {
        use std::process::Command;
        Command::new("explorer")
            .arg(dir.as_os_str())
            .spawn()
            .map_err(err)?;
    }
    #[cfg(target_os = "macos")]
    {
        use std::process::Command;
        Command::new("open")
            .arg(dir.as_os_str())
            .spawn()
            .map_err(err)?;
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = dir;
    }
    Ok(())
}

/// 查询某个档案的订阅额度。
/// id 为空时查询"当前登录"的账号。
#[tauri::command]
pub async fn fetch_quota(id: Option<String>) -> R<crate::quota::QuotaInfo> {
    let cred_bytes = match id {
        Some(i) if !i.is_empty() => {
            // 从档案副本读取
            profile_credentials_text(&i)?.into_bytes()
        }
        _ => {
            // 当前 credentials.json
            let path = credentials_file()?;
            if !path.exists() {
                return Err(AppError::Msg(
                    "找不到 credentials.json，请先在 ZCode 登录。".into(),
                ));
            }
            fs::read(&path)?
        }
    };
    let text = std::str::from_utf8(&cred_bytes)
        .map_err(|e| AppError::Msg(format!("credentials 不是 UTF-8：{}", e)))?;
    crate::quota::fetch_quota(text).await.map_err(AppError::Msg)
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    use base64::Engine;
    use serde_json::json;

    fn credentials(family: &str, info: Value) -> Value {
        json!({
            "oauth:active_provider": crate::crypto::encrypt(family).unwrap(),
            format!("oauth:{}:user_info", family): crate::crypto::encrypt(&info.to_string()).unwrap(),
        })
    }

    fn identity(creds: &Value) -> AccountIdentity {
        extract_identity_from_credentials(&serde_json::to_vec(creds).unwrap())
    }

    fn token(user_id: &str) -> String {
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(json!({ "user_id": user_id }).to_string());
        format!("eyJhbGciOiJub25lIn0.{}.test", payload)
    }

    fn profile(family: &str, user_id: &str, email: &str, phone: &str) -> Profile {
        serde_json::from_value(json!({
            "id": "saved-profile",
            "name": "Saved account",
            "family": family,
            "user_id": user_id,
            "email": email,
            "phone": phone,
            "cred_hash": "test-hash",
            "created_at": 0.0,
            "updated_at": 0.0,
        }))
        .unwrap()
    }

    struct CaptureDir(PathBuf);

    impl CaptureDir {
        fn new() -> Self {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!(
                    "capture-test-{}-{}",
                    std::process::id(),
                    chrono::Utc::now().timestamp_nanos_opt().unwrap()
                ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for CaptureDir {
        fn drop(&mut self) {
            if let Ok(entries) = fs::read_dir(&self.0) {
                for entry in entries.flatten() {
                    let _ = fs::remove_file(entry.path());
                }
            }
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn zai_cn_uses_its_own_user_info_and_matches_domestic_profiles() {
        let mut creds = credentials(
            "zai_cn",
            json!({ "user_id": "cn-user", "name": "Current CN user" }),
        );
        creds["oauth:bigmodel:user_info"] =
            json!(json!({ "id": "stale-bigmodel-user" }).to_string());
        creds["oauth:zai:user_info"] = json!(json!({ "id": "stale-zai-user" }).to_string());
        let current = identity(&creds);
        assert_eq!(current.family, "bigmodel");
        assert_eq!(current.user_id, "cn-user");
        assert_eq!(current.name, "Current CN user");
        assert!(current.matches_profile(&profile("bigmodel", "cn-user", "", "")));
        assert!(!current.matches_profile(&profile("zai", "cn-user", "", "")));
        creds
            .as_object_mut()
            .unwrap()
            .remove("oauth:active_provider");
        creds.as_object_mut().unwrap().remove("oauth:zai:user_info");
        assert_eq!(identity(&creds).user_id, "cn-user");
    }

    #[test]
    fn capture_creates_and_updates_one_cn_profile_without_changing_credentials() {
        let dir = CaptureDir::new();
        let creds =
            serde_json::to_vec(&credentials("zai_cn", json!({ "id": "capture-user" }))).unwrap();
        let metadata = AccountMetadata {
            family: "bigmodel".into(),
            mode: "oauth".into(),
            provider_api_keys: Default::default(),
        };
        let first = capture_snapshot("First name".into(), &creds, &dir.0, &metadata).unwrap();
        assert_eq!(first.family, "bigmodel");
        assert_eq!(fs::read(dir.0.join(&first.cred_file)).unwrap(), creds);
        let refreshed = serde_json::to_vec(&credentials(
            "zai_cn",
            json!({ "id": "capture-user", "email": "current@example.invalid" }),
        ))
        .unwrap();
        let updated =
            capture_snapshot("Updated name".into(), &refreshed, &dir.0, &metadata).unwrap();
        assert_eq!(first.id, updated.id);
        assert_eq!(load_index_at(&dir.0).unwrap().len(), 1);
        assert_eq!(updated.name, "Updated name");
        assert_eq!(fs::read(dir.0.join(&updated.cred_file)).unwrap(), refreshed);
        assert!(identity(&serde_json::from_slice(&refreshed).unwrap()).matches_profile(&updated));

        let index = dir.0.join("profiles.json");
        fs::write(&index, b"{ broken index").unwrap();
        assert!(capture_snapshot("Retry".into(), &refreshed, &dir.0, &metadata).is_err());
        assert_eq!(fs::read(&index).unwrap(), b"{ broken index");
        assert_eq!(fs::read(dir.0.join(&updated.cred_file)).unwrap(), refreshed);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "explicit local smoke test: reads ZCode credentials; writes only an isolated target/capture-test directory"]
    fn local_v2_credentials_can_be_captured_and_exported_without_changing_live_files() {
        let path = credentials_file().unwrap();
        let bytes = fs::read(&path).unwrap();
        let creds: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(creds
            .as_object()
            .unwrap()
            .values()
            .filter_map(Value::as_str)
            .any(|v| v.starts_with("enc:v2:os:")));
        assert!(inspect_current_credentials(&bytes).0 == CredentialState::Ready);
        let metadata = detect_account_metadata(&bytes);
        let dir = CaptureDir::new();
        let saved = capture_snapshot(String::new(), &bytes, &dir.0, &metadata).unwrap();
        assert!(extract_identity_from_credentials(&bytes).matches_profile(&saved));
        assert!(fs::read(dir.0.join(&saved.cred_file)).unwrap() == bytes);
        let portable = decrypt_portable_credentials(creds).unwrap();
        assert!(portable
            .as_object()
            .unwrap()
            .values()
            .filter_map(Value::as_str)
            .all(|v| !v.starts_with("enc:")));
        let imported = encrypt_portable_credentials(portable).unwrap();
        assert!(extract_identity_from_credentials(&imported).matches_profile(&saved));
        assert!(fs::read(path).unwrap() == bytes);
    }

    #[test]
    fn legacy_zai_credentials_keep_contact_identity_and_skip_empty_aliases() {
        let mut creds = credentials(
            "zai",
            json!({
                "user_id": "legacy-user", "email": " User@Example.com ",
                "phone": "", "phone_number": " ", "mobile": "+86 13800138000",
                "name": "Legacy name", "avatar": "https://example.com/avatar.png",
            }),
        );
        creds
            .as_object_mut()
            .unwrap()
            .remove("oauth:active_provider");
        let current = identity(&creds);
        assert_eq!(current.family, "zai");
        assert_eq!(current.user_id, "legacy-user");
        assert_eq!(current.key().as_deref(), Some("email:user@example.com"));
        assert_eq!(current.phone, "+86 13800138000");
        assert_eq!(current.name, "Legacy name");
        assert_eq!(current.avatar, "https://example.com/avatar.png");
    }

    #[test]
    fn bigmodel_wrapped_user_without_email_or_phone_is_recognized() {
        let mut creds = credentials(
            "bigmodel",
            json!({
                "id": "bigmodel-user", "username": "user-alias", "displayName": "Display name",
                "rawProfile": { "user_id": "bigmodel-user", "email": "", "name": "Raw name",
                    "avatar": "https://example.com/avatar.png", "zcodeProfileSchemaVersion": 2 },
            }),
        );
        creds["oauth:zai:user_info"] = json!(json!({
            "user_id": "stale-user", "email": "stale@example.com", "name": "Stale name",
        })
        .to_string());
        let current = identity(&creds);
        assert_eq!(current.family, "bigmodel");
        assert_eq!(current.user_id, "bigmodel-user");
        assert_eq!(current.name, "Display name");
        assert_eq!(current.avatar, "https://example.com/avatar.png");
        assert!(current.email.is_empty());
        assert!(current.phone.is_empty());
        assert_eq!(current.key().as_deref(), Some("bigmodel:uid:bigmodel-user"));
        assert!(current.matches_profile(&profile("bigmodel", "bigmodel-user", "", "")));
    }

    #[test]
    fn raw_profile_supports_nonempty_aliases_and_numeric_user_ids() {
        let creds = credentials(
            "zai",
            json!({
                "id": " ", "email": "", "phone": "", "name": "",
                "rawProfile": { "userId": 12345, "mail": "wrapped@example.com",
                    "phoneNumber": "+1 202 555 0100", "name": "Wrapped name" },
            }),
        );
        let current = identity(&creds);
        assert_eq!(current.user_id, "12345");
        assert_eq!(current.email, "wrapped@example.com");
        assert_eq!(current.phone, "+1 202 555 0100");
        assert_eq!(current.name, "Wrapped name");
    }

    #[test]
    fn absent_provider_marker_can_infer_bigmodel_only_credentials() {
        let creds = json!({
            "oauth:bigmodel:user_info": json!({ "id": "bigmodel-user" }).to_string(),
        });
        let current = identity(&creds);
        assert_eq!(current.family, "bigmodel");
        assert_eq!(current.key().as_deref(), Some("bigmodel:uid:bigmodel-user"));
    }

    #[test]
    fn missing_active_user_info_does_not_read_inactive_provider() {
        let creds = json!({
            "oauth:active_provider": "bigmodel",
            "oauth:zai:user_info": json!({ "user_id": "stale", "email": "stale@example.com" }).to_string(),
            "zcodejwttoken": token("current-user"),
        });
        let current = identity(&creds);
        assert_eq!(current.family, "bigmodel");
        assert_eq!(current.user_id, "current-user");
        assert!(current.email.is_empty());
        assert_eq!(current.key().as_deref(), Some("bigmodel:uid:current-user"));
    }

    #[test]
    fn unreadable_or_unsupported_active_provider_cannot_reuse_stale_identity() {
        for active in ["unsupported", "enc:v1:invalid"] {
            let creds = json!({
                "oauth:active_provider": active,
                "oauth:zai:user_info": json!({ "user_id": "stale", "email": "stale@example.com" }).to_string(),
                "zcodejwttoken": token("current-user"),
            });
            assert!(identity(&creds).key().is_none());
            assert!(crate::crypto::extract_user_info(&creds).is_none());
        }
    }

    #[test]
    fn user_info_id_takes_priority_over_jwt() {
        let mut creds = credentials("bigmodel", json!({ "id": "profile-user" }));
        creds["zcodejwttoken"] = json!(token("other-user"));
        assert_eq!(identity(&creds).user_id, "profile-user");
    }

    #[test]
    fn providers_do_not_share_ids_or_contacts() {
        let zai = identity(&credentials(
            "zai",
            json!({ "id": "same-id", "email": "same@example.com" }),
        ));
        let bigmodel = identity(&credentials(
            "bigmodel",
            json!({ "id": "same-id", "email": "same@example.com" }),
        ));
        assert_ne!(zai.key(), bigmodel.key());
        assert!(!bigmodel.matches_profile(&profile("zai", "same-id", "same@example.com", "")));
        assert!(!zai.matches_profile(&profile("bigmodel", "same-id", "same@example.com", "")));
    }

    #[test]
    fn adding_contact_information_keeps_matching_uid_only_profile() {
        let saved = profile("bigmodel", "same-id", "", "");
        let current = identity(&credentials(
            "bigmodel",
            json!({ "id": "same-id", "email": "new@example.com" }),
        ));
        assert!(current.matches_profile(&saved));
        assert_eq!(
            find_profile_by_identity(&[saved], &current).unwrap().id,
            "saved-profile"
        );
        let current = identity(&credentials("bigmodel", json!({ "id": "same-id" })));
        assert!(current.matches_profile(&profile("bigmodel", "same-id", "new@example.com", "")));
    }

    #[test]
    fn legacy_profiles_with_stale_config_uid_still_match_contacts() {
        let current = identity(&credentials(
            "zai",
            json!({ "user_id": "current", "email": "user@example.com" }),
        ));
        assert!(current.matches_profile(&profile("", "old-config-user", " User@Example.com ", "")));
        let current = identity(&credentials("zai", json!({ "phone": "+86 138-0013-8000" })));
        assert!(current.matches_profile(&profile("", "", "", "8613800138000")));
        assert_eq!(current.key().as_deref(), Some("phone:8613800138000"));
    }

    #[test]
    fn absent_identifiers_never_match_an_empty_profile() {
        let current = identity(&credentials("zai", json!({ "name": "Display name only" })));
        assert!(current.key().is_none());
        assert!(!current.matches_profile(&profile("", "", "", "")));
        assert!(identity(&json!({ "zcodejwttoken": "invalid" }))
            .key()
            .is_none());
        assert!(extract_identity_from_credentials(b"invalid json")
            .key()
            .is_none());
    }

    #[test]
    fn portable_credentials_roundtrip_keeps_uid_and_family() {
        let original = credentials(
            "bigmodel",
            json!({ "id": "portable-user", "displayName": "Portable name" }),
        );
        let portable = decrypt_portable_credentials(original.clone()).unwrap();
        let imported = encrypt_portable_credentials(portable).unwrap();
        let current = extract_identity_from_credentials(&imported);
        assert_eq!(current.key(), identity(&original).key());
        assert!(current.matches_profile(&profile("bigmodel", "portable-user", "", "")));
    }

    #[test]
    fn protected_credentials_are_not_captured_exported_or_overwritten() {
        let protected =
            json!({ "oauth:active_provider": "enc:v2:fixture", "zcodejwttoken": "enc:v2:fixture" });
        let bytes = serde_json::to_vec(&protected).unwrap();
        let supported =
            serde_json::to_vec(&credentials("zai", json!({ "id": "fixture" }))).unwrap();
        assert_eq!(
            inspect_current_credentials(&bytes).0,
            CredentialState::UnsupportedFormat
        );
        assert_eq!(
            inspect_current_credentials(&supported).0,
            CredentialState::Ready
        );
        assert_eq!(
            inspect_current_credentials(b"{ broken").0,
            CredentialState::Unrecognized
        );
        assert!(crypto::extract_jwt_token(&protected).is_none());
        assert!(decrypt_portable_credentials(protected.clone()).is_err());
        assert!(encrypt_portable_credentials(protected).is_err());
        for result in [
            validate_switch_credentials(&bytes, Some(&supported)),
            validate_switch_credentials(&supported, Some(&bytes)),
        ] {
            assert_eq!(
                result.unwrap_err().to_string(),
                crypto::UNSUPPORTED_CREDENTIAL_FORMAT
            );
        }
        assert!(validate_switch_credentials(&supported, None).is_ok());
    }

    #[test]
    fn stale_snapshot_is_rejected_before_any_switch_file_is_written() -> R<()> {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "switch-test-{}-{}",
                std::process::id(),
                chrono::Utc::now().timestamp_nanos_opt().unwrap()
            ));
        fs::create_dir_all(&dir)?;
        let credentials = dir.join("fixture-credentials.json");
        let settings = dir.join("fixture-settings.json");
        fs::write(&credentials, b"before")?;
        fs::write(&settings, b"updated by another process")?;
        let changes = [
            FileChange {
                path: credentials.clone(),
                old: Some(b"before".to_vec()),
                new: b"new".to_vec(),
                in_place: false,
            },
            FileChange {
                path: settings.clone(),
                old: Some(b"stale".to_vec()),
                new: b"new setting".to_vec(),
                in_place: true,
            },
        ];
        let result = apply_switch_changes(&changes);
        let current = fs::read(&credentials)?;
        let settings_current = fs::read(&settings)?;
        fs::remove_file(credentials)?;
        fs::remove_file(settings)?;
        fs::remove_dir(dir)?;
        assert!(result.is_err());
        assert_eq!(current, b"before");
        assert_eq!(settings_current, b"updated by another process");
        Ok(())
    }
}
