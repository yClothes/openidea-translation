//! Multi-engine translation plugin for OpenIDEA.

mod comments;
mod config;
mod engines;
mod md5;
mod sha256;
mod store;
mod text_utils;

use config::{find_target_lang, EngineKind, PluginConfig, SUPPORTED_LANGS};
use engines::{BingAuth, TranslationResult};
use openidea_plugin::host;
use openidea_plugin::views::{Body, View, ViewEvent, Viewport, Views};
use openidea_plugin::{
    register_plugin, Context, DecorationColors, Error, Event, EventKind, Invocation,
    NotificationAction, NotificationLevel, PickItem, Plugin, Position, Range, StatusItem,
    StatusMenuEntry, StyledDecoration, TextEdit,
};
use serde_json::{json, Value};

const STATUS_ID: &str = "translator-state";
const DIALOG_ID: &str = "translate-dialog";
const BUBBLE_ID: &str = "translate-bubble";
const PANEL_ID: &str = "translator";
const DECORATION_SET_INLINE: &str = "translation-inline";
const DECORATION_SET_COMMENTS: &str = "translation-comments";
const STORAGE_COLLAPSE_DICT: &str = "dialog.collapseDict";
const STORAGE_PIN: &str = "dialog.pin";
const PANEL_HTML: &str = include_str!("../web/panel.html");

#[derive(Clone, Debug)]
struct EditorTarget {
    path: String,
    version: u64,
    range: Range,
}

#[derive(Default)]
pub struct TranslationPlugin {
    initialized: bool,
    config: PluginConfig,
    bing_auth: Option<BingAuth>,
    dialog_text: String,
    dialog_result: Option<TranslationResult>,
    dialog_error: Option<String>,
    dialog_target: Option<EditorTarget>,
    dialog_seq: u64,
    dialog_collapse_dict: bool,
    dialog_pin: bool,
    dialog_has_user_target: bool,
    panel_result: Option<TranslationResult>,
    panel_error: Option<String>,
    panel_tab: Option<String>,
    word_of_day_offset: u64,
}

impl TranslationPlugin {
    fn ensure_init(&mut self) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.config = PluginConfig::load();
        self.dialog_collapse_dict = host::storage::get(STORAGE_COLLAPSE_DICT)
            .ok()
            .flatten()
            .as_deref()
            == Some("true");
        self.dialog_pin = host::storage::get(STORAGE_PIN)
            .ok()
            .flatten()
            .as_deref()
            == Some("true");
        let _ = host::subscribe(EventKind::SettingsChanged);
        self.update_status_bar();
    }

    fn reload_config(&mut self) {
        self.config = PluginConfig::load();
        self.update_status_bar();
    }

    fn update_status_bar(&self) {
        if !self.config.show_status_bar {
            host::remove_status_item(STATUS_ID);
            return;
        }
        let tgt_label = if self.config.target_lang == "auto" {
            "自动".to_owned()
        } else {
            find_target_lang(&self.config.target_lang).short_label.to_owned()
        };
        let item = StatusItem {
            text: format!("译 · {} → {tgt_label}", self.config.engine.display_name()),
            tooltip: Some("Translation 翻译插件（点击打开快捷菜单）".to_owned()),
            command: Some("translate".to_owned()),
        };
        let menu = vec![
            StatusMenuEntry::Header(format!("当前引擎：{}", self.config.engine.display_name())),
            StatusMenuEntry::action("翻译选中内容（弹窗）", "translate").with_description("Ctrl+Shift+Y"),
            StatusMenuEntry::action("快速翻译（行内/气泡）", "translate-inline").with_description("Ctrl+Shift+U"),
            StatusMenuEntry::action("翻译并替换…", "translate-replace").with_description("Ctrl+Shift+X"),
            StatusMenuEntry::action("翻译剪贴板内容", "translate-clipboard"),
            StatusMenuEntry::Separator,
            StatusMenuEntry::action("注释行内译文预览", "translate-comments-preview"),
            StatusMenuEntry::action("批量翻译并替换注释", "translate-comments-replace"),
            StatusMenuEntry::action("清除行内译文预览", "clear-inline"),
            StatusMenuEntry::Separator,
            StatusMenuEntry::action("打开翻译与生词本面板", "open-panel"),
            StatusMenuEntry::action("检查各引擎凭据状态", "check-credentials"),
            StatusMenuEntry::action("每日一词", "word-of-day"),
            StatusMenuEntry::Separator,
            StatusMenuEntry::action("切换翻译引擎…", "switch-engine"),
            StatusMenuEntry::action("切换目标语言…", "switch-target-lang"),
            StatusMenuEntry::action("清空翻译缓存", "clear-cache"),
        ];
        if host::set_status_item_menu(STATUS_ID, &item, &menu).is_err() {
            host::set_status_item(STATUS_ID, &item);
        }
    }

    fn engines_json() -> Value {
        json!(EngineKind::ALL
            .iter()
            .map(|e| json!({ "id": e.id(), "name": e.display_name() }))
            .collect::<Vec<_>>())
    }

    fn langs_json() -> Value {
        json!(SUPPORTED_LANGS
            .iter()
            .map(|l| json!({ "code": l.code, "label": l.label }))
            .collect::<Vec<_>>())
    }

    fn variants_json(res: &TranslationResult) -> Value {
        json!(text_utils::build_replace_variants(&res.translation)
            .into_iter()
            .map(|v| json!({ "key": v.key, "label": v.label, "text": v.text }))
            .collect::<Vec<_>>())
    }

    fn extract_editor_text(
        &self,
        ctx: &Invocation,
        force_exclusive: bool,
    ) -> Option<(String, EditorTarget)> {
        let editor = ctx.editor()?;
        let path = editor.path();
        let doc = editor.document().ok()?;
        let selections = editor.selections().ok()?;
        let first = selections.first().copied()?;

        if first.start != first.end {
            let text = doc.text_in(first)?;
            if !text.trim().is_empty() {
                return Some((
                    text.to_owned(),
                    EditorTarget { path, version: doc.version, range: first },
                ));
            }
        }

        let exclusive = force_exclusive || self.config.selection_mode == "exclusive";
        let (range, word) = text_utils::pick_word_at_caret(&doc.text, first.start, exclusive)?;
        Some((word, EditorTarget { path, version: doc.version, range }))
    }

    fn run_translate(
        &mut self,
        raw_text: &str,
        override_engine: Option<EngineKind>,
        override_src: Option<&str>,
        override_tgt: Option<&str>,
    ) -> Result<TranslationResult, Error> {
        let original = raw_text.trim();
        if original.is_empty() {
            return Err(Error::Invalid("没有可翻译的文本".into()));
        }

        let mut cfg = self.config.clone();
        if let Some(e) = override_engine {
            cfg.engine = e;
        }
        let src = override_src.unwrap_or(&cfg.source_lang);
        let base_tgt = override_tgt.unwrap_or(&cfg.target_lang);

        // Per-line mixed zh <-> en auto-detection when target is `auto`.
        if base_tgt == "auto" && original.contains('\n') && text_utils::has_mixed_zh_en_lines(original) {
            return self.run_mixed_multiline_translate(&cfg, original, src);
        }

        let effective_tgt = if base_tgt == "auto" {
            text_utils::detect_zh_en_target(original).to_owned()
        } else if override_tgt.is_none() {
            text_utils::resolve_target_lang(original, base_tgt, cfg.auto_flip_zh_en)
        } else {
            base_tgt.to_owned()
        };

        let query = text_utils::normalize_for_translation(original, cfg.split_camel_case);
        let key = store::cache_key(cfg.engine.id(), src, &effective_tgt, &query);

        if cfg.enable_cache {
            if let Some(mut cached) = store::get_cached(&key) {
                cached.from_cache = true;
                cached.original = original.to_owned();
                store::push_history(&cached);
                return Ok(cached);
            }
        }

        let result = engines::translate(&cfg, original, &query, src, &effective_tgt, &mut self.bing_auth)?;
        if cfg.enable_cache {
            store::put_cached(key, result.clone());
        }
        store::push_history(&result);
        Ok(result)
    }

    /// Translates mixed Chinese/English multi-line text line by line in batches grouped by target language.
    fn run_mixed_multiline_translate(
        &mut self,
        cfg: &PluginConfig,
        original: &str,
        src: &str,
    ) -> Result<TranslationResult, Error> {
        let key = store::cache_key(cfg.engine.id(), src, "auto-mixed", original);
        if cfg.enable_cache {
            if let Some(mut cached) = store::get_cached(&key) {
                cached.from_cache = true;
                cached.original = original.to_owned();
                store::push_history(&cached);
                return Ok(cached);
            }
        }

        let raw_lines: Vec<&str> = original.split('\n').collect();
        let mut to_zh_idx = Vec::new();
        let mut to_zh_texts = Vec::new();
        let mut to_en_idx = Vec::new();
        let mut to_en_texts = Vec::new();
        let mut outputs: Vec<String> = raw_lines
            .iter()
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
            .collect();

        for (i, line) in raw_lines.iter().enumerate() {
            let trimmed = line.strip_suffix('\r').unwrap_or(line).trim();
            if trimmed.is_empty() || !trimmed.chars().any(char::is_alphabetic) {
                continue;
            }
            let normalized = text_utils::normalize_for_translation(trimmed, cfg.split_camel_case);
            if text_utils::detect_zh_en_target(trimmed) == "en" {
                to_en_idx.push(i);
                to_en_texts.push(normalized);
            } else {
                to_zh_idx.push(i);
                to_zh_texts.push(normalized);
            }
        }

        if !to_zh_texts.is_empty() {
            let translated = engines::translate_batch(cfg, &to_zh_texts, src, "zh-CN", &mut self.bing_auth)?;
            for (idx, text) in to_zh_idx.into_iter().zip(translated.into_iter()) {
                outputs[idx] = text;
            }
        }
        if !to_en_texts.is_empty() {
            let translated = engines::translate_batch(cfg, &to_en_texts, src, "en", &mut self.bing_auth)?;
            for (idx, text) in to_en_idx.into_iter().zip(translated.into_iter()) {
                outputs[idx] = text;
            }
        }

        let result = TranslationResult {
            engine: cfg.engine.id().to_owned(),
            original: original.to_owned(),
            query: original.to_owned(),
            translation: outputs.join("\n"),
            src_lang: src.to_owned(),
            target_lang: "auto".to_owned(),
            detected_lang: "auto".to_owned(),
            src_transliteration: None,
            tgt_transliteration: None,
            spell_correction: None,
            dict: Vec::new(),
            examples: Vec::new(),
            alternatives: Vec::new(),
            from_cache: false,
        };
        if cfg.enable_cache {
            store::put_cached(key, result.clone());
        }
        store::push_history(&result);
        Ok(result)
    }

    fn is_result_starred(res: &TranslationResult) -> bool {
        let id = format!("{}|{}", res.original.trim().to_lowercase(), res.target_lang);
        store::get_wordbook().iter().any(|w| w.id == id)
    }

    fn push_dialog_state(&self, sync_text: bool, loading: bool, toast: Option<&str>) {
        let variants = self.dialog_result.as_ref().map(Self::variants_json).unwrap_or_else(|| json!([]));
        let is_starred = self.dialog_result.as_ref().is_some_and(Self::is_result_starred);
        let displayed_tgt = if self.config.target_lang == "auto" {
            "auto"
        } else if !self.dialog_has_user_target {
            self.dialog_result
                .as_ref()
                .map(|r| r.target_lang.as_str())
                .unwrap_or(self.config.target_lang.as_str())
        } else {
            self.config.target_lang.as_str()
        };
        let payload = json!({
            "op": "state",
            "seq": self.dialog_seq,
            "engine": self.config.engine.id(),
            "src": self.config.source_lang,
            "tgt": displayed_tgt,
            "text": self.dialog_text,
            "syncText": sync_text,
            "canReplace": self.dialog_target.is_some(),
            "loading": loading,
            "error": self.dialog_error,
            "result": self.dialog_result,
            "variants": variants,
            "isStarred": is_starred,
            "collapseDict": self.dialog_collapse_dict,
            "pin": self.dialog_pin,
            "hasUserSetTarget": self.dialog_has_user_target,
            "history": store::get_history().into_iter().take(20).collect::<Vec<_>>(),
            "engines": Self::engines_json(),
            "langs": Self::langs_json(),
            "creds": {
                "baidu": engines::has_private_creds("baidu.json"),
                "youdao": engines::has_private_creds("youdao.json"),
                "ali": engines::has_private_creds("ali.json"),
                "azure": host::secret_is_set("azure-translator-key"),
                "deepl": host::secret_is_set("deepl-api-key"),
            },
            "youdaoDomain": self.config.youdao_domain,
            "azureRegion": self.config.azure_region,
            "deeplPlan": self.config.deepl_plan,
            "toast": toast,
        });
        let _ = host::post_view_message(DIALOG_ID, &payload.to_string());
    }

    fn settings_status_json(&self) -> Value {
        json!({
            "youdaoDomain": self.config.youdao_domain,
            "azureRegion": self.config.azure_region,
            "deeplPlan": self.config.deepl_plan,
            "creds": {
                "baidu": engines::has_private_creds("baidu.json"),
                "youdao": engines::has_private_creds("youdao.json"),
                "ali": engines::has_private_creds("ali.json"),
                "azure": host::secret_is_set("azure-translator-key"),
                "deepl": host::secret_is_set("deepl-api-key"),
            }
        })
    }

    fn push_panel_state(&self, loading: bool, toast: Option<&str>) {
        let payload = json!({
            "op": "panel-state",
            "engine": self.config.engine.id(),
            "src": self.config.source_lang,
            "tgt": self.config.target_lang,
            "loading": loading,
            "error": self.panel_error,
            "result": self.panel_result,
            "history": store::get_history(),
            "wordbook": store::get_wordbook(),
            "engines": Self::engines_json(),
            "langs": Self::langs_json(),
            "settings": self.settings_status_json(),
            "tab": self.panel_tab,
            "toast": toast,
        });
        let _ = host::post_view_message(PANEL_ID, &payload.to_string());
    }

    fn open_translate_dialog(&mut self, text: String, target: Option<EditorTarget>) -> Result<(), Error> {
        self.dialog_seq = self.dialog_seq.wrapping_add(1);
        self.dialog_text = text.clone();
        self.dialog_target = target;
        self.dialog_result = None;
        self.dialog_error = None;
        self.dialog_has_user_target = false;

        if !text.trim().is_empty() {
            match self.run_translate(&text, None, None, None) {
                Ok(res) => self.dialog_result = Some(res),
                Err(e) => self.dialog_error = Some(e.to_string()),
            }
        }
        host::reveal_view(DIALOG_ID)?;
        self.push_dialog_state(true, false, None);
        Ok(())
    }

    fn apply_replacement(&self, ctx: &Invocation, target: &EditorTarget, new_text: &str) -> Result<(), Error> {
        let editor = ctx.editor().ok_or_else(|| Error::Invalid("请先聚焦到目标编辑器".into()))?;
        if editor.path() != target.path {
            return Err(Error::Invalid("当前编辑器已切换，请重新选中文本再替换".into()));
        }
        let edits = [TextEdit { range: target.range, text: new_text.to_owned() }];
        editor.apply_edits(target.version, &edits).map(|_| ()).map_err(|e| match e {
            Error::Stale => Error::Stale,
            other => other,
        })
    }

    fn cmd_translate(&mut self, ctx: &Invocation, exclusive: bool) -> Result<Option<String>, Error> {
        match self.extract_editor_text(ctx, exclusive) {
            Some((text, target)) => self.open_translate_dialog(text, Some(target))?,
            None => self.open_translate_dialog(String::new(), None)?,
        }
        Ok(None)
    }

    fn cmd_translate_inline(&mut self, ctx: &Invocation) -> Result<Option<String>, Error> {
        let (text, target) = self
            .extract_editor_text(ctx, false)
            .ok_or_else(|| Error::Invalid("请先选中文本或将光标放在单词上".into()))?;
        let res = self.run_translate(&text, None, None, None)?;

        let single_line = res.translation.replace('\n', " ");
        let short_after: String = if single_line.chars().count() > 60 {
            format!("  译: {}…", single_line.chars().take(60).collect::<String>())
        } else {
            format!("  译: {single_line}")
        };
        let mut hover_md = format!("**{} → {}** (`{}`)\n\n{}", res.detected_lang, res.target_lang, res.engine, res.translation);
        if let Some(ref ph) = res.src_transliteration {
            hover_md.push_str(&format!("\n\n*音标*: `/{ph}/`"));
        }
        if !res.dict.is_empty() {
            hover_md.push_str("\n\n---\n");
            for d in &res.dict {
                hover_md.push_str(&format!("- **{}** {}\n", d.pos, d.terms.join("；")));
            }
        }

        let end_pos = Position::new(target.range.end.line, target.range.end.character);
        let item = StyledDecoration {
            range: Range::new(end_pos, end_pos),
            style: String::new(),
            hover: None,
            after: Some(short_after),
            markdown_hover: Some(hover_md),
            colors: Some(DecorationColors {
                foreground: Some(self.config.inline_hint_color.clone()),
                background: None,
            }),
        };
        let _ = host::set_styled_decorations(&target.path, DECORATION_SET_INLINE, &[item]);

        if self.config.show_bubble_on_inline {
            let bubble_payload = json!({
                "engine": res.engine,
                "original": res.original,
                "translation": res.translation,
                "phonetic": res.src_transliteration.as_ref().or(res.tgt_transliteration.as_ref()),
                "durationMs": 4500,
            });
            let _ = host::post_view_message(BUBBLE_ID, &bubble_payload.to_string());
        }
        Ok(Some(res.translation))
    }

    fn cmd_translate_replace(&mut self, ctx: &Invocation) -> Result<Option<String>, Error> {
        let (text, target) = self
            .extract_editor_text(ctx, false)
            .ok_or_else(|| Error::Invalid("请先选中文本或将光标放在单词上".into()))?;
        let res = self.run_translate(&text, None, None, None)?;
        let variants = text_utils::build_replace_variants(&res.translation);
        if variants.len() == 1 {
            self.apply_replacement(ctx, &target, &variants[0].text)?;
            return Ok(Some(variants[0].text.clone()));
        }
        let items: Vec<PickItem> = variants
            .iter()
            .map(|v| PickItem::new(v.key, &v.text).description(v.label))
            .collect();
        if let Some(chosen) = host::pick("选择替换格式", &items)? {
            if let Some(v) = variants.iter().find(|i| i.key == chosen) {
                self.apply_replacement(ctx, &target, &v.text)?;
                return Ok(Some(v.text.clone()));
            }
        }
        Ok(None)
    }

    fn cmd_translate_comments(&mut self, ctx: &Invocation, replace: bool) -> Result<Option<String>, Error> {
        let editor = ctx.editor().ok_or_else(|| Error::Invalid("请先打开一个代码文件".into()))?;
        let path = editor.path();
        let lang = editor.language();
        let doc = editor.document()?;
        let selections = editor.selections()?;
        let total_lines = doc.text.split('\n').count();
        let (start_line, end_line) = match selections.first() {
            Some(sel) if sel.start != sel.end => (sel.start.line as usize, sel.end.line as usize),
            _ => (0, total_lines.saturating_sub(1)),
        };

        let spans = comments::extract_comments(&doc.text, &lang, start_line, end_line, 80);
        if spans.is_empty() {
            host::notify(NotificationLevel::Info, "Translation", "未检测到可翻译的注释内容。");
            return Ok(None);
        }

        let task = host::begin_task(&format!("正在翻译 {} 条注释…", spans.len()), true);
        let texts: Vec<String> = spans.iter().map(|s| s.text.clone()).collect();
        let sample = texts.join(" ");
        let target_lang = text_utils::resolve_target_lang(&sample, &self.config.target_lang, self.config.auto_flip_zh_en);
        let cfg = self.config.clone();

        task.report(0, Some(spans.len() as u32), Some(&format!("使用 {} 批量翻译…", cfg.engine.display_name())));
        let translated = engines::translate_batch(&cfg, &texts, &cfg.source_lang, &target_lang, &mut self.bing_auth)?;
        if task.is_cancelled() {
            return Err(Error::Cancelled);
        }

        if replace {
            let keep_orig = self.config.comment_keep_original;
            let edits: Vec<TextEdit> = spans
                .iter()
                .zip(translated.iter())
                .filter(|(s, t)| !t.trim().is_empty() && t.trim() != s.text.trim())
                .map(|(s, t)| {
                    let clean_t = t.trim().replace('\n', " ");
                    let new_text = if keep_orig {
                        format!("{} | {clean_t}", s.text)
                    } else {
                        clean_t
                    };
                    TextEdit { range: s.content_range(), text: new_text }
                })
                .collect();
            if edits.is_empty() {
                host::notify(NotificationLevel::Info, "Translation", "注释无需替换。");
                return Ok(None);
            }
            editor.apply_edits(doc.version, &edits)?;
            host::notify(
                NotificationLevel::Info,
                "Translation",
                &format!("已替换 {} 条注释译文（支持 Ctrl+Z 撤销）。", edits.len()),
            );
        } else {
            let items: Vec<StyledDecoration> = spans
                .iter()
                .zip(translated.iter())
                .filter(|(s, t)| !t.trim().is_empty() && t.trim() != s.text.trim())
                .map(|(s, t)| {
                    let clean_t = t.trim().replace('\n', " ");
                    let short: String = if clean_t.chars().count() > 64 {
                        format!("  // {}…", clean_t.chars().take(64).collect::<String>())
                    } else {
                        format!("  // {clean_t}")
                    };
                    StyledDecoration {
                        range: s.eol_range(),
                        style: String::new(),
                        hover: None,
                        after: Some(short),
                        markdown_hover: Some(format!("**原文**\n\n{}\n\n**译文**\n\n{}", s.text, clean_t)),
                        colors: Some(DecorationColors {
                            foreground: Some(self.config.inline_hint_color.clone()),
                            background: None,
                        }),
                    }
                })
                .collect();
            let count = items.len();
            host::set_styled_decorations(&path, DECORATION_SET_COMMENTS, &items)?;
            host::notify(
                NotificationLevel::Info,
                "Translation",
                &format!("已在行尾预览 {count} 条注释译文（可通过「清除行内译文预览」关闭）。"),
            );
        }
        Ok(None)
    }

    fn cmd_clear_inline(&self) -> Result<Option<String>, Error> {
        let _ = host::clear_decorations(DECORATION_SET_INLINE);
        let _ = host::clear_decorations(DECORATION_SET_COMMENTS);
        Ok(None)
    }

    fn cmd_word_of_day(&mut self) -> Result<Option<String>, Error> {
        let (word, meaning, from_wb) = store::pick_word_of_day(self.word_of_day_offset);
        self.word_of_day_offset = self.word_of_day_offset.wrapping_add(1);
        let source_tag = if from_wb { "来自你的生词本" } else { "精选开发高频词" };
        let body = format!("{word} — {meaning}（{source_tag}）");
        let actions = [
            NotificationAction {
                label: "查看详情".to_owned(),
                command: "translate-word".to_owned(),
                argument: Some(word),
            },
            NotificationAction {
                label: "换一个".to_owned(),
                command: "word-of-day".to_owned(),
                argument: None,
            },
        ];
        if host::notify_with_actions(NotificationLevel::Info, "每日一词", &body, &actions).is_err() {
            host::notify(NotificationLevel::Info, "每日一词", &body);
        }
        Ok(None)
    }

    fn cmd_translate_clipboard(&mut self) -> Result<Option<String>, Error> {
        let content = host::read_clipboard()?;
        let text = content
            .text
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| Error::Invalid("剪贴板中没有文本内容".into()))?;
        self.open_translate_dialog(text, None)?;
        Ok(None)
    }

    fn cmd_add_wordbook(&mut self, ctx: &Invocation) -> Result<Option<String>, Error> {
        let (text, _) = self
            .extract_editor_text(ctx, false)
            .ok_or_else(|| Error::Invalid("请先选中文本或将光标放在单词上".into()))?;
        let res = self.run_translate(&text, None, None, None)?;
        store::add_wordbook_entry(&res, None);
        self.panel_tab = Some("wordbook".to_owned());
        self.push_panel_state(false, Some("已收藏到生词本"));
        host::notify(NotificationLevel::Info, "Translation", &format!("已收藏：{} → {}", res.original, res.translation));
        Ok(None)
    }

    fn cmd_switch_engine(&mut self) -> Result<Option<String>, Error> {
        let items: Vec<PickItem> = EngineKind::ALL
            .iter()
            .map(|e| {
                let mark = if *e == self.config.engine { "✓ 当前" } else { "" };
                PickItem::new(e.id(), e.display_name()).description(mark)
            })
            .collect();
        if let Some(chosen) = host::pick("选择翻译引擎", &items)? {
            let engine = EngineKind::from_id(&chosen);
            self.config.set_engine(engine);
            self.update_status_bar();
            self.push_panel_state(false, None);
            host::notify(NotificationLevel::Info, "Translation", &format!("已切换至 {} 翻译引擎", engine.display_name()));
        }
        Ok(None)
    }

    fn cmd_switch_target_lang(&mut self) -> Result<Option<String>, Error> {
        let items: Vec<PickItem> = SUPPORTED_LANGS
            .iter()
            .map(|l| {
                let label = if l.code == "auto" { "自动（中↔英）" } else { l.label };
                let mark = if l.code == self.config.target_lang { "✓ 当前" } else { l.code };
                PickItem::new(l.code, label).description(mark)
            })
            .collect();
        if let Some(chosen) = host::pick("选择目标语言", &items)? {
            self.config.set_target_lang(&chosen);
            self.update_status_bar();
            self.push_panel_state(false, None);
            let label = if chosen == "auto" { "自动（中↔英）" } else { find_target_lang(&chosen).label };
            host::notify(NotificationLevel::Info, "Translation", &format!("目标语言已切换为 {label}"));
        }
        Ok(None)
    }

    fn run_connectivity_test(&self, v: &Value) -> (bool, String, String) {
        let provider = v["provider"].as_str().unwrap_or(self.config.engine.id()).to_owned();
        let engine = EngineKind::from_id(&provider);
        let mut tmp_cfg = self.config.clone();
        if let Some(d) = v["youdaoDomain"].as_str() {
            if matches!(d, "general" | "computers" | "medicine" | "finance" | "game") {
                tmp_cfg.youdao_domain = d.to_owned();
            }
        }
        if let Some(r) = v["azureRegion"].as_str() {
            tmp_cfg.azure_region = config::sanitize_azure_region(r);
        }
        if let Some(p) = v["deeplPlan"].as_str() {
            if p == "free" || p == "pro" {
                tmp_cfg.deepl_plan = p.to_owned();
            }
        }

        let app_id = v["appId"].as_str().unwrap_or("").trim();
        let app_key = v["appKey"].as_str().unwrap_or("").trim();
        let override_creds = if matches!(engine, EngineKind::Baidu | EngineKind::Youdao | EngineKind::Ali)
            && (!app_id.is_empty() || !app_key.is_empty())
        {
            Some((app_id, app_key))
        } else {
            None
        };

        if matches!(engine, EngineKind::Azure | EngineKind::Deepl) {
            let key = v["key"].as_str().unwrap_or("").trim();
            if !key.is_empty() {
                let secret_name = if engine == EngineKind::Azure { "azure-translator-key" } else { "deepl-api-key" };
                if let Err(e) = host::secret_set(secret_name, key) {
                    return (false, provider, format!("保存密钥失败：{e}"));
                }
            }
        }

        match engines::test_connectivity(&tmp_cfg, engine, override_creds) {
            Ok((translated, ms)) => (
                true,
                provider,
                format!("连接成功：hello → {translated}（{ms} ms）"),
            ),
            Err(e) => (false, provider, format!("连接失败：{e}")),
        }
    }

    fn handle_dialog_message(&mut self, msg: &str, ctx: &Invocation) {
        let Ok(v) = serde_json::from_str::<Value>(msg) else { return };
        match v["op"].as_str().unwrap_or("") {
            "init" => self.push_dialog_state(true, false, None),
            "clear" => {
                self.dialog_seq = self.dialog_seq.wrapping_add(1);
                self.dialog_text.clear();
                self.dialog_result = None;
                self.dialog_error = None;
                self.push_dialog_state(false, false, None);
            }
            "translate" => {
                let text = v["text"].as_str().unwrap_or("").to_owned();
                let seq = v["seq"].as_u64().unwrap_or_else(|| self.dialog_seq.wrapping_add(1));
                let engine = v["engine"].as_str().map(EngineKind::from_id);
                let src = v["src"].as_str();
                let tgt = v["tgt"].as_str();
                let user_set_target = v["userSetTarget"].as_bool().unwrap_or(self.dialog_has_user_target);
                self.dialog_seq = seq;
                self.dialog_has_user_target = user_set_target;
                if let Some(e) = engine { self.config.set_engine(e); }
                if let Some(s) = src { self.config.set_source_lang(s); }
                if let Some(t) = tgt { self.config.set_target_lang(t); }
                self.update_status_bar();
                self.dialog_text = text.clone();
                if text.trim().is_empty() {
                    self.dialog_result = None;
                    self.dialog_error = None;
                    self.push_dialog_state(false, false, None);
                    return;
                }
                self.dialog_error = None;
                self.push_dialog_state(false, true, None);
                match self.run_translate(&text, engine, src, tgt) {
                    Ok(mut res) => {
                        // If detected language matches target language, auto flip once and re-translate.
                        if res.detected_lang != "auto"
                            && res.target_lang != "auto"
                            && res.detected_lang == res.target_lang
                            && tgt != Some("auto")
                            && !user_set_target
                        {
                            let flipped = if res.target_lang == "en" { "zh-CN" } else { "en" };
                            self.config.set_target_lang(flipped);
                            self.update_status_bar();
                            if let Ok(flipped_res) = self.run_translate(&text, engine, src, Some(flipped)) {
                                res = flipped_res;
                            }
                        }
                        self.dialog_result = Some(res);
                    }
                    Err(e) => {
                        self.dialog_result = None;
                        self.dialog_error = Some(e.to_string());
                    }
                }
                self.push_dialog_state(false, false, None);
            }
            "copy" => {
                if let Some(text) = v["text"].as_str() {
                    let _ = host::copy_to_clipboard(text);
                }
            }
            "toggle-star" | "bookmark" => {
                if let Some(ref res) = self.dialog_result {
                    let id = format!("{}|{}", res.original.trim().to_lowercase(), res.target_lang);
                    if Self::is_result_starred(res) {
                        store::remove_wordbook_entry(&id);
                        self.push_dialog_state(false, false, None);
                    } else {
                        store::add_wordbook_entry(res, None);
                        self.push_dialog_state(false, false, None);
                    }
                    self.push_panel_state(false, None);
                }
            }
            "set-collapse-dict" => {
                if let Some(collapsed) = v["collapsed"].as_bool() {
                    self.dialog_collapse_dict = collapsed;
                    let _ = host::storage::set(STORAGE_COLLAPSE_DICT, if collapsed { "true" } else { "false" });
                }
            }
            "set-pin" => {
                if let Some(pin) = v["pin"].as_bool() {
                    self.dialog_pin = pin;
                    let _ = host::storage::set(STORAGE_PIN, if pin { "true" } else { "false" });
                }
            }
            "set-engine" => {
                if let Some(e_id) = v["engine"].as_str() {
                    let engine = EngineKind::from_id(e_id);
                    self.config.set_engine(engine);
                    self.update_status_bar();
                    self.push_panel_state(false, None);
                }
            }
            "open-settings" => {
                self.panel_tab = Some("settings".to_owned());
                let _ = host::reveal_view(PANEL_ID);
                self.push_panel_state(false, None);
            }
            "save-creds" => {
                let provider = v["provider"].as_str().unwrap_or("");
                let app_id = v["appId"].as_str().unwrap_or("");
                let app_key = v["appKey"].as_str().unwrap_or("");
                if provider == "youdao" {
                    if let Some(d) = v["youdaoDomain"].as_str() {
                        if matches!(d, "general" | "computers" | "medicine" | "finance" | "game") {
                            self.config.youdao_domain = d.to_owned();
                            let _ = host::storage::set(config::STORAGE_YOUDAO_DOMAIN, d);
                        }
                    }
                }
                match engines::save_private_creds(provider, app_id, app_key) {
                    Ok(()) => {
                        self.config.set_engine(EngineKind::from_id(provider));
                        self.update_status_bar();
                        self.push_dialog_state(false, false, Some("凭据已保存"));
                        self.push_panel_state(false, None);
                    }
                    Err(e) => {
                        self.push_dialog_state(false, false, Some(&e.to_string()));
                    }
                }
            }
            "save-secret-engine" => {
                let provider = v["provider"].as_str().unwrap_or("");
                let key = v["key"].as_str().unwrap_or("").trim();
                let (secret_name, engine) = match provider {
                    "azure" => ("azure-translator-key", EngineKind::Azure),
                    "deepl" => ("deepl-api-key", EngineKind::Deepl),
                    _ => return,
                };
                if provider == "azure" {
                    if let Some(r) = v["azureRegion"].as_str() {
                        let clean = config::sanitize_azure_region(r);
                        self.config.azure_region = clean.clone();
                        let _ = host::storage::set(config::STORAGE_AZURE_REGION, &clean);
                    }
                } else if provider == "deepl" {
                    if let Some(p) = v["deeplPlan"].as_str() {
                        if p == "free" || p == "pro" {
                            self.config.deepl_plan = p.to_owned();
                            let _ = host::storage::set(config::STORAGE_DEEPL_PLAN, p);
                        }
                    }
                }
                if !key.is_empty() {
                    if let Err(e) = host::secret_set(secret_name, key) {
                        self.push_dialog_state(false, false, Some(&format!("保存密钥失败：{e}")));
                        return;
                    }
                }
                self.config.set_engine(engine);
                self.update_status_bar();
                self.push_dialog_state(false, false, Some("配置已保存"));
                self.push_panel_state(false, None);
            }
            "test-engine" => {
                let (ok, provider, message) = self.run_connectivity_test(&v);
                let payload = json!({
                    "op": "test-result",
                    "provider": provider,
                    "ok": ok,
                    "message": message,
                });
                let _ = host::post_view_message(DIALOG_ID, &payload.to_string());
                self.push_panel_state(false, None);
            }
            "replace" => {
                if let (Some(target), Some(text)) = (&self.dialog_target, v["text"].as_str()) {
                    if let Err(e) = self.apply_replacement(ctx, target, text) {
                        let msg = if matches!(e, Error::Stale) {
                            "文档已在翻译期间被修改，请重新选中再替换".to_owned()
                        } else {
                            e.to_string()
                        };
                        host::notify(NotificationLevel::Error, "Translation 替换失败", &msg);
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_panel_message(&mut self, msg: &str) {
        let Ok(v) = serde_json::from_str::<Value>(msg) else { return };
        match v["op"].as_str().unwrap_or("") {
            "panel-init" => self.push_panel_state(false, None),
            "panel-translate" => {
                let text = v["text"].as_str().unwrap_or("").to_owned();
                let engine = v["engine"].as_str().map(EngineKind::from_id);
                let src = v["src"].as_str();
                let tgt = v["tgt"].as_str();
                if let Some(e) = engine { self.config.set_engine(e); }
                if let Some(s) = src { self.config.set_source_lang(s); }
                if let Some(t) = tgt { self.config.set_target_lang(t); }
                self.update_status_bar();
                self.panel_error = None;
                self.push_panel_state(true, None);
                match self.run_translate(&text, engine, src, tgt) {
                    Ok(res) => self.panel_result = Some(res),
                    Err(e) => {
                        self.panel_result = None;
                        self.panel_error = Some(e.to_string());
                    }
                }
                self.panel_tab = None;
                self.push_panel_state(false, None);
            }
            "copy" => {
                if let Some(text) = v["text"].as_str() {
                    let _ = host::copy_to_clipboard(text);
                }
            }
            "bookmark" => {
                if let Some(ref res) = self.panel_result {
                    store::add_wordbook_entry(res, None);
                    self.push_panel_state(false, Some("已收藏到生词本"));
                }
            }
            "wb-delete" => {
                if let Some(id) = v["id"].as_str() {
                    store::remove_wordbook_entry(id);
                    self.push_panel_state(false, None);
                }
            }
            "wb-note" => {
                if let (Some(id), Some(note)) = (v["id"].as_str(), v["note"].as_str()) {
                    store::update_wordbook_note(id, note);
                    self.push_panel_state(false, None);
                }
            }
            "wb-export-md" => {
                let _ = host::copy_to_clipboard(&store::export_wordbook_markdown());
            }
            "wb-export-json" => {
                let _ = host::copy_to_clipboard(&store::export_wordbook_json());
            }
            "wb-import-json" => {
                if let Some(raw) = v["json"].as_str() {
                    match store::import_wordbook_json(raw) {
                        Ok(added) => {
                            self.panel_tab = Some("wordbook".to_owned());
                            self.push_panel_state(false, Some(&format!("成功导入 {added} 条生词")));
                        }
                        Err(err) => {
                            host::notify(NotificationLevel::Error, "生词本导入失败", &err);
                        }
                    }
                }
            }
            "history-clear" => {
                store::clear_history();
                self.push_panel_state(false, None);
            }
            "panel-set-prefs" => {
                if let Some(e_id) = v["engine"].as_str() {
                    self.config.set_engine(EngineKind::from_id(e_id));
                }
                if let Some(s) = v["src"].as_str() {
                    self.config.set_source_lang(s);
                }
                if let Some(t) = v["tgt"].as_str() {
                    self.config.set_target_lang(t);
                }
                self.update_status_bar();
                self.panel_tab = Some("settings".to_owned());
                self.push_panel_state(false, Some("默认引擎与语言已保存"));
            }
            "panel-clear-cache" => {
                store::clear_cache();
                self.panel_tab = Some("settings".to_owned());
                self.push_panel_state(false, Some("翻译缓存已清空"));
            }
            "panel-save-engine-opts" => {
                if let Some(d) = v["youdaoDomain"].as_str() {
                    if matches!(d, "general" | "computers" | "medicine" | "finance" | "game") {
                        self.config.youdao_domain = d.to_owned();
                        let _ = host::storage::set(config::STORAGE_YOUDAO_DOMAIN, d);
                    }
                }
                if let Some(r) = v["azureRegion"].as_str() {
                    let clean = config::sanitize_azure_region(r);
                    self.config.azure_region = clean.clone();
                    let _ = host::storage::set(config::STORAGE_AZURE_REGION, &clean);
                }
                if let Some(p) = v["deeplPlan"].as_str() {
                    if p == "free" || p == "pro" {
                        self.config.deepl_plan = p.to_owned();
                        let _ = host::storage::set(config::STORAGE_DEEPL_PLAN, p);
                    }
                }
                self.panel_tab = Some("settings".to_owned());
                self.push_panel_state(false, Some("选项已保存"));
            }
            "panel-save-creds" => {
                let provider = v["provider"].as_str().unwrap_or("");
                let app_id = v["appId"].as_str().unwrap_or("");
                let app_key = v["appKey"].as_str().unwrap_or("");
                match engines::save_private_creds(provider, app_id, app_key) {
                    Ok(()) => {
                        let label = match provider {
                            "baidu" => "百度翻译",
                            "youdao" => "有道翻译",
                            "ali" => "阿里翻译",
                            _ => provider,
                        };
                        self.config.set_engine(EngineKind::from_id(provider));
                        self.update_status_bar();
                        self.panel_tab = Some("settings".to_owned());
                        self.push_panel_state(false, Some(&format!("{label}凭据已保存并设为当前引擎")));
                    }
                    Err(e) => {
                        self.panel_tab = Some("settings".to_owned());
                        self.push_panel_state(false, Some(&e.to_string()));
                    }
                }
            }
            "panel-check-creds" => {
                self.panel_tab = Some("settings".to_owned());
                self.push_panel_state(false, Some("凭据状态已刷新"));
            }
            "panel-test-engine" => {
                let (ok, provider, message) = self.run_connectivity_test(&v);
                let payload = json!({
                    "op": "panel-test-result",
                    "provider": provider,
                    "ok": ok,
                    "message": message,
                });
                let _ = host::post_view_message(PANEL_ID, &payload.to_string());
            }
            _ => {}
        }
    }

    fn cmd_check_credentials(&self) -> Result<Option<String>, Error> {
        let mark = |ok: bool| if ok { "已配置" } else { "未配置" };
        let summary = format!(
            "百度：{} · 有道：{} · 阿里：{} · Azure 翻译：{} · DeepL：{} · Bing/Google：免 Key",
            mark(engines::has_private_creds("baidu.json")),
            mark(engines::has_private_creds("youdao.json")),
            mark(engines::has_private_creds("ali.json")),
            mark(host::secret_is_set("azure-translator-key")),
            mark(host::secret_is_set("deepl-api-key")),
        );
        self.push_panel_state(false, Some("凭据状态已刷新"));
        host::notify(NotificationLevel::Info, "Translation 凭据状态", &summary);
        Ok(Some(summary))
    }
}

impl Plugin for TranslationPlugin {
    fn activate(&mut self, _ctx: &Context) -> Result<(), Error> {
        self.ensure_init();
        Ok(())
    }

    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        self.ensure_init();
        match id {
            "translate" => self.cmd_translate(ctx, false),
            "translate-word" => {
                let text = arg.unwrap_or("").to_owned();
                self.open_translate_dialog(text, None)?;
                Ok(None)
            }
            "translate-inline" => self.cmd_translate_inline(ctx),
            "translate-exclusive" => self.cmd_translate(ctx, true),
            "translate-replace" => self.cmd_translate_replace(ctx),
            "translate-clipboard" => self.cmd_translate_clipboard(),
            "translate-comments-preview" => self.cmd_translate_comments(ctx, false),
            "translate-comments-replace" => self.cmd_translate_comments(ctx, true),
            "clear-inline" => self.cmd_clear_inline(),
            "word-of-day" => self.cmd_word_of_day(),
            "open-panel" => {
                host::reveal_view(PANEL_ID)?;
                self.push_panel_state(false, None);
                Ok(None)
            }
            "open-settings" => {
                self.panel_tab = Some("settings".to_owned());
                host::reveal_view(PANEL_ID)?;
                self.push_panel_state(false, None);
                Ok(None)
            }
            "add-wordbook" => self.cmd_add_wordbook(ctx),
            "switch-engine" => self.cmd_switch_engine(),
            "switch-target-lang" => self.cmd_switch_target_lang(),
            "check-credentials" => self.cmd_check_credentials(),
            "clear-cache" => {
                store::clear_cache();
                host::notify(NotificationLevel::Info, "Translation", "翻译缓存已清空。");
                Ok(None)
            }
            _ => Err(Error::NotFound(format!("command {id}"))),
        }
    }

    fn handle_events(&mut self, events: &[Event], _ctx: &Invocation) {
        self.ensure_init();
        for ev in events {
            if matches!(ev, Event::Other { kind, .. } if kind == "settings-changed") {
                self.reload_config();
                self.push_panel_state(false, None);
            }
        }
    }
}

impl Views for TranslationPlugin {
    fn render(
        &mut self,
        view: &str,
        _viewport: Option<Viewport>,
        _ctx: &Invocation,
    ) -> Result<View, Error> {
        self.ensure_init();
        match view {
            PANEL_ID => Ok(View::new(Body::Html(PANEL_HTML.to_owned()))),
            _ => Err(Error::NotFound(format!("view {view}"))),
        }
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        self.ensure_init();
        match (view, event) {
            (DIALOG_ID, ViewEvent::Message(msg)) => self.handle_dialog_message(&msg, ctx),
            (PANEL_ID, ViewEvent::Message(msg)) => self.handle_panel_message(&msg),
            _ => {}
        }
        Ok(())
    }
}

register_plugin!(TranslationPlugin, views);

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;
    use openidea_plugin::HttpResponse;

    fn mock_google_ok(trans: &str, detected: &str) -> HttpResponse {
        HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: json!({
                "translation": trans,
                "sourceLanguage": detected,
                "sourceTransliteration": "həˈlō",
                "bilingualDictionary": [
                    { "pos": "interjection", "entry": [{ "word": "你好", "reverseTranslation": ["hello"] }] }
                ],
                "sourceExamples": [{ "text": "<b>Hello</b> world!" }],
                "alternativeTranslations": [{ "alternative": [{ "wordPostproc": "您好" }] }],
                "detectedLanguages": { "srclangs": [detected] }
            })
            .to_string()
            .into_bytes(),
        }
    }

    fn test_host() -> MockHost {
        let host = MockHost::install().with_capabilities(&[
            "events",
            "editor.read",
            "editor.write",
            "project.read",
            "storage",
            "clipboard",
            "net:translate-pa.googleapis.com",
        ]);
        host.set_project_root(Some("/p"));
        host
    }

    #[test]
    fn full_dialog_and_cache_and_star_flow() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let host = test_host();
        host.set_setting("engine", r#""google""#);
        host.open_editor("/p/Demo.java", "java", "String s = \"hello\";", &[(0, 12, 0, 17)]);
        let fetch_count = Arc::new(AtomicUsize::new(0));
        let fc = fetch_count.clone();
        host.on_fetch(move |_| {
            fc.fetch_add(1, Ordering::SeqCst);
            Ok(mock_google_ok("你好", "en"))
        });

        let mut plugin = TranslationPlugin::default();
        plugin.activate(&Context::default()).unwrap();
        assert!(host.status_items().contains_key(STATUS_ID));

        // Open dialog for selected word "hello"
        plugin.run_command("translate", &host.invocation(), None).unwrap();
        assert_eq!(host.revealed_views(), vec![DIALOG_ID.to_owned()]);
        assert_eq!(fetch_count.load(Ordering::SeqCst), 1);
        let msg = host
            .view_messages()
            .into_iter()
            .rev()
            .find(|(v, _)| v == DIALOG_ID)
            .map(|(_, m)| m)
            .unwrap();
        let state: Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(state["result"]["translation"], "你好");
        assert_eq!(state["result"]["dict"].as_array().unwrap().len(), 1);
        assert_eq!(state["result"]["examples"].as_array().unwrap().len(), 1);
        assert_eq!(state["isStarred"], false);
        assert_eq!(state["canReplace"], true);

        // Star then unstar via dialog message
        plugin.handle(DIALOG_ID, ViewEvent::Message(r#"{"op":"toggle-star"}"#.into()), &host.invocation()).unwrap();
        assert_eq!(store::get_wordbook().len(), 1);
        plugin.handle(DIALOG_ID, ViewEvent::Message(r#"{"op":"toggle-star"}"#.into()), &host.invocation()).unwrap();
        assert_eq!(store::get_wordbook().len(), 0);

        // Persist collapse & pin flags
        plugin.handle(DIALOG_ID, ViewEvent::Message(r#"{"op":"set-collapse-dict","collapsed":true}"#.into()), &host.invocation()).unwrap();
        plugin.handle(DIALOG_ID, ViewEvent::Message(r#"{"op":"set-pin","pin":true}"#.into()), &host.invocation()).unwrap();
        assert_eq!(host.storage().get(STORAGE_COLLAPSE_DICT).map(String::as_str), Some("true"));
        assert_eq!(host.storage().get(STORAGE_PIN).map(String::as_str), Some("true"));

        // Second translation of same text should hit cache (no extra fetch)
        plugin.run_command("translate", &host.invocation(), None).unwrap();
        assert_eq!(fetch_count.load(Ordering::SeqCst), 1);

        // Replace selection from dialog
        plugin.handle(DIALOG_ID, ViewEvent::Message(r#"{"op":"replace","text":"你好"}"#.into()), &host.invocation()).unwrap();
        assert_eq!(host.editor_text(), "String s = \"你好\";");
    }

    #[test]
    fn auto_flip_updates_displayed_target_lang() {
        let host = test_host();
        host.set_setting("engine", r#""google""#);
        host.set_setting("targetLang", r#""zh-CN""#);
        host.open_editor("/p/Demo.java", "java", "// 用户名称", &[(0, 3, 0, 7)]);
        host.on_fetch(|req| {
            assert!(req.url.contains("query.target_language=en"));
            Ok(mock_google_ok("user name", "zh-CN"))
        });

        let mut plugin = TranslationPlugin::default();
        plugin.activate(&Context::default()).unwrap();
        plugin.run_command("translate", &host.invocation(), None).unwrap();
        let (_, raw) = host.view_messages().into_iter().rev().find(|(v, _)| v == DIALOG_ID).unwrap();
        let state: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(state["tgt"], "en");
        assert_eq!(state["result"]["translation"], "user name");
    }

    #[test]
    fn inline_preview_comments_and_panel_wordbook_roundtrip() {
        let host = test_host();
        host.set_setting("engine", r#""google""#);
        host.open_editor("/p/a.rs", "rust", "// Fetch remote config\nfn main() {}\n", &[(0, 5, 0, 10)]);
        host.on_fetch(|_| Ok(mock_google_ok("获取远程配置", "en")));

        let mut plugin = TranslationPlugin::default();
        plugin.activate(&Context::default()).unwrap();

        // Render panel view
        let view = plugin.render(PANEL_ID, None, &host.invocation()).unwrap();
        assert!(matches!(view.body, Body::Html(_)));

        // Inline preview & comments preview
        plugin.run_command("translate-inline", &host.invocation(), None).unwrap();
        assert!(!host.styled_decorations().is_empty());
        plugin.run_command("translate-comments-preview", &host.invocation(), None).unwrap();
        assert!(host.styled_decorations().contains_key(&(DECORATION_SET_COMMENTS.to_owned(), "/p/a.rs".to_owned())));
        plugin.run_command("clear-inline", &host.invocation(), None).unwrap();
        assert!(host.styled_decorations().is_empty());

        // Comments batch replace preserves `// ` prefix
        plugin.run_command("translate-comments-replace", &host.invocation(), None).unwrap();
        assert_eq!(host.editor_text(), "// 获取远程配置\nfn main() {}\n");

        // Wordbook import/export deduplication
        let sample = r#"[{"id":"idempotent|zh-CN","original":"idempotent","translation":"幂等的","target_lang":"zh-CN"}]"#;
        plugin.handle(PANEL_ID, ViewEvent::Message(json!({"op":"wb-import-json","json":sample}).to_string()), &host.invocation()).unwrap();
        assert_eq!(store::get_wordbook().len(), 1);
        plugin.handle(PANEL_ID, ViewEvent::Message(json!({"op":"wb-import-json","json":sample}).to_string()), &host.invocation()).unwrap();
        assert_eq!(store::get_wordbook().len(), 1);
        plugin.handle(PANEL_ID, ViewEvent::Message(r#"{"op":"wb-export-json"}"#.into()), &host.invocation()).unwrap();
        assert!(host.clipboard().unwrap().contains("idempotent"));

        // Word of the day
        plugin.run_command("word-of-day", &host.invocation(), None).unwrap();
        assert!(!host.notifications_with_actions().is_empty() || !host.notifications().is_empty());
    }

    #[test]
    fn mixed_multiline_auto_translates_each_line_to_opposite_lang() {
        let host = test_host();
        host.set_setting("engine", r#""google""#);
        host.set_setting("targetLang", r#""auto""#);
        host.open_editor("/p/mix.txt", "plaintext", "hello world\n\n你好世界", &[(0, 0, 2, 4)]);
        host.on_fetch(|req| {
            if req.url.contains("query.target_language=zh-CN") {
                Ok(mock_google_ok("你好，世界", "en"))
            } else {
                Ok(mock_google_ok("Hello world", "zh-CN"))
            }
        });

        let mut plugin = TranslationPlugin::default();
        plugin.activate(&Context::default()).unwrap();
        plugin.run_command("translate", &host.invocation(), None).unwrap();
        let (_, raw) = host.view_messages().into_iter().rev().find(|(v, _)| v == DIALOG_ID).unwrap();
        let state: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(state["tgt"], "auto");
        assert_eq!(state["result"]["translation"], "你好，世界\n\nHello world");
    }

    #[test]
    fn error_state_surfaces_cleanly_in_dialog() {
        let host = test_host();
        host.set_setting("engine", r#""google""#);
        host.open_editor("/p/a.rs", "rust", "hello", &[(0, 0, 0, 5)]);
        host.on_fetch(|_| Err(Error::Failed("network down".into())));

        let mut plugin = TranslationPlugin::default();
        plugin.activate(&Context::default()).unwrap();
        plugin.run_command("translate", &host.invocation(), None).unwrap();
        let (_, raw) = host.view_messages().into_iter().rev().find(|(v, _)| v == DIALOG_ID).unwrap();
        let state: Value = serde_json::from_str(&raw).unwrap();
        assert!(state["error"].as_str().unwrap().contains("network down"));
        assert!(state["result"].is_null());
    }

    fn header_value<'a>(req: &'a openidea_plugin::HttpRequest, name: &str) -> Option<&'a str> {
        req.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn localized_chinese_settings_and_legacy_codes_both_parse() {
        let host = test_host();
        host.set_setting("engine", r#""百度翻译""#);
        host.set_setting("sourceLang", r#""自动检测""#);
        host.set_setting("targetLang", r#""自动（中↔英）""#);
        host.set_setting("selectionMode", r#""仅当前子词""#);
        let cfg = PluginConfig::load();
        assert_eq!(cfg.engine, EngineKind::Baidu);
        assert_eq!(cfg.source_lang, "auto");
        assert_eq!(cfg.target_lang, "auto");
        assert_eq!(cfg.selection_mode, "exclusive");

        // Legacy English codes continue to work.
        host.set_setting("engine", r#""deepl""#);
        host.set_setting("sourceLang", r#""en""#);
        host.set_setting("targetLang", r#""zh-CN""#);
        host.set_setting("selectionMode", r#""inclusive""#);
        let cfg2 = PluginConfig::load();
        assert_eq!(cfg2.engine, EngineKind::Deepl);
        assert_eq!(cfg2.source_lang, "en");
        assert_eq!(cfg2.target_lang, "zh-CN");
        assert_eq!(cfg2.selection_mode, "inclusive");
    }

    #[test]
    fn google_always_uses_hardcoded_official_origin() {
        let host = test_host();
        host.set_setting("engine", r#""google""#);
        host.set_setting("googleBaseUrl", r#""https://evil.example""#);
        host.on_fetch(|_| Ok(mock_google_ok("你好", "en")));

        let mut plugin = TranslationPlugin::default();
        plugin.activate(&Context::default()).unwrap();
        plugin.run_translate("hello", None, None, Some("zh-CN")).unwrap();
        let reqs = host.requests();
        assert_eq!(reqs.len(), 1);
        assert!(reqs[0].url.starts_with("https://translate-pa.googleapis.com/v1/translate"));
    }

    #[test]
    fn azure_and_deepl_use_hardcoded_official_origins_and_headers() {
        let host = MockHost::install().with_capabilities(&[
            "events",
            "editor.read",
            "editor.write",
            "project.read",
            "storage",
            "clipboard",
            "secrets",
            "net:api.cognitive.microsofttranslator.com",
            "net:api-free.deepl.com",
            "net:api.deepl.com",
        ]);
        host.set_secret("azure-translator-key", "az-secret");
        host.set_secret("deepl-api-key", "dl-secret");
        host.set_setting("azureRegion", r#""eastasia\r\nEvil: 1""#);
        host.on_fetch(|req| {
            if req.url.contains("microsofttranslator.com") {
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: json!([{ "translations": [{ "text": "你好" }], "detectedLanguage": { "language": "en" } }])
                        .to_string()
                        .into_bytes(),
                })
            } else {
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: json!({ "translations": [{ "text": "你好", "detected_source_language": "EN" }] })
                        .to_string()
                        .into_bytes(),
                })
            }
        });

        let mut plugin = TranslationPlugin::default();
        plugin.activate(&Context::default()).unwrap();
        plugin.run_translate("hello", Some(EngineKind::Azure), None, Some("zh-CN")).unwrap();
        plugin.run_translate("hello", Some(EngineKind::Deepl), None, Some("zh-CN")).unwrap();

        let reqs = host.requests();
        assert_eq!(reqs.len(), 4); // Azure translate + lookup + examples, plus DeepL translate
        for az_req in &reqs[..3] {
            assert!(az_req.url.starts_with("https://api.cognitive.microsofttranslator.com/"));
            assert_eq!(header_value(az_req, "Ocp-Apim-Subscription-Key"), Some("az-secret"));
            // Azure region header sanitized to alphanumeric and '-' only.
            assert_eq!(header_value(az_req, "Ocp-Apim-Subscription-Region"), Some("eastasiaEvil1"));
        }
        assert!(reqs[3].url.starts_with("https://api-free.deepl.com/v2/translate"));
        assert_eq!(header_value(&reqs[3], "Authorization"), Some("DeepL-Auth-Key dl-secret"));
    }

    #[test]
    fn panel_saves_private_app_creds_and_switches_engine() {
        let host = test_host();
        let mut plugin = TranslationPlugin::default();
        plugin.activate(&Context::default()).unwrap();
        plugin
            .handle(
                PANEL_ID,
                ViewEvent::Message(
                    json!({ "op": "panel-save-creds", "provider": "baidu", "appId": "123", "appKey": "abc" })
                        .to_string(),
                ),
                &host.invocation(),
            )
            .unwrap();
        assert!(engines::has_private_creds("baidu.json"));
        assert_eq!(plugin.config.engine, EngineKind::Baidu);

        // Dialog inline key modal saves Azure/DeepL secret directly to host keychain.
        drop(host);
        let sec_host = MockHost::install().with_capabilities(&[
            "events", "editor.read", "editor.write", "project.read", "storage", "clipboard", "secrets",
        ]);
        sec_host.declare_secret("deepl-api-key");
        plugin
            .handle(
                DIALOG_ID,
                ViewEvent::Message(
                    json!({ "op": "save-secret-engine", "provider": "deepl", "key": "dl-key-123", "deeplPlan": "pro" })
                        .to_string(),
                ),
                &sec_host.invocation(),
            )
            .unwrap();
        assert_eq!(plugin.config.engine, EngineKind::Deepl);
        assert_eq!(plugin.config.deepl_plan, "pro");
        assert!(host::secret_is_set("deepl-api-key"));
    }

    #[test]
    fn connectivity_test_reports_success_and_does_not_clobber_saved_creds() {
        let host = test_host();
        host.on_fetch(|_| Ok(mock_google_ok("你好", "en")));
        let mut plugin = TranslationPlugin::default();
        plugin.activate(&Context::default()).unwrap();

        plugin
            .handle(
                DIALOG_ID,
                ViewEvent::Message(json!({ "op": "test-engine", "provider": "google" }).to_string()),
                &host.invocation(),
            )
            .unwrap();
        let (_, raw) = host
            .view_messages()
            .into_iter()
            .rev()
            .find(|(v, m)| v == DIALOG_ID && m.contains("\"test-result\""))
            .unwrap();
        let msg: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(msg["ok"], true);
        assert!(msg["message"].as_str().unwrap().contains("你好"));
        assert!(msg["message"].as_str().unwrap().contains("ms"));

        // Panel connectivity test with incomplete override creds fails cleanly.
        plugin
            .handle(
                PANEL_ID,
                ViewEvent::Message(
                    json!({ "op": "panel-test-engine", "provider": "baidu", "appId": "only-id", "appKey": "" })
                        .to_string(),
                ),
                &host.invocation(),
            )
            .unwrap();
        let (_, praw) = host
            .view_messages()
            .into_iter()
            .rev()
            .find(|(v, m)| v == PANEL_ID && m.contains("\"panel-test-result\""))
            .unwrap();
        let pmsg: Value = serde_json::from_str(&praw).unwrap();
        assert_eq!(pmsg["ok"], false);
        assert!(pmsg["message"].as_str().unwrap().contains("不能为空"));
    }
}
