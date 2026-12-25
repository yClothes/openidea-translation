//! Plugin configuration, 7 supported translation engines, and 36-language mappings.

use openidea_plugin::host;
use serde::{Deserialize, Serialize};

pub const STORAGE_ENGINE: &str = "pref.engine";
pub const STORAGE_SOURCE_LANG: &str = "pref.sourceLang";
pub const STORAGE_TARGET_LANG: &str = "pref.targetLang";
pub const STORAGE_YOUDAO_DOMAIN: &str = "user.youdao.domain";
pub const STORAGE_AZURE_REGION: &str = "user.azure.region";
pub const STORAGE_DEEPL_PLAN: &str = "user.deepl.plan";

pub const DEFAULT_GOOGLE_BASE_URL: &str = "https://translate-pa.googleapis.com";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    Baidu,
    Youdao,
    Ali,
    Bing,
    Google,
    Azure,
    Deepl,
}

impl EngineKind {
    pub const ALL: [EngineKind; 7] = [
        EngineKind::Baidu,
        EngineKind::Youdao,
        EngineKind::Ali,
        EngineKind::Bing,
        EngineKind::Google,
        EngineKind::Azure,
        EngineKind::Deepl,
    ];

    pub fn id(self) -> &'static str {
        match self {
            EngineKind::Baidu => "baidu",
            EngineKind::Youdao => "youdao",
            EngineKind::Ali => "ali",
            EngineKind::Bing => "bing",
            EngineKind::Google => "google",
            EngineKind::Azure => "azure",
            EngineKind::Deepl => "deepl",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            EngineKind::Baidu => "百度翻译",
            EngineKind::Youdao => "有道翻译",
            EngineKind::Ali => "阿里翻译",
            EngineKind::Bing => "Bing",
            EngineKind::Google => "Google",
            EngineKind::Azure => "Azure 翻译",
            EngineKind::Deepl => "DeepL",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "baidu" | "百度" | "百度翻译" => EngineKind::Baidu,
            "youdao" | "有道" | "有道翻译" => EngineKind::Youdao,
            "ali" | "aliyun" | "阿里" | "阿里翻译" => EngineKind::Ali,
            "google" | "google（免key）" | "google(免key)" | "谷歌" | "谷歌翻译" => EngineKind::Google,
            "azure" | "microsoft-azure" | "azure 翻译" | "azure翻译" => EngineKind::Azure,
            "deepl" => EngineKind::Deepl,
            "bing" | "bing（免key）" | "bing(免key)" | "必应" | "必应翻译" => EngineKind::Bing,
            _ => EngineKind::Bing,
        }
    }
}

pub fn sanitize_azure_region(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LangInfo {
    pub code: &'static str,
    pub label: &'static str,
    pub short_label: &'static str,
    pub english_name: &'static str,
    pub bing_code: &'static str,
    pub google_code: &'static str,
    pub deepl_source: &'static str,
    pub deepl_target: &'static str,
}

const fn lang(
    code: &'static str,
    label: &'static str,
    short_label: &'static str,
    english_name: &'static str,
    bing_code: &'static str,
    google_code: &'static str,
    deepl_source: &'static str,
    deepl_target: &'static str,
) -> LangInfo {
    LangInfo { code, label, short_label, english_name, bing_code, google_code, deepl_source, deepl_target }
}

pub const SUPPORTED_LANGS: &[LangInfo] = &[
    lang("auto", "自动检测", "自动", "Auto-detect", "auto-detect", "auto", "", ""),
    lang("zh-CN", "简体中文", "简中", "Simplified Chinese", "zh-Hans", "zh-CN", "ZH", "ZH-HANS"),
    lang("zh-TW", "繁体中文", "繁中", "Traditional Chinese", "zh-Hant", "zh-TW", "ZH", "ZH-HANT"),
    lang("en", "英语", "EN", "English", "en", "en", "EN", "EN-US"),
    lang("ja", "日语", "JA", "Japanese", "ja", "ja", "JA", "JA"),
    lang("ko", "韩语", "KO", "Korean", "ko", "ko", "KO", "KO"),
    lang("fr", "法语", "FR", "French", "fr", "fr", "FR", "FR"),
    lang("de", "德语", "DE", "German", "de", "de", "DE", "DE"),
    lang("es", "西班牙语", "ES", "Spanish", "es", "es", "ES", "ES"),
    lang("ru", "俄语", "RU", "Russian", "ru", "ru", "RU", "RU"),
    lang("pt", "葡萄牙语", "PT", "Portuguese", "pt", "pt", "PT", "PT-BR"),
    lang("it", "意大利语", "IT", "Italian", "it", "it", "IT", "IT"),
    lang("nl", "荷兰语", "NL", "Dutch", "nl", "nl", "NL", "NL"),
    lang("pl", "波兰语", "PL", "Polish", "pl", "pl", "PL", "PL"),
    lang("sv", "瑞典语", "SV", "Swedish", "sv", "sv", "SV", "SV"),
    lang("no", "挪威语", "NO", "Norwegian", "nb", "no", "NB", "NB"),
    lang("da", "丹麦语", "DA", "Danish", "da", "da", "DA", "DA"),
    lang("fi", "芬兰语", "FI", "Finnish", "fi", "fi", "FI", "FI"),
    lang("cs", "捷克语", "CS", "Czech", "cs", "cs", "CS", "CS"),
    lang("el", "希腊语", "EL", "Greek", "el", "el", "EL", "EL"),
    lang("tr", "土耳其语", "TR", "Turkish", "tr", "tr", "TR", "TR"),
    lang("ar", "阿拉伯语", "AR", "Arabic", "ar", "ar", "AR", "AR"),
    lang("he", "希伯来语", "HE", "Hebrew", "he", "iw", "", ""),
    lang("th", "泰语", "TH", "Thai", "th", "th", "", ""),
    lang("vi", "越南语", "VI", "Vietnamese", "vi", "vi", "", ""),
    lang("id", "印度尼西亚语", "ID", "Indonesian", "id", "id", "ID", "ID"),
    lang("ms", "马来语", "MS", "Malay", "ms", "ms", "", ""),
    lang("hi", "印地语", "HI", "Hindi", "hi", "hi", "", ""),
    lang("uk", "乌克兰语", "UK", "Ukrainian", "uk", "uk", "UK", "UK"),
    lang("ro", "罗马尼亚语", "RO", "Romanian", "ro", "ro", "RO", "RO"),
    lang("hu", "匈牙利语", "HU", "Hungarian", "hu", "hu", "HU", "HU"),
    lang("sk", "斯洛伐克语", "SK", "Slovak", "sk", "sk", "SK", "SK"),
    lang("bg", "保加利亚语", "BG", "Bulgarian", "bg", "bg", "BG", "BG"),
    lang("ca", "加泰罗尼亚语", "CA", "Catalan", "ca", "ca", "", ""),
    lang("hr", "克罗地亚语", "HR", "Croatian", "hr", "hr", "", ""),
    lang("sl", "斯洛文尼亚语", "SL", "Slovenian", "sl", "sl", "SL", "SL"),
    lang("et", "爱沙尼亚语", "ET", "Estonian", "et", "et", "ET", "ET"),
];

pub fn find_lang(code: &str) -> &'static LangInfo {
    let trimmed = code.trim();
    if trimmed == "自动（中↔英）" || trimmed == "自动(中↔英)" || trimmed == "自动" {
        return &SUPPORTED_LANGS[0];
    }
    SUPPORTED_LANGS
        .iter()
        .find(|l| l.code.eq_ignore_ascii_case(trimmed) || l.label == trimmed)
        .unwrap_or(&SUPPORTED_LANGS[0])
}

pub fn find_target_lang(code: &str) -> &'static LangInfo {
    let l = find_lang(code);
    if l.code == "auto" { find_lang("zh-CN") } else { l }
}

pub fn normalize_target_pref(code: &str) -> &'static str {
    find_lang(code).code
}

pub fn baidu_lang_code(code: &str) -> &'static str {
    match code {
        "auto" => "auto",
        "zh-CN" => "zh",
        "zh-TW" => "cht",
        "en" => "en",
        "ja" => "jp",
        "ko" => "kor",
        "fr" => "fra",
        "de" => "de",
        "es" => "spa",
        "ru" => "ru",
        "pt" => "pt",
        "it" => "it",
        "nl" => "nl",
        "pl" => "pl",
        "sv" => "swe",
        "no" => "nor",
        "da" => "dan",
        "fi" => "fin",
        "cs" => "cs",
        "el" => "el",
        "tr" => "tr",
        "ar" => "ara",
        "he" => "heb",
        "th" => "th",
        "vi" => "vie",
        "id" => "id",
        "ms" => "may",
        "hi" => "hi",
        "uk" => "ukr",
        "ro" => "rom",
        "hu" => "hu",
        "sk" => "sk",
        "bg" => "bul",
        "ca" => "cat",
        "hr" => "hrv",
        "sl" => "slo",
        "et" => "est",
        _ => "auto",
    }
}

pub fn youdao_lang_code(code: &str) -> &str {
    match code {
        "auto" => "auto",
        "zh-CN" => "zh-CHS",
        "zh-TW" => "zh-CHT",
        other => other,
    }
}

pub fn ali_lang_code(code: &str) -> &str {
    match code {
        "auto" => "auto",
        "zh-CN" => "zh",
        "zh-TW" => "zh-tw",
        other => other,
    }
}

pub fn lang_from_provider_code(code: &str) -> &'static str {
    let lower = code.trim().to_ascii_lowercase();
    match lower.as_str() {
        "zh" | "zh-chs" | "zh-hans" | "zh-cn" => return "zh-CN",
        "cht" | "zh-cht" | "zh-hant" | "zh-tw" | "zh-hk" => return "zh-TW",
        "jp" => return "ja",
        "kor" => return "ko",
        "fra" => return "fr",
        "spa" => return "es",
        "vie" => return "vi",
        "ara" => return "ar",
        "swe" => return "sv",
        "dan" => return "da",
        "fin" => return "fi",
        "bul" => return "bg",
        "rom" => return "ro",
        "slo" => return "sl",
        "est" => return "et",
        "iw" | "heb" => return "he",
        "nb" | "nor" => return "no",
        "may" => return "ms",
        _ => {}
    }
    let primary = lower.split(['-', '_']).next().unwrap_or("");
    for l in SUPPORTED_LANGS.iter().skip(1) {
        if l.code.eq_ignore_ascii_case(primary)
            || l.bing_code.eq_ignore_ascii_case(&lower)
            || l.google_code.eq_ignore_ascii_case(&lower)
        {
            return l.code;
        }
    }
    "auto"
}

fn valid_hex_color(value: String, fallback: String) -> String {
    let s = value.trim();
    let hex = s.strip_prefix('#').unwrap_or("");
    if (hex.len() == 6 || hex.len() == 8) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{hex}")
    } else {
        fallback
    }
}

#[derive(Clone, Debug)]
pub struct PluginConfig {
    pub engine: EngineKind,
    pub source_lang: String,
    pub target_lang: String,
    pub auto_flip_zh_en: bool,
    pub split_camel_case: bool,
    pub selection_mode: String,
    pub show_bubble_on_inline: bool,
    pub inline_hint_color: String,
    pub comment_keep_original: bool,
    pub enable_cache: bool,
    pub show_status_bar: bool,
    pub youdao_domain: String,
    pub azure_region: String,
    pub deepl_plan: String,
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            engine: EngineKind::Baidu,
            source_lang: "auto".to_owned(),
            target_lang: "auto".to_owned(),
            auto_flip_zh_en: true,
            split_camel_case: true,
            selection_mode: "inclusive".to_owned(),
            show_bubble_on_inline: true,
            inline_hint_color: "#6ec1e4".to_owned(),
            comment_keep_original: false,
            enable_cache: true,
            show_status_bar: true,
            youdao_domain: "general".to_owned(),
            azure_region: String::new(),
            deepl_plan: "free".to_owned(),
        }
    }
}

impl PluginConfig {
    pub fn load() -> Self {
        let d = Self::default();
        let stored_engine = host::storage::get(STORAGE_ENGINE).ok().flatten();
        let stored_src = host::storage::get(STORAGE_SOURCE_LANG).ok().flatten();
        let stored_tgt = host::storage::get(STORAGE_TARGET_LANG).ok().flatten();

        let engine_raw = stored_engine
            .or_else(|| host::setting_string("engine"))
            .unwrap_or_else(|| d.engine.id().to_owned());
        let source_raw = stored_src
            .or_else(|| host::setting_string("sourceLang"))
            .unwrap_or(d.source_lang);
        let target_raw = stored_tgt
            .or_else(|| host::setting_string("targetLang"))
            .unwrap_or(d.target_lang);

        let selection_mode = host::setting_string("selectionMode")
            .and_then(|s| match s.trim() {
                "inclusive" | "完整标识符" => Some("inclusive".to_owned()),
                "exclusive" | "仅当前子词" => Some("exclusive".to_owned()),
                _ => None,
            })
            .unwrap_or(d.selection_mode);

        let deepl_plan = host::storage::get(STORAGE_DEEPL_PLAN)
            .ok()
            .flatten()
            .or_else(|| host::setting_string("deeplPlan"))
            .filter(|s| s == "free" || s == "pro")
            .unwrap_or(d.deepl_plan);

        let youdao_domain = host::storage::get(STORAGE_YOUDAO_DOMAIN)
            .ok()
            .flatten()
            .or_else(|| host::setting_string("youdaoDomain"))
            .filter(|s| matches!(s.as_str(), "general" | "computers" | "medicine" | "finance" | "game"))
            .unwrap_or(d.youdao_domain);

        let azure_region = host::storage::get(STORAGE_AZURE_REGION)
            .ok()
            .flatten()
            .or_else(|| host::setting_string("azureRegion"))
            .map(|s| sanitize_azure_region(&s))
            .unwrap_or_default();

        let inline_hint_color = host::setting_string("inlineHintColor")
            .map(|s| valid_hex_color(s, d.inline_hint_color.clone()))
            .unwrap_or(d.inline_hint_color);

        Self {
            engine: EngineKind::from_id(&engine_raw),
            source_lang: find_lang(&source_raw).code.to_owned(),
            target_lang: normalize_target_pref(&target_raw).to_owned(),
            auto_flip_zh_en: host::setting_bool("autoFlipZhEn").unwrap_or(d.auto_flip_zh_en),
            split_camel_case: host::setting_bool("splitCamelCase").unwrap_or(d.split_camel_case),
            selection_mode,
            show_bubble_on_inline: host::setting_bool("showBubbleOnInline").unwrap_or(d.show_bubble_on_inline),
            inline_hint_color,
            comment_keep_original: host::setting_bool("commentKeepOriginal").unwrap_or(d.comment_keep_original),
            enable_cache: host::setting_bool("enableCache").unwrap_or(d.enable_cache),
            show_status_bar: host::setting_bool("showStatusBar").unwrap_or(d.show_status_bar),
            youdao_domain,
            azure_region,
            deepl_plan,
        }
    }

    pub fn set_engine(&mut self, engine: EngineKind) {
        self.engine = engine;
        let _ = host::storage::set(STORAGE_ENGINE, engine.id());
    }

    pub fn set_source_lang(&mut self, code: &str) {
        let resolved = find_lang(code).code.to_owned();
        self.source_lang = resolved.clone();
        let _ = host::storage::set(STORAGE_SOURCE_LANG, &resolved);
    }

    pub fn set_target_lang(&mut self, code: &str) {
        let resolved = normalize_target_pref(code).to_owned();
        self.target_lang = resolved.clone();
        let _ = host::storage::set(STORAGE_TARGET_LANG, &resolved);
    }
}
