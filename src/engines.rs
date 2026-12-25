//! Translation engine implementations:
//! - Baidu Translate (reads owner-only private plugin_dir()/baidu.json, MD5 signed)
//! - Bing Translator (keyless: ttranslatev3 + tspellcheckv3 + tlookupv3 + texamplev3)
//! - Edge batch translation (keyless: edge.microsoft.com/translate/translatetext, for comments)
//! - Google Translate (keyless: translate-pa.googleapis.com/v1/translate + examples/dict/correction)
//! - Microsoft Azure Translator v3.0 (header key: Ocp-Apim-Subscription-Key)
//! - DeepL API (Free / Pro, header key: DeepL-Auth-Key)
//! - OpenAI-compatible Chat Completions (8 presets + custom + Azure OpenAI)

use crate::config::{ali_lang_code, baidu_lang_code, find_lang, find_target_lang, lang_from_provider_code, youdao_lang_code, EngineKind, PluginConfig};
use crate::md5::md5_hex;
use crate::sha256::{hmac_sha256_hex, sha256_hex};
use crate::text_utils::{split_sentences, url_encode};
use openidea_plugin::host;
use openidea_plugin::{Error, HttpRequest};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NONCE_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_nonce_suffix() -> u64 {
    NONCE_COUNTER.fetch_add(1, Ordering::Relaxed)
}

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const BAIDU_TRANSLATE_API_URL: &str = "https://fanyi-api.baidu.com/api/trans/vip/translate";
const YOUDAO_TRANSLATE_API_URL: &str = "https://openapi.youdao.com/api";
const ALI_MT_HOST: &str = "mt.aliyuncs.com";
const ALI_MT_API_VERSION: &str = "2018-10-12";
const BING_ORIGIN: &str = "https://www.bing.com";
const EDGE_TRANSLATE_URL: &str = "https://edge.microsoft.com/translate/translatetext";
const AZURE_API_BASE: &str = "https://api.cognitive.microsofttranslator.com";
const GOOGLE_DEFAULT_GTX_KEY: &str = "AIzaSyDLEeFI5OtFBwYBIoK_jj5m32rZK5CkCXA";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DictEntry {
    pub pos: String,
    pub terms: Vec<String>,
    #[serde(default)]
    pub back_translations: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExamplePair {
    pub source: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub highlight: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TranslationResult {
    pub engine: String,
    pub original: String,
    pub query: String,
    pub translation: String,
    pub src_lang: String,
    pub target_lang: String,
    pub detected_lang: String,
    #[serde(default)]
    pub src_transliteration: Option<String>,
    #[serde(default)]
    pub tgt_transliteration: Option<String>,
    #[serde(default)]
    pub spell_correction: Option<String>,
    #[serde(default)]
    pub dict: Vec<DictEntry>,
    #[serde(default)]
    pub examples: Vec<ExamplePair>,
    #[serde(default)]
    pub alternatives: Vec<String>,
    #[serde(default)]
    pub from_cache: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BingAuth {
    pub ig: String,
    pub iid: String,
    pub key: String,
    pub token: String,
}

pub fn translate(
    cfg: &PluginConfig,
    original: &str,
    query: &str,
    src_lang: &str,
    target_lang: &str,
    bing_auth: &mut Option<BingAuth>,
) -> Result<TranslationResult, Error> {
    let mut res = match cfg.engine {
        EngineKind::Baidu => translate_baidu(query, src_lang, target_lang)?,
        EngineKind::Youdao => translate_youdao(cfg, query, src_lang, target_lang)?,
        EngineKind::Ali => translate_ali(query, src_lang, target_lang)?,
        EngineKind::Bing => translate_bing(query, src_lang, target_lang, bing_auth)?,
        EngineKind::Google => translate_google(cfg, query, src_lang, target_lang)?,
        EngineKind::Azure => translate_azure(cfg, query, src_lang, target_lang)?,
        EngineKind::Deepl => translate_deepl(cfg, query, src_lang, target_lang)?,
        EngineKind::Openai => translate_openai(cfg, query, src_lang, target_lang)?,
    };
    res.original = original.to_owned();
    res.query = query.to_owned();
    Ok(res)
}

/// Batch-translates multiple comment lines efficiently.
/// Tries Edge's batch array API first when using Bing/Google if granted, falling back to single calls.
pub fn translate_batch(
    cfg: &PluginConfig,
    texts: &[String],
    src_lang: &str,
    target_lang: &str,
    bing_auth: &mut Option<BingAuth>,
) -> Result<Vec<String>, Error> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    if matches!(cfg.engine, EngineKind::Baidu) {
        if let Ok(baidu_res) = translate_baidu_batch(texts, src_lang, target_lang) {
            if baidu_res.len() == texts.len() {
                return Ok(baidu_res);
            }
        }
    }
    if matches!(cfg.engine, EngineKind::Bing) {
        if let Ok(edge_res) = translate_edge_batch(texts, src_lang, target_lang) {
            if edge_res.len() == texts.len() {
                return Ok(edge_res);
            }
        }
    }
    if matches!(cfg.engine, EngineKind::Azure) {
        if let Ok(azure_res) = translate_azure_batch(cfg, texts, src_lang, target_lang) {
            if azure_res.len() == texts.len() {
                return Ok(azure_res);
            }
        }
    }
    if matches!(cfg.engine, EngineKind::Deepl) {
        if let Ok(deepl_res) = translate_deepl_batch(cfg, texts, src_lang, target_lang) {
            if deepl_res.len() == texts.len() {
                return Ok(deepl_res);
            }
        }
    }
    let mut out = Vec::with_capacity(texts.len());
    for t in texts {
        let r = translate(cfg, t, t, src_lang, target_lang, bing_auth)?;
        out.push(r.translation);
    }
    Ok(out)
}

fn translate_edge_batch(texts: &[String], src_lang: &str, target_lang: &str) -> Result<Vec<String>, Error> {
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    let mut results = Vec::with_capacity(texts.len());
    for chunk in texts.chunks(50) {
        let mut url = format!("{EDGE_TRANSLATE_URL}?to={}&isEnterpriseClient=false", url_encode(tgt_info.bing_code));
        if src_info.code != "auto" {
            url.push_str(&format!("&from={}", url_encode(src_info.bing_code)));
        }
        let body = serde_json::to_string(chunk).map_err(|e| Error::Failed(e.to_string()))?;
        let mut req = HttpRequest::post(&url, body)
            .header("Content-Type", "application/json")
            .header("User-Agent", USER_AGENT);
        req.timeout_ms = Some(20_000);
        let resp = host::fetch(&req)?;
        if !(200..300).contains(&resp.status) {
            return Err(Error::Failed(format!("Edge 批量翻译 HTTP {}", resp.status)));
        }
        let arr: Value = serde_json::from_str(&resp.text()).map_err(|e| Error::Failed(e.to_string()))?;
        let list = arr.as_array().ok_or_else(|| Error::Failed("Edge 返回格式异常".into()))?;
        for item in list {
            let txt = item["translations"][0]["text"].as_str().unwrap_or("").to_owned();
            results.push(txt);
        }
    }
    Ok(results)
}

// ---------------------------------------------------------------------------
// Private JSON credentials helper (owner-only plugin_dir()/<name>.json)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct AppCreds {
    app_id: String,
    app_key: String,
}

fn load_private_creds(filename: &str, label: &str) -> Result<AppCreds, Error> {
    let dir = host::fs::plugin_dir()?;
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    let path = format!("{}{sep}{filename}", dir.trim_end_matches(['/', '\\']));
    let raw = host::fs::read_file(&path).map_err(|_| {
        Error::Failed(format!(
            "未找到{label}凭据文件：{path}（格式：{{\"app_id\":\"...\",\"app_key\":\"...\"}}）"
        ))
    })?;
    let creds: AppCreds =
        serde_json::from_str(&raw).map_err(|e| Error::Failed(format!("{filename} 格式错误: {e}")))?;
    if creds.app_id.trim().is_empty() || creds.app_key.trim().is_empty() {
        return Err(Error::Failed(format!("{filename} 中的 app_id 或 app_key 为空")));
    }
    Ok(AppCreds {
        app_id: creds.app_id.trim().to_owned(),
        app_key: creds.app_key.trim().to_owned(),
    })
}

fn load_baidu_creds() -> Result<AppCreds, Error> {
    load_private_creds("baidu.json", "百度翻译")
}

/// Formats UNIX timestamp (seconds) as UTC ISO-8601 `YYYY-MM-DDTHH:MM:SSZ`.
fn format_iso8601_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hour = sod / 3600;
    let min = (sod % 3600) / 60;
    let sec = sod % 60;
    // Howard Hinnant civil_from_days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

// ---------------------------------------------------------------------------
// Youdao Translate v3 (SHA-256 signed, reads plugin_dir()/youdao.json)
// ---------------------------------------------------------------------------

fn youdao_error_message(code: i64) -> String {
    match code {
        101 => "缺少必填参数".to_owned(),
        102 => "不支持的语言类型".to_owned(),
        103 => "翻译文本过长".to_owned(),
        108 => "应用 ID 无效".to_owned(),
        111 => "开发者账号无效".to_owned(),
        202 => "签名检验失败（请检查 app_key 是否正确）".to_owned(),
        203 => "访问 IP 地址不在可访问列表".to_owned(),
        301 => "辞典查询失败".to_owned(),
        302 => "翻译查询失败".to_owned(),
        303 => "服务端的其它异常".to_owned(),
        310 => "未开通所选垂直领域服务".to_owned(),
        401 => "账户已欠费".to_owned(),
        _ => format!("有道错误码 {code}"),
    }
}

fn youdao_input_for_sign(q: &str) -> String {
    let chars: Vec<char> = q.chars().collect();
    if chars.len() <= 20 {
        q.to_owned()
    } else {
        let head: String = chars[..10].iter().collect();
        let tail: String = chars[chars.len() - 10..].iter().collect();
        format!("{head}{}{tail}", chars.len())
    }
}

fn translate_youdao(
    cfg: &PluginConfig,
    query: &str,
    src_lang: &str,
    target_lang: &str,
) -> Result<TranslationResult, Error> {
    let creds = load_private_creds("youdao.json", "有道翻译")?;
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let curtime = now.as_secs().to_string();
    let salt = format!("oi-{}-{}", now.as_millis(), next_nonce_suffix());
    let q_in_sign = youdao_input_for_sign(query);
    let sign = sha256_hex(format!("{}{q_in_sign}{salt}{curtime}{}", creds.app_id, creds.app_key).as_bytes());

    let form = format!(
        "q={}&appKey={}&salt={}&sign={}&signType=v3&curtime={}&from={}&to={}&domain={}&rejectFallback=true",
        url_encode(query),
        url_encode(&creds.app_id),
        url_encode(&salt),
        url_encode(&sign),
        url_encode(&curtime),
        url_encode(youdao_lang_code(src_info.code)),
        url_encode(youdao_lang_code(tgt_info.code)),
        url_encode(&cfg.youdao_domain),
    );
    let mut req = HttpRequest::post(YOUDAO_TRANSLATE_API_URL, form)
        .header("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8")
        .header("User-Agent", USER_AGENT);
    req.timeout_ms = Some(15_000);
    let resp = host::fetch(&req)?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::Failed(format!("有道翻译请求失败 (HTTP {})", resp.status)));
    }
    let v: Value = serde_json::from_str(&resp.text()).map_err(|e| Error::Failed(format!("有道响应解析失败: {e}")))?;
    let code = v["errorCode"]
        .as_str()
        .and_then(|s| s.parse::<i64>().ok())
        .or_else(|| v["errorCode"].as_i64())
        .unwrap_or(-1);
    if code != 0 {
        return Err(Error::Failed(format!("有道翻译：{}", youdao_error_message(code))));
    }

    let translation = v["translation"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();

    let detected = v["l"]
        .as_str()
        .and_then(|l| l.split('2').next())
        .map(lang_from_provider_code)
        .unwrap_or(src_info.code)
        .to_owned();

    let phonetic = v.get("basic").and_then(|b| {
        let uk = b["uk-phonetic"].as_str().map(|s| format!("[UK] {s}"));
        let us = b["us-phonetic"].as_str().map(|s| format!("[US] {s}"));
        let p = b["phonetic"].as_str().map(str::to_owned);
        match (uk, us) {
            (Some(a), Some(b)) => Some(format!("{a}  {b}")),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => p,
        }
    });

    let mut dict = Vec::new();
    if let Some(explains) = v["basic"]["explains"].as_array() {
        let terms: Vec<String> = explains.iter().filter_map(Value::as_str).map(str::to_owned).collect();
        if !terms.is_empty() {
            dict.push(DictEntry { pos: "释义".to_owned(), terms, back_translations: Vec::new() });
        }
    }
    if let Some(webs) = v["web"].as_array() {
        let terms: Vec<String> = webs
            .iter()
            .take(5)
            .filter_map(|w| {
                let k = w["key"].as_str()?;
                let vals = w["value"].as_array()?.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("、");
                Some(format!("{k}: {vals}"))
            })
            .collect();
        if !terms.is_empty() {
            dict.push(DictEntry { pos: "网络".to_owned(), terms, back_translations: Vec::new() });
        }
    }

    Ok(TranslationResult {
        engine: "youdao".to_owned(),
        original: String::new(),
        query: String::new(),
        translation,
        src_lang: src_info.code.to_owned(),
        target_lang: tgt_info.code.to_owned(),
        detected_lang: detected,
        src_transliteration: phonetic,
        tgt_transliteration: None,
        spell_correction: None,
        dict,
        examples: Vec::new(),
        alternatives: Vec::new(),
        from_cache: false,
    })
}

// ---------------------------------------------------------------------------
// Aliyun Machine Translation (ACS3-HMAC-SHA256, reads plugin_dir()/ali.json)
// ---------------------------------------------------------------------------

fn translate_ali(query: &str, src_lang: &str, target_lang: &str) -> Result<TranslationResult, Error> {
    let creds = load_private_creds("ali.json", "阿里云翻译")?;
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    let content_type = "application/x-www-form-urlencoded; charset=UTF-8";
    let body = format!(
        "FormatType=text&Scene=general&SourceLanguage={}&SourceText={}&TargetLanguage={}",
        url_encode(ali_lang_code(src_info.code)),
        url_encode(query),
        url_encode(ali_lang_code(tgt_info.code)),
    );
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let x_acs_date = format_iso8601_utc(now.as_secs());
    let nonce = format!("oi-{}-{}", now.as_nanos(), next_nonce_suffix());
    let payload_hash = sha256_hex(body.as_bytes());
    let signed_headers = "content-type;host;x-acs-action;x-acs-content-sha256;x-acs-date;x-acs-signature-nonce;x-acs-version";
    let canonical_headers = format!(
        "content-type:{content_type}\nhost:{ALI_MT_HOST}\nx-acs-action:TranslateGeneral\nx-acs-content-sha256:{payload_hash}\nx-acs-date:{x_acs_date}\nx-acs-signature-nonce:{nonce}\nx-acs-version:{ALI_MT_API_VERSION}\n"
    );
    let canonical_request = format!("POST\n/\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}");
    let string_to_sign = format!("ACS3-HMAC-SHA256\n{}", sha256_hex(canonical_request.as_bytes()));
    let signature = hmac_sha256_hex(creds.app_key.as_bytes(), string_to_sign.as_bytes());
    let authorization = format!(
        "ACS3-HMAC-SHA256 Credential={},SignedHeaders={signed_headers},Signature={signature}",
        creds.app_id
    );

    let mut req = HttpRequest::post(&format!("https://{ALI_MT_HOST}/"), body)
        .header("Content-Type", content_type)
        .header("Host", ALI_MT_HOST)
        .header("x-acs-action", "TranslateGeneral")
        .header("x-acs-version", ALI_MT_API_VERSION)
        .header("x-acs-date", &x_acs_date)
        .header("x-acs-signature-nonce", &nonce)
        .header("x-acs-content-sha256", &payload_hash)
        .header("Authorization", &authorization);
    req.timeout_ms = Some(15_000);
    let resp = host::fetch(&req)?;
    let resp_text = resp.text();
    let v: Value = serde_json::from_str(&resp_text)
        .map_err(|e| Error::Failed(format!("阿里翻译响应解析失败 (HTTP {}): {e}", resp.status)))?;
    if !(200..300).contains(&resp.status) {
        let code = v["Code"].as_str().unwrap_or("");
        let msg = v["Message"].as_str().unwrap_or(&resp_text);
        return Err(Error::Failed(format!("阿里翻译 [{code}]: {}", truncate_chars(msg, 180))));
    }
    let code = v["Code"].as_str().or_else(|| v["Code"].as_i64().map(|_| "200")).unwrap_or("200");
    if code != "200" && v["Code"].as_i64() != Some(200) {
        let msg = v["Message"].as_str().unwrap_or("");
        return Err(Error::Failed(format!("阿里翻译 [{code}]: {msg}")));
    }
    let translation = v["Data"]["Translated"].as_str().unwrap_or("").to_owned();
    let detected = v["Data"]["DetectedLanguage"]
        .as_str()
        .map(lang_from_provider_code)
        .unwrap_or(src_info.code)
        .to_owned();

    Ok(TranslationResult {
        engine: "ali".to_owned(),
        original: String::new(),
        query: String::new(),
        translation,
        src_lang: src_info.code.to_owned(),
        target_lang: tgt_info.code.to_owned(),
        detected_lang: detected,
        src_transliteration: None,
        tgt_transliteration: None,
        spell_correction: None,
        dict: Vec::new(),
        examples: Vec::new(),
        alternatives: Vec::new(),
        from_cache: false,
    })
}

// ---------------------------------------------------------------------------
// Baidu Translate (reads owner-only private plugin_dir()/baidu.json)
// ---------------------------------------------------------------------------

fn baidu_error_message(code: i64, fallback: &str) -> String {
    match code {
        52001 => "请求超时，请重试".to_owned(),
        52002 => "百度翻译系统错误".to_owned(),
        52003 => "未授权用户（请检查 app_id 是否正确）".to_owned(),
        54000 => "必填参数为空".to_owned(),
        54001 => "签名错误（请检查密钥是否正确）".to_owned(),
        54003 | 54005 => "访问频率受限，请稍后再试".to_owned(),
        54004 => "账户余额不足".to_owned(),
        58000 => "客户端 IP 非法（请在百度翻译控制台检查 IP 白名单）".to_owned(),
        58001 => "译文语言方向不支持".to_owned(),
        58002 => "服务当前已关闭".to_owned(),
        90107 => "认证未通过或未生效".to_owned(),
        _ => format!("错误码 {code}: {fallback}"),
    }
}

fn translate_baidu_batch(texts: &[String], src_lang: &str, target_lang: &str) -> Result<Vec<String>, Error> {
    let creds = load_baidu_creds()?;
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    let from = baidu_lang_code(src_info.code);
    let to = baidu_lang_code(tgt_info.code);
    let mut results = Vec::with_capacity(texts.len());
    for chunk in texts.chunks(25) {
        let joined = chunk
            .iter()
            .map(|s| s.replace(['\r', '\n'], " "))
            .collect::<Vec<_>>()
            .join("\n");
        let salt = format!(
            "{}{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(123456),
            next_nonce_suffix()
        );
        let sign = md5_hex(format!("{}{joined}{salt}{}", creds.app_id, creds.app_key).as_bytes());
        let form = format!(
            "q={}&from={}&to={}&appid={}&salt={}&sign={}",
            url_encode(&joined),
            url_encode(from),
            url_encode(to),
            url_encode(&creds.app_id),
            url_encode(&salt),
            url_encode(&sign),
        );
        let mut req = HttpRequest::post(BAIDU_TRANSLATE_API_URL, form)
            .header("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8")
            .header("User-Agent", USER_AGENT);
        req.timeout_ms = Some(20_000);
        let resp = host::fetch(&req)?;
        if !(200..300).contains(&resp.status) {
            return Err(Error::Failed(format!("百度批量翻译 HTTP {}", resp.status)));
        }
        let v: Value = serde_json::from_str(&resp.text()).map_err(|e| Error::Failed(e.to_string()))?;
        if v.get("error_code").is_some() {
            return Err(Error::Failed("百度批量翻译返回错误".into()));
        }
        let arr = v["trans_result"].as_array().ok_or_else(|| Error::Failed("百度返回异常".into()))?;
        if arr.len() != chunk.len() {
            return Err(Error::Failed("百度批量返回行数不匹配".into()));
        }
        for item in arr {
            results.push(item["dst"].as_str().unwrap_or("").to_owned());
        }
    }
    Ok(results)
}

fn translate_baidu(query: &str, src_lang: &str, target_lang: &str) -> Result<TranslationResult, Error> {
    let creds = load_baidu_creds()?;
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    let from = baidu_lang_code(src_info.code);
    let to = baidu_lang_code(tgt_info.code);
    let salt = format!(
        "{}{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(123456),
        next_nonce_suffix()
    );
    let sign_src = format!("{}{query}{salt}{}", creds.app_id, creds.app_key);
    let sign = md5_hex(sign_src.as_bytes());

    let form = format!(
        "q={}&from={}&to={}&appid={}&salt={}&sign={}",
        url_encode(query),
        url_encode(from),
        url_encode(to),
        url_encode(&creds.app_id),
        url_encode(&salt),
        url_encode(&sign),
    );
    let mut req = HttpRequest::post(BAIDU_TRANSLATE_API_URL, form)
        .header("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8")
        .header("User-Agent", USER_AGENT);
    req.timeout_ms = Some(15_000);
    let resp = host::fetch(&req)?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::Failed(format!("百度翻译请求失败 (HTTP {})", resp.status)));
    }
    let v: Value =
        serde_json::from_str(&resp.text()).map_err(|e| Error::Failed(format!("百度响应解析失败: {e}")))?;

    if let Some(code) = v.get("error_code").and_then(|c| {
        c.as_i64().or_else(|| c.as_str().and_then(|s| s.parse::<i64>().ok()))
    }) {
        let msg = v["error_msg"].as_str().unwrap_or("");
        return Err(Error::Failed(format!("百度翻译：{}", baidu_error_message(code, msg))));
    }

    let translation = v["trans_result"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item["dst"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();

    let detected = v["from"]
        .as_str()
        .map(lang_from_provider_code)
        .unwrap_or(src_info.code)
        .to_owned();

    Ok(TranslationResult {
        engine: "baidu".to_owned(),
        original: String::new(),
        query: String::new(),
        translation,
        src_lang: src_info.code.to_owned(),
        target_lang: tgt_info.code.to_owned(),
        detected_lang: detected,
        src_transliteration: None,
        tgt_transliteration: None,
        spell_correction: None,
        dict: Vec::new(),
        examples: Vec::new(),
        alternatives: Vec::new(),
        from_cache: false,
    })
}

// ---------------------------------------------------------------------------
// Bing Translator (keyless: translate + spellcheck + dict + examples)
// ---------------------------------------------------------------------------

fn parse_bing_auth(html: &str) -> Result<BingAuth, Error> {
    let ig = extract_quoted_after(html, "IG:\"").ok_or_else(|| Error::Failed("Bing 页面未找到 IG 令牌".into()))?;
    let iid = extract_quoted_after(html, "data-iid=\"").ok_or_else(|| Error::Failed("Bing 页面未找到 data-iid".into()))?;
    let (key, token) = extract_abuse_prevention(html)
        .ok_or_else(|| Error::Failed("Bing 页面未找到 AbusePreventionHelper 参数".into()))?;
    Ok(BingAuth { ig, iid, key, token })
}

fn extract_quoted_after(haystack: &str, marker: &str) -> Option<String> {
    let start = haystack.find(marker)? + marker.len();
    let rest = &haystack[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_owned())
}

fn extract_abuse_prevention(html: &str) -> Option<(String, String)> {
    let pos = html.find("params_AbusePreventionHelper")?;
    let slice = &html[pos..];
    let bracket_start = slice.find('[')? + 1;
    let bracket_end = slice[bracket_start..].find(']')?;
    let inner = &slice[bracket_start..bracket_start + bracket_end];
    let mut parts = inner.splitn(3, ',');
    let key = parts.next()?.trim().to_owned();
    let token = parts.next()?.trim().trim_matches('"').to_owned();
    if key.is_empty() || token.is_empty() { None } else { Some((key, token)) }
}

fn fetch_bing_auth() -> Result<BingAuth, Error> {
    let mut req = HttpRequest::get(&format!("{BING_ORIGIN}/translator"))
        .header("User-Agent", USER_AGENT)
        .header("Accept", "text/html,application/xhtml+xml");
    req.timeout_ms = Some(12_000);
    let resp = host::fetch(&req)?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::Failed(format!("Bing 令牌获取失败 (HTTP {})", resp.status)));
    }
    parse_bing_auth(&resp.text())
}

fn bing_post(url: &str, body: String) -> Result<String, Error> {
    let mut req = HttpRequest::post(url, body)
        .header("User-Agent", USER_AGENT)
        .header("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8")
        .header("Referer", "https://www.bing.com/translator")
        .header("Origin", BING_ORIGIN);
    req.timeout_ms = Some(15_000);
    let resp = host::fetch(&req)?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::Failed(format!("Bing 请求失败 (HTTP {})", resp.status)));
    }
    Ok(resp.text())
}

fn bing_url(path: &str, auth: &BingAuth) -> String {
    format!("{BING_ORIGIN}{path}?isVertical=1&IG={}&IID={}", url_encode(&auth.ig), url_encode(&auth.iid))
}

fn translate_bing(
    query: &str,
    src_lang: &str,
    target_lang: &str,
    cache: &mut Option<BingAuth>,
) -> Result<TranslationResult, Error> {
    match translate_bing_web(query, src_lang, target_lang, cache) {
        Ok(res) => Ok(res),
        Err(web_err) => {
            // Fallback to Edge batch endpoint when www.bing.com/ttranslatev3 returns empty or blocks.
            let texts = [query.to_owned()];
            let src_info = find_lang(src_lang);
            let tgt_info = find_target_lang(target_lang);
            if let Ok(mut out) = translate_edge_batch(&texts, src_lang, target_lang) {
                if let Some(translation) = out.pop() {
                    if !translation.is_empty() {
                        return Ok(TranslationResult {
                            engine: "bing".to_owned(),
                            original: String::new(),
                            query: String::new(),
                            translation,
                            src_lang: src_info.code.to_owned(),
                            target_lang: tgt_info.code.to_owned(),
                            detected_lang: src_info.code.to_owned(),
                            src_transliteration: None,
                            tgt_transliteration: None,
                            spell_correction: None,
                            dict: Vec::new(),
                            examples: Vec::new(),
                            alternatives: Vec::new(),
                            from_cache: false,
                        });
                    }
                }
            }
            Err(web_err)
        }
    }
}

fn translate_bing_web(
    query: &str,
    src_lang: &str,
    target_lang: &str,
    cache: &mut Option<BingAuth>,
) -> Result<TranslationResult, Error> {
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    let chunks = split_sentences(query, 950);

    let mut attempt_auth = cache.clone();
    let mut translated_chunks = Vec::with_capacity(chunks.len());
    let mut detected = src_info.code.to_owned();

    for (idx, chunk) in chunks.iter().enumerate() {
        let mut retried = false;
        loop {
            let auth = match attempt_auth.as_ref() {
                Some(a) => a,
                None => {
                    let fetched = fetch_bing_auth()?;
                    attempt_auth.insert(fetched)
                }
            };
            let form = format!(
                "fromLang={}&to={}&text={}&token={}&key={}",
                url_encode(src_info.bing_code),
                url_encode(tgt_info.bing_code),
                url_encode(chunk),
                url_encode(&auth.token),
                url_encode(&auth.key),
            );
            let body = bing_post(&bing_url("/ttranslatev3", auth), form)?;
            let parsed: Value = match serde_json::from_str(&body) {
                Ok(v) => v,
                Err(_) if !retried => {
                    retried = true;
                    attempt_auth = None;
                    continue;
                }
                Err(e) => return Err(Error::Failed(format!("Bing 响应解析失败: {e}"))),
            };
            if let Some(arr) = parsed.as_array() {
                let first = arr.first().ok_or_else(|| Error::Failed("Bing 返回空结果".into()))?;
                if idx == 0 {
                    if let Some(dl) = first["detectedLanguage"]["language"].as_str() {
                        detected = lang_from_provider_code(dl).to_owned();
                    }
                }
                let text = first["translations"][0]["text"]
                    .as_str()
                    .ok_or_else(|| Error::Failed("Bing 返回缺少 translations 字段".into()))?;
                translated_chunks.push(text.to_owned());
                break;
            } else if !retried {
                retried = true;
                attempt_auth = None;
                continue;
            } else {
                return Err(Error::Failed(format!("Bing 返回异常: {}", truncate_chars(&body, 180))));
            }
        }
    }

    let auth_snapshot = attempt_auth.clone();
    *cache = attempt_auth;
    let translation = translated_chunks.join("");

    let mut spell_correction = None;
    let mut dict = Vec::new();
    let mut examples = Vec::new();

    if let Some(auth) = auth_snapshot {
        let short_enough = query.chars().count() <= 50 && !query.contains('\n');
        if short_enough && detected != "auto" {
            let eff_src = find_lang(&detected);

            // 1) Spellcheck (tspellcheckv3)
            let spell_form = format!(
                "fromLang={}&text={}&token={}&key={}",
                url_encode(eff_src.bing_code),
                url_encode(query),
                url_encode(&auth.token),
                url_encode(&auth.key),
            );
            if let Ok(resp) = bing_post(&bing_url("/tspellcheckv3", &auth), spell_form) {
                spell_correction = parse_bing_spellcheck(&resp, query);
            }

            // 2) Dictionary lookup (tlookupv3)
            let dict_form = format!(
                "from={}&to={}&text={}&translatedtext={}&token={}&key={}",
                url_encode(eff_src.bing_code),
                url_encode(tgt_info.bing_code),
                url_encode(query),
                url_encode(&translation),
                url_encode(&auth.token),
                url_encode(&auth.key),
            );
            if let Ok(resp) = bing_post(&bing_url("/tlookupv3", &auth), dict_form) {
                dict = parse_bing_dict(&resp);
            }

            // 3) Bilingual examples (texamplev3)
            let ex_form = format!(
                "from={}&to={}&text={}&translation={}&token={}&key={}",
                url_encode(eff_src.bing_code),
                url_encode(tgt_info.bing_code),
                url_encode(query),
                url_encode(&translation),
                url_encode(&auth.token),
                url_encode(&auth.key),
            );
            if let Ok(resp) = bing_post(&bing_url("/texamplev3", &auth), ex_form) {
                examples = parse_bing_examples(&resp);
            }
        }
    }

    Ok(TranslationResult {
        engine: "bing".to_owned(),
        original: String::new(),
        query: String::new(),
        translation,
        src_lang: src_info.code.to_owned(),
        target_lang: tgt_info.code.to_owned(),
        detected_lang: detected,
        src_transliteration: None,
        tgt_transliteration: None,
        spell_correction,
        dict,
        examples,
        alternatives: Vec::new(),
        from_cache: false,
    })
}

fn parse_bing_spellcheck(json_str: &str, original: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json_str).ok()?;
    let corrected = v["correctedText"].as_str()?.trim();
    if !corrected.is_empty() && !corrected.eq_ignore_ascii_case(original.trim()) {
        Some(corrected.to_owned())
    } else {
        None
    }
}

fn parse_bing_dict(json_str: &str) -> Vec<DictEntry> {
    let Ok(v) = serde_json::from_str::<Value>(json_str) else { return Vec::new() };
    let Some(translations) = v.as_array().and_then(|a| a.first()).and_then(|x| x["translations"].as_array()) else {
        return Vec::new();
    };
    let mut grouped: Vec<DictEntry> = Vec::new();
    for item in translations {
        let pos = item["posTag"].as_str().unwrap_or("").to_lowercase();
        let term = item["displayTarget"].as_str().unwrap_or("").trim();
        if term.is_empty() {
            continue;
        }
        let backs: Vec<String> = item["backTranslations"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|b| b["displayText"].as_str().map(str::to_owned))
                    .take(4)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(entry) = grouped.iter_mut().find(|e| e.pos == pos) {
            if entry.terms.len() < 8 && !entry.terms.iter().any(|t| t == term) {
                entry.terms.push(term.to_owned());
                for bt in backs {
                    if entry.back_translations.len() < 6 && !entry.back_translations.iter().any(|x| x == &bt) {
                        entry.back_translations.push(bt);
                    }
                }
            }
        } else {
            grouped.push(DictEntry { pos, terms: vec![term.to_owned()], back_translations: backs });
        }
    }
    grouped
}

fn parse_bing_examples(json_str: &str) -> Vec<ExamplePair> {
    let Ok(v) = serde_json::from_str::<Value>(json_str) else { return Vec::new() };
    let Some(list) = v.as_array().and_then(|a| a.first()).and_then(|x| x["examples"].as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ex in list.iter().take(5) {
        let sp = ex["sourcePrefix"].as_str().unwrap_or("");
        let st = ex["sourceTerm"].as_str().unwrap_or("");
        let ss = ex["sourceSuffix"].as_str().unwrap_or("");
        let tp = ex["targetPrefix"].as_str().unwrap_or("");
        let tt = ex["targetTerm"].as_str().unwrap_or("");
        let ts = ex["targetSuffix"].as_str().unwrap_or("");
        let source = format!("{sp}{st}{ss}").trim().to_owned();
        let target = format!("{tp}{tt}{ts}").trim().to_owned();
        if !source.is_empty() {
            out.push(ExamplePair {
                source,
                target,
                highlight: if st.is_empty() { None } else { Some(st.to_owned()) },
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Google Translate (keyless, translate-pa.googleapis.com)
// ---------------------------------------------------------------------------

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for c in input.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn translate_google(
    cfg: &PluginConfig,
    query: &str,
    src_lang: &str,
    target_lang: &str,
) -> Result<TranslationResult, Error> {
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    let base = cfg.google_base_url.trim_end_matches('/');

    let url = format!(
        "{base}/v1/translate?params.client=gtx&query.text={}&query.source_language={}&query.target_language={}&query.display_language=zh-CN&key={}&data_types=TRANSLATION&data_types=BILINGUAL_DICTIONARY_FULL&data_types=ROMANIZATION_SOURCE&data_types=ROMANIZATION_TARGET&data_types=QUERY_CORRECTION&data_types=EXAMPLE_SENTENCES_SOURCE&data_types=ALTERNATIVE_TRANSLATION",
        url_encode(query),
        url_encode(src_info.google_code),
        url_encode(tgt_info.google_code),
        url_encode(GOOGLE_DEFAULT_GTX_KEY),
    );
    let mut req = HttpRequest::get(&url).header("User-Agent", USER_AGENT);
    req.timeout_ms = Some(15_000);
    let resp = host::fetch(&req)?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::Failed(format!("Google 翻译请求失败 (HTTP {})", resp.status)));
    }
    let v: Value = serde_json::from_str(&resp.text()).map_err(|e| Error::Failed(format!("Google 响应解析失败: {e}")))?;

    let translation = v["translation"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| v["sentences"].as_array().map(|arr| arr.iter().filter_map(|s| s["trans"].as_str()).collect()))
        .unwrap_or_default();

    let detected = v["sourceLanguage"]
        .as_str()
        .or_else(|| v["detectedLanguages"]["srclangs"].as_array().and_then(|a| a.first()).and_then(Value::as_str))
        .map(lang_from_provider_code)
        .unwrap_or(src_info.code)
        .to_owned();

    let src_transliteration = v["sourceTransliteration"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let tgt_transliteration = v["targetTransliteration"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let spell_correction = v["queryCorrection"]["spellRes"].as_str().map(str::trim).filter(|s| !s.is_empty() && *s != query).map(str::to_owned);

    let mut dict = Vec::new();
    if let Some(groups) = v["bilingualDictionary"].as_array() {
        for g in groups {
            let pos = g["pos"].as_str().unwrap_or("").to_owned();
            let mut terms = Vec::new();
            let mut backs = Vec::new();
            if let Some(entries) = g["entry"].as_array() {
                for e in entries.iter().take(8) {
                    if let Some(w) = e["word"].as_str() {
                        terms.push(w.to_owned());
                    }
                    if let Some(rt) = e["reverseTranslation"].as_array() {
                        for r in rt.iter().filter_map(Value::as_str).take(2) {
                            if backs.len() < 6 && !backs.iter().any(|x| x == r) {
                                backs.push(r.to_owned());
                            }
                        }
                    }
                }
            }
            if !terms.is_empty() {
                dict.push(DictEntry { pos, terms, back_translations: backs });
            }
        }
    }

    let mut examples = Vec::new();
    if let Some(src_ex) = v["sourceExamples"].as_array() {
        for item in src_ex.iter().take(5) {
            if let Some(raw) = item["text"].as_str() {
                let highlight = raw
                    .find("<b>")
                    .and_then(|s| raw[s + 3..].find("</b>").map(|e| raw[s + 3..s + 3 + e].to_owned()));
                let cleaned = strip_html_tags(raw).trim().to_owned();
                if !cleaned.is_empty() {
                    examples.push(ExamplePair { source: cleaned, target: String::new(), highlight });
                }
            }
        }
    }

    let mut alternatives = Vec::new();
    if let Some(alts) = v["alternativeTranslations"].as_array() {
        for a in alts.iter().take(1) {
            if let Some(items) = a["alternative"].as_array() {
                for item in items.iter().take(6) {
                    if let Some(w) = item["wordPostproc"].as_str() {
                        let w = w.trim();
                        if !w.is_empty() && w != translation && !alternatives.iter().any(|x| x == w) {
                            alternatives.push(w.to_owned());
                        }
                    }
                }
            }
        }
    }

    Ok(TranslationResult {
        engine: "google".to_owned(),
        original: String::new(),
        query: String::new(),
        translation,
        src_lang: src_info.code.to_owned(),
        target_lang: tgt_info.code.to_owned(),
        detected_lang: detected,
        src_transliteration,
        tgt_transliteration,
        spell_correction,
        dict,
        examples,
        alternatives,
        from_cache: false,
    })
}

// ---------------------------------------------------------------------------
// Microsoft Azure Translator v3.0 (header key)
// ---------------------------------------------------------------------------

fn azure_post(cfg: &PluginConfig, url: &str, body: String) -> Result<String, Error> {
    let mut req = HttpRequest::post(url, body)
        .header("Content-Type", "application/json")
        .header("Ocp-Apim-Subscription-Key", "{{secret:azure-translator-key}}");
    if !cfg.azure_region.is_empty() {
        req = req.header("Ocp-Apim-Subscription-Region", &cfg.azure_region);
    }
    req.timeout_ms = Some(15_000);
    let resp = host::fetch(&req)?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::Failed(format!(
            "Azure 翻译失败 (HTTP {}): {}",
            resp.status,
            truncate_chars(&resp.text(), 180)
        )));
    }
    Ok(resp.text())
}

fn translate_azure_batch(
    cfg: &PluginConfig,
    texts: &[String],
    src_lang: &str,
    target_lang: &str,
) -> Result<Vec<String>, Error> {
    if !host::secret_is_set("azure-translator-key") {
        return Err(Error::Failed("未配置 azure-translator-key".into()));
    }
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    let mut url = format!("{AZURE_API_BASE}/translate?api-version=3.0&to={}", url_encode(tgt_info.bing_code));
    if src_info.code != "auto" {
        url.push_str(&format!("&from={}", url_encode(src_info.bing_code)));
    }
    let mut results = Vec::with_capacity(texts.len());
    for chunk in texts.chunks(50) {
        let payload: Vec<Value> = chunk.iter().map(|t| json!({ "Text": t })).collect();
        let body = azure_post(cfg, &url, Value::Array(payload).to_string())?;
        let arr: Value = serde_json::from_str(&body).map_err(|e| Error::Failed(e.to_string()))?;
        for item in arr.as_array().ok_or_else(|| Error::Failed("Azure 返回格式异常".into()))? {
            results.push(item["translations"][0]["text"].as_str().unwrap_or("").to_owned());
        }
    }
    Ok(results)
}

fn translate_azure(
    cfg: &PluginConfig,
    query: &str,
    src_lang: &str,
    target_lang: &str,
) -> Result<TranslationResult, Error> {
    if !host::secret_is_set("azure-translator-key") {
        return Err(Error::Failed(
            "未配置 Microsoft Azure Translator Key，请在 Settings › Plugins › Translation 中填写 azure-translator-key。".into(),
        ));
    }
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    let mut url = format!("{AZURE_API_BASE}/translate?api-version=3.0&to={}", url_encode(tgt_info.bing_code));
    if src_info.code != "auto" {
        url.push_str(&format!("&from={}", url_encode(src_info.bing_code)));
    }
    let body = azure_post(cfg, &url, json!([{ "Text": query }]).to_string())?;
    let arr: Value = serde_json::from_str(&body).map_err(|e| Error::Failed(format!("Azure 响应解析失败: {e}")))?;
    let first = arr.as_array().and_then(|a| a.first()).ok_or_else(|| Error::Failed("Azure 返回空结果".into()))?;
    let translation = first["translations"][0]["text"].as_str().unwrap_or("").to_owned();
    let detected = first["detectedLanguage"]["language"]
        .as_str()
        .map(lang_from_provider_code)
        .unwrap_or(src_info.code)
        .to_owned();

    let mut dict = Vec::new();
    let mut examples = Vec::new();
    if query.chars().count() <= 50 && !query.contains('\n') && detected != "auto" {
        let eff_src = find_lang(&detected);
        let lookup_url = format!(
            "{AZURE_API_BASE}/dictionary/lookup?api-version=3.0&from={}&to={}",
            url_encode(eff_src.bing_code),
            url_encode(tgt_info.bing_code)
        );
        if let Ok(resp) = azure_post(cfg, &lookup_url, json!([{ "Text": query }]).to_string()) {
            dict = parse_bing_dict(&resp);
        }
        let ex_url = format!(
            "{AZURE_API_BASE}/dictionary/examples?api-version=3.0&from={}&to={}",
            url_encode(eff_src.bing_code),
            url_encode(tgt_info.bing_code)
        );
        if let Ok(resp) = azure_post(cfg, &ex_url, json!([{ "Text": query, "Translation": translation }]).to_string()) {
            examples = parse_bing_examples(&resp);
        }
    }

    Ok(TranslationResult {
        engine: "azure".to_owned(),
        original: String::new(),
        query: String::new(),
        translation,
        src_lang: src_info.code.to_owned(),
        target_lang: tgt_info.code.to_owned(),
        detected_lang: detected,
        src_transliteration: None,
        tgt_transliteration: None,
        spell_correction: None,
        dict,
        examples,
        alternatives: Vec::new(),
        from_cache: false,
    })
}

// ---------------------------------------------------------------------------
// DeepL API
// ---------------------------------------------------------------------------

fn deepl_base(cfg: &PluginConfig) -> &'static str {
    if cfg.deepl_plan == "pro" { "https://api.deepl.com" } else { "https://api-free.deepl.com" }
}

fn translate_deepl_batch(
    cfg: &PluginConfig,
    texts: &[String],
    src_lang: &str,
    target_lang: &str,
) -> Result<Vec<String>, Error> {
    if !host::secret_is_set("deepl-api-key") {
        return Err(Error::Failed("未配置 deepl-api-key".into()));
    }
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    if tgt_info.deepl_target.is_empty() {
        return Err(Error::Failed(format!("DeepL 暂不支持目标语言 {}", tgt_info.label)));
    }
    let mut results = Vec::with_capacity(texts.len());
    for chunk in texts.chunks(40) {
        let mut payload = json!({ "text": chunk, "target_lang": tgt_info.deepl_target });
        if src_info.code != "auto" && !src_info.deepl_source.is_empty() {
            payload["source_lang"] = json!(src_info.deepl_source);
        }
        let mut req = HttpRequest::post(&format!("{}/v2/translate", deepl_base(cfg)), payload.to_string())
            .header("Content-Type", "application/json")
            .header("Authorization", "DeepL-Auth-Key {{secret:deepl-api-key}}");
        req.timeout_ms = Some(20_000);
        let resp = host::fetch(&req)?;
        if !(200..300).contains(&resp.status) {
            return Err(Error::Failed(format!("DeepL HTTP {}", resp.status)));
        }
        let v: Value = serde_json::from_str(&resp.text()).map_err(|e| Error::Failed(e.to_string()))?;
        for item in v["translations"].as_array().ok_or_else(|| Error::Failed("DeepL 返回异常".into()))? {
            results.push(item["text"].as_str().unwrap_or("").to_owned());
        }
    }
    Ok(results)
}

fn translate_deepl(
    cfg: &PluginConfig,
    query: &str,
    src_lang: &str,
    target_lang: &str,
) -> Result<TranslationResult, Error> {
    if !host::secret_is_set("deepl-api-key") {
        return Err(Error::Failed(
            "未配置 DeepL API Key，请在 Settings › Plugins › Translation 中填写 deepl-api-key。".into(),
        ));
    }
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    if tgt_info.deepl_target.is_empty() {
        return Err(Error::Failed(format!("DeepL 暂不支持目标语言 {}", tgt_info.label)));
    }
    let mut payload = json!({ "text": [query], "target_lang": tgt_info.deepl_target });
    if src_info.code != "auto" && !src_info.deepl_source.is_empty() {
        payload["source_lang"] = json!(src_info.deepl_source);
    }
    let mut req = HttpRequest::post(&format!("{}/v2/translate", deepl_base(cfg)), payload.to_string())
        .header("Content-Type", "application/json")
        .header("Authorization", "DeepL-Auth-Key {{secret:deepl-api-key}}");
    req.timeout_ms = Some(15_000);
    let resp = host::fetch(&req)?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::Failed(format!(
            "DeepL 请求失败 (HTTP {}): {}",
            resp.status,
            truncate_chars(&resp.text(), 180)
        )));
    }
    let v: Value = serde_json::from_str(&resp.text()).map_err(|e| Error::Failed(format!("DeepL 响应解析失败: {e}")))?;
    let first = v["translations"].as_array().and_then(|a| a.first()).ok_or_else(|| Error::Failed("DeepL 返回空结果".into()))?;
    let translation = first["text"].as_str().unwrap_or("").to_owned();
    let detected = first["detected_source_language"]
        .as_str()
        .map(lang_from_provider_code)
        .unwrap_or(src_info.code)
        .to_owned();

    Ok(TranslationResult {
        engine: "deepl".to_owned(),
        original: String::new(),
        query: String::new(),
        translation,
        src_lang: src_info.code.to_owned(),
        target_lang: tgt_info.code.to_owned(),
        detected_lang: detected,
        src_transliteration: None,
        tgt_transliteration: None,
        spell_correction: None,
        dict: Vec::new(),
        examples: Vec::new(),
        alternatives: Vec::new(),
        from_cache: false,
    })
}

// ---------------------------------------------------------------------------
// OpenAI-compatible Chat Completions (8 presets + Azure OpenAI + custom)
// ---------------------------------------------------------------------------

fn translate_openai(
    cfg: &PluginConfig,
    query: &str,
    src_lang: &str,
    target_lang: &str,
) -> Result<TranslationResult, Error> {
    let src_info = find_lang(src_lang);
    let tgt_info = find_target_lang(target_lang);
    let (endpoint, model, need_auth, is_azure) = cfg.resolved_openai();

    let ep = endpoint.trim_end_matches('/');
    let url = if is_azure || ep.contains("/chat/completions") {
        ep.to_owned()
    } else if ep.ends_with("/v1") || ep.ends_with("/v3") || ep.ends_with("/openai") {
        format!("{ep}/chat/completions")
    } else {
        format!("{ep}/v1/chat/completions")
    };

    let system_prompt = if !cfg.openai_prompt.trim().is_empty() {
        cfg.openai_prompt
            .replace("{source}", src_info.english_name)
            .replace("{target}", tgt_info.english_name)
    } else if src_info.code == "auto" {
        format!(
            "You are a translation engine. Translate the user's text into {}. Preserve technical terms and formatting. Output only the translated text with no quotes or explanations.",
            tgt_info.english_name
        )
    } else {
        format!(
            "You are a translation engine. Translate the user's text from {} to {}. Preserve technical terms and formatting. Output only the translated text with no quotes or explanations.",
            src_info.english_name, tgt_info.english_name
        )
    };

    let body = json!({
        "model": model,
        "temperature": 0.1,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": query }
        ]
    });

    let mut req = HttpRequest::post(&url, body.to_string()).header("Content-Type", "application/json");
    if need_auth {
        if !host::secret_is_set("openai-api-key") {
            return Err(Error::Failed(
                "未配置 openai-api-key，请在 Settings › Plugins › Translation 中填写（使用本地 Ollama 预设可免鉴权）。".into(),
            ));
        }
        if is_azure {
            req = req.header("api-key", "{{secret:openai-api-key}}");
        } else {
            req = req.header("Authorization", "Bearer {{secret:openai-api-key}}");
        }
    }
    req.timeout_ms = Some(30_000);
    let resp = host::fetch(&req)?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::Failed(format!(
            "OpenAI 兼容接口失败 (HTTP {}): {}",
            resp.status,
            truncate_chars(&resp.text(), 180)
        )));
    }
    let v: Value = serde_json::from_str(&resp.text()).map_err(|e| Error::Failed(format!("AI 响应解析失败: {e}")))?;
    let translation = v["choices"][0]["message"]["content"].as_str().map(str::trim).unwrap_or("").to_owned();

    Ok(TranslationResult {
        engine: format!("openai:{}", cfg.openai_preset),
        original: String::new(),
        query: String::new(),
        translation,
        src_lang: src_info.code.to_owned(),
        target_lang: tgt_info.code.to_owned(),
        detected_lang: src_info.code.to_owned(),
        src_transliteration: None,
        tgt_transliteration: None,
        spell_correction: None,
        dict: Vec::new(),
        examples: Vec::new(),
        alternatives: Vec::new(),
        from_cache: false,
    })
}

fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bing_auth_tokens() {
        let html = r#"
            <script>var G={IG:"AABBCC112233",};var params_AbusePreventionHelper = [1730000000000,"tok_XYZ-123",3600000];</script>
            <div data-iid="translator.5024"></div>
        "#;
        let auth = parse_bing_auth(html).unwrap();
        assert_eq!(auth.ig, "AABBCC112233");
        assert_eq!(auth.iid, "translator.5024");
        assert_eq!(auth.key, "1730000000000");
        assert_eq!(auth.token, "tok_XYZ-123");
    }

    #[test]
    fn parses_bing_dict_and_examples() {
        let dict_raw = r#"[{
            "translations":[
                {"displayTarget":"用户","posTag":"NOUN","backTranslations":[{"displayText":"user"}]}
            ]
        }]"#;
        let dict = parse_bing_dict(dict_raw);
        assert_eq!(dict.len(), 1);
        assert_eq!(dict[0].back_translations, vec!["user"]);

        let ex_raw = r#"[{
            "examples":[
                {"sourcePrefix":"Hello ","sourceTerm":"world","sourceSuffix":"!","targetPrefix":"你好","targetTerm":"世界","targetSuffix":"！"}
            ]
        }]"#;
        let ex = parse_bing_examples(ex_raw);
        assert_eq!(ex.len(), 1);
        assert_eq!(ex[0].source, "Hello world!");
        assert_eq!(ex[0].target, "你好世界！");
        assert_eq!(ex[0].highlight.as_deref(), Some("world"));
    }

    #[test]
    fn parses_bing_spellcheck() {
        assert_eq!(
            parse_bing_spellcheck(r#"{"correctedText":"hello world"}"#, "helo world"),
            Some("hello world".to_owned())
        );
        assert_eq!(parse_bing_spellcheck(r#"{"correctedText":"hello"}"#, "hello"), None);
    }

    #[test]
    fn strips_google_example_html() {
        assert_eq!(strip_html_tags("This is a <b>test</b> &amp; demo."), "This is a test & demo.");
    }
}
