# Translation for OpenIDEA

Multi-engine translation plugin for **OpenIDEA (Plugin API 1.18)**, built as a sandboxed Rust WebAssembly component.

## Features

- **8 Translation Engines**:
  - **Baidu Translate** (`fanyi-api.baidu.com`, MD5 signed, single & multi-line batch)
  - **Youdao Translate v3** (`openapi.youdao.com`, SHA-256 signed, UK/US phonetics, dictionary & web explains, domain selector)
  - **Aliyun Machine Translation** (`mt.aliyuncs.com`, ACS3-HMAC-SHA256 signed)
  - **Microsoft Bing / Edge** (keyless, automatic fallback to `edge.microsoft.com/translate/translatetext`)
  - **Google Translate** (keyless, phonetics, bilingual dictionary, spell correction, examples, alternative translations)
  - **Microsoft Azure Translator v3.0** (header key `{{secret:azure-translator-key}}`, optional region)
  - **DeepL API** (Free / Pro, header key `{{secret:deepl-api-key}}`, batch support)
  - **OpenAI-compatible Chat Completions** (presets for OpenAI, DeepSeek, Qwen, Zhipu GLM, SiliconFlow, Gemini, Kimi, Doubao, Ollama, Azure OpenAI, and custom endpoint)
- **36 Languages + Auto-detect** with smart Chinese/English auto-flip
- **Smart Word Selection & Identifier Splitting**: `camelCase`, `PascalCase`, `snake_case`, `kebab-case`, `HTTPResponseCode`, UTF-16 safe caret word picking
- **Main Toolbar Button & Split-Pane Dialog (`Ctrl+Shift+Y`)**:
  - 50/50 source/target layout, 500ms debounced auto-translate, swap languages, auto-target indicator, error retry/engine-switch card, history popover, star/unstar favorite, click-to-lookup dictionary entries, highlighted bilingual examples, copy balloon, naming-case replace selector
  - Auto-closes on focus loss unless pinned (`Alt+P`)
  - Shortcuts: `Alt+S`, `Alt+T`, `Alt+Shift+S`, `Alt+P`, `Ctrl+F`, `Ctrl+H`, `Ctrl+Shift+Backspace`, `Ctrl+Shift+C`, `Ctrl+Up/Down`, `Escape`
- **Replace with Translation (`Ctrl+Shift+X`)**: atomic undoable edit with `camelCase`, `PascalCase`, `snake_case`, `SCREAMING_SNAKE_CASE`, `kebab-case`, or raw text
- **Quick Inline / Bubble Preview (`Ctrl+Shift+U`)**: non-focus-stealing end-of-line label, Markdown hover card, and optional top-right bubble overlay
- **Comment Translation**: inline comment translation previews and structure-preserving batch comment replacement (`//`, `///`, `//!`, `#`, `--`, `/* */`, `/** */`, `<!-- -->`)
- **Side Tool Window**: Translate / History / Word Book tabs (search, sort, notes, flashcard review, Markdown export, JSON import/export with deduplication)
- **Word of the Day**: draws from your word book or a built-in list of developer vocabulary

## Capabilities & Why Each Is Required

| Capability | Kind | Purpose |
| --- | --- | --- |
| `events` | required | Listen to `settings-changed` events to reload preferences live. |
| `editor.read` | required | Read the focused editor's selected text, word at caret, or comments for translation. |
| `editor.write` | required | Apply undoable edits for **Replace with Translation** and **Batch Replace Comments**. |
| `project.read` | required | Render end-of-line inline translation decorations (`set_styled_decorations`). |
| `storage` | required | Store preferences, translation cache, history, and word book entries locally. |
| `clipboard` | required | Copy translated text and export word book Markdown/JSON. |
| `clipboard.read` | optional | Support the **Translate Clipboard** command when invoked by the user. |
| `secrets` | optional | Pass `azure-translator-key`, `deepl-api-key`, and `openai-api-key` via `{{secret:...}}` headers without exposing plaintext to plugin code. |
| `net:fanyi-api.baidu.com` | required | Baidu Translate API requests (default engine). |
| `net:www.bing.com` | required | Bing Translator web endpoint (`ttranslatev3`, `tlookupv3`, `texamplev3`, `tspellcheckv3`). |
| `net:edge.microsoft.com` | required | Microsoft Edge batch translation endpoint (comments batch & Bing fallback). |
| `net:translate-pa.googleapis.com` | required | Google Translate endpoint (translation, dictionary, examples, spell correction). |
| `net:openapi.youdao.com` | optional | Youdao Translate v3 API. |
| `net:mt.aliyuncs.com` | optional | Aliyun Machine Translation API. |
| `net:api.cognitive.microsofttranslator.com` | optional | Microsoft Azure Translator v3.0 API. |
| `net:api-free.deepl.com`, `net:api.deepl.com` | optional | DeepL Free and Pro APIs. |
| `net:api.openai.com`, `net:api.deepseek.com`, `net:dashscope.aliyuncs.com`, `net:open.bigmodel.cn`, `net:api.siliconflow.cn`, `net:generativelanguage.googleapis.com`, `net:api.moonshot.cn`, `net:ark.cn-beijing.volces.com`, `net:localhost` | optional | Preset OpenAI-compatible AI translation providers and local Ollama. |
| `net:setting:openaiEndpoint` | optional | User-configured custom OpenAI-compatible endpoint (approved in Settings). |
| `net:ask` | optional | Prompt the user once when connecting to a custom Google server URL or unlisted HTTPS endpoint. |

## Signed API Credentials (Baidu / Youdao / Aliyun)

Engines that compute MD5/SHA-256/HMAC-SHA256 signatures over the secret read an owner-only JSON file inside the plugin's private data directory (`%APPDATA%\ai.l0ng.openidea\plugins\.data\yclothes.translation\files\` on Windows):

- `baidu.json`, `youdao.json`, or `ali.json`:

```json
{
  "app_id": "YOUR_APP_ID",
  "app_key": "YOUR_APP_KEY"
}
```

## Build & Check

```sh
cargo test --lib
cargo build --release --target wasm32-wasip2
cp target/wasm32-wasip2/release/translation_openidea.wasm dist/plugin.wasm
openidea-plugin check .
```

## License

[MIT License](LICENSE) © 2026 yClothes
