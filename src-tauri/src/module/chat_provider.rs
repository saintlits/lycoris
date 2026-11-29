use std::time::Duration;

use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::AppHandle;

use super::{claude_code, sqlite::Sqlite};

const SETTING: &str = "settingChatProviders";
const OPENAI_BASE_URL: &str = "https://api.openai.com/v1/";
const CLAUDE_BASE_URL: &str = "https://api.anthropic.com/v1/";
const CLAUDE_VERSION: &str = "2023-06-01";
/// エージェントが全体設定ではなく OpenAI を明示的に使う場合のプロバイダー ID
pub const OPENAI_PROVIDER_ID: &str = "openai";

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ProviderKind {
    #[default]
    OpenAiCompatible,
    Claude,
    ClaudeCode,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Thinking {
    #[default]
    Default,
    Off,
    Low,
    Medium,
    High,
    Max,
}

impl Thinking {
    fn template_kwargs(self) -> Option<Value> {
        let effort = match self {
            Self::Default => return None,
            Self::Off => return Some(json!({ "enable_thinking": false })),
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Max => "max",
        };
        Some(json!({ "enable_thinking": true, "reasoning_effort": effort }))
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSettings {
    active_id: Option<String>,
    providers: Vec<CustomProvider>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CustomProvider {
    id: String,
    name: String,
    #[serde(default)]
    kind: ProviderKind,
    #[serde(default)]
    thinking: Thinking,
    base_url: String,
    api_key: String,
    model: String,
}

enum ChatEndpoint {
    Http(Url),
    ClaudeCode,
}

pub struct ChatProvider {
    endpoint: ChatEndpoint,
    api_key: String,
    model: Option<String>,
    kind: ProviderKind,
    thinking: Thinking,
    custom: bool,
}

impl ChatProvider {
    pub fn load(sqlite: &Sqlite, openai_key: String) -> Result<Self, String> {
        Self::load_for(sqlite, openai_key, "", "")
    }

    /// `provider_id` が空なら全体設定のプロバイダー、`OPENAI_PROVIDER_ID` なら OpenAI、
    /// それ以外はそのカスタムプロバイダーを使う。`model` が空でなければモデルを上書きする。
    pub fn load_for(
        sqlite: &Sqlite,
        openai_key: String,
        provider_id: &str,
        model: &str,
    ) -> Result<Self, String> {
        let settings = sqlite.read_setting(SETTING).map_err(|e| e.to_string())?;
        let settings: ProviderSettings =
            serde_json::from_str(&settings).map_err(|e| e.to_string())?;
        let model = Some(model.trim()).filter(|m| !m.is_empty());
        let target = match provider_id.trim() {
            "" => settings.active_id.clone(),
            OPENAI_PROVIDER_ID => None,
            id => Some(id.to_string()),
        };
        if let Some(target) = target {
            let custom = settings
                .providers
                .into_iter()
                .find(|p| p.id == target)
                .ok_or("利用するプロバイダーを選び直してください。")?;
            return Ok(Self {
                endpoint: provider_endpoint(custom.kind, &custom.base_url)?,
                api_key: custom.api_key,
                model: Some(model.map(str::to_string).unwrap_or(custom.model)),
                kind: custom.kind,
                thinking: custom.thinking,
                custom: true,
            });
        }

        Ok(Self {
            endpoint: ChatEndpoint::Http(
                Url::parse(OPENAI_BASE_URL).expect("valid OpenAI base URL"),
            ),
            api_key: openai_key,
            model: model.map(str::to_string),
            kind: ProviderKind::OpenAiCompatible,
            thinking: Thinking::Default,
            custom: false,
        })
    }

    pub fn is_custom(&self) -> bool {
        self.custom
    }

    pub fn model<'a>(&'a self, openai_model: &'a str) -> &'a str {
        self.model.as_deref().unwrap_or(openai_model)
    }

    pub fn system_role(&self) -> &str {
        if self.is_custom() {
            "system"
        } else {
            "developer"
        }
    }

    pub async fn complete_text(
        &self,
        mut body: Value,
    ) -> Result<String, Box<dyn std::error::Error>> {
        let ChatEndpoint::Http(base_url) = &self.endpoint else {
            return Ok(claude_code::complete_text(claude_body(&body)?).await?);
        };
        let client = if self.is_custom() {
            custom_client(Duration::from_secs(300))?
        } else {
            Client::new()
        };
        let request = if self.kind == ProviderKind::Claude {
            claude_auth(client.post(base_url.join("messages")?), &self.api_key)
                .json(&with_prompt_cache(claude_body(&body)?))
        } else {
            if let Some(kwargs) = self.thinking.template_kwargs() {
                body["chat_template_kwargs"] = kwargs;
            }
            with_api_key(
                client.post(base_url.join("chat/completions")?),
                &self.api_key,
            )
            .json(&body)
        };
        let response = request.send().await?;
        let status = response.status();
        let response: Value = response.json().await?;
        if !status.is_success() {
            let detail = response["error"]["message"]
                .as_str()
                .unwrap_or("API request failed");
            return Err(format!("HTTP {}: {detail}", status.as_u16()).into());
        }
        let text = if self.kind == ProviderKind::Claude {
            response["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|block| block["type"] == "text")
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            response["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        if text.trim().is_empty() {
            return Err("モデルからテキストの応答がありませんでした。".into());
        }
        Ok(text)
    }
}

fn claude_body(body: &Value) -> Result<Value, &'static str> {
    let mut system = Vec::new();
    let mut messages = Vec::new();
    for message in body["messages"].as_array().ok_or("Missing messages")? {
        let role = message["role"].as_str().ok_or("Missing message role")?;
        let content = &message["content"];
        if matches!(role, "system" | "developer") {
            system.push(content.as_str().ok_or("Expected a text system prompt")?);
            continue;
        }
        let content = if let Some(blocks) = content.as_array() {
            let mut converted = Vec::with_capacity(blocks.len());
            for block in blocks {
                match block["type"].as_str() {
                    Some("text") => converted.push(block.clone()),
                    Some("image_url") => {
                        let data = block["image_url"]["url"]
                            .as_str()
                            .and_then(|url| url.strip_prefix("data:image/png;base64,"))
                            .ok_or("Expected a PNG data URL")?;
                        converted.push(json!({
                            "type": "image",
                            "source": { "type": "base64", "media_type": "image/png", "data": data }
                        }));
                    }
                    _ => return Err("Unsupported Claude message content"),
                }
            }
            Value::Array(converted)
        } else {
            content.clone()
        };
        messages.push(json!({ "role": role, "content": content }));
    }

    let mut request = json!({ "model": body["model"], "max_tokens": 8192, "messages": messages });
    if !system.is_empty() {
        request["system"] = json!(system.join("\n\n"));
    }
    if let Some(schema) = body.pointer("/response_format/json_schema/schema") {
        request["output_config"] = json!({ "format": { "type": "json_schema", "schema": schema } });
    }
    Ok(request)
}

/// システムプロンプトに cache_control を付け、同じ前置きの繰り返し送信をキャッシュ読み取りにする。
/// 最小キャッシュ長に満たない場合は API 側で無視されるだけなので常に付けてよい。
fn with_prompt_cache(mut request: Value) -> Value {
    if let Some(system) = request["system"].as_str().map(str::to_string) {
        request["system"] = json!([{
            "type": "text",
            "text": system,
            "cache_control": { "type": "ephemeral" }
        }]);
    }
    request
}

fn claude_auth(request: RequestBuilder, api_key: &str) -> RequestBuilder {
    request
        .header("x-api-key", api_key)
        .header("anthropic-version", CLAUDE_VERSION)
}

fn provider_endpoint(kind: ProviderKind, value: &str) -> Result<ChatEndpoint, String> {
    match kind {
        ProviderKind::Claude => Ok(ChatEndpoint::Http(
            Url::parse(CLAUDE_BASE_URL).expect("valid Claude base URL"),
        )),
        ProviderKind::OpenAiCompatible => parse_base_url(value).map(ChatEndpoint::Http),
        ProviderKind::ClaudeCode => Ok(ChatEndpoint::ClaudeCode),
    }
}

fn with_api_key(request: RequestBuilder, api_key: &str) -> RequestBuilder {
    if api_key.is_empty() {
        request
    } else {
        request.bearer_auth(api_key)
    }
}

fn custom_client(timeout: Duration) -> Result<Client, reqwest::Error> {
    Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
}

fn parse_base_url(value: &str) -> Result<Url, String> {
    let mut url = Url::parse(value.trim()).map_err(|_| "有効な Base URL を入力してください。")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(
            "Base URL には認証情報やクエリを含まない HTTP(S) URL を指定してください。".into(),
        );
    }
    let path = url.path().trim_end_matches('/');
    let path = if path.is_empty() {
        "/v1/".into()
    } else {
        format!("{path}/")
    };
    url.set_path(&path);
    Ok(url)
}

#[tauri::command]
pub fn save_chat_providers_command(
    app_handle: AppHandle,
    settings: ProviderSettings,
) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    for provider in &settings.providers {
        if provider.id.is_empty()
            || !ids.insert(&provider.id)
            || provider.name.trim().is_empty()
            || provider.model.trim().is_empty()
        {
            return Err("プロバイダー名とモデル ID を入力してください。".into());
        }
        provider_endpoint(provider.kind, &provider.base_url)?;
        if provider.kind == ProviderKind::Claude && provider.api_key.trim().is_empty() {
            return Err("Claude の API キーを入力してください。".into());
        }
        if provider.kind == ProviderKind::ClaudeCode && !provider.api_key.is_empty() {
            return Err(
                "Claude Code のサブスクリプション認証には API キーを指定できません。".into(),
            );
        }
    }
    if settings
        .active_id
        .as_ref()
        .is_some_and(|id| !ids.contains(id))
    {
        return Err("利用するプロバイダーを選び直してください。".into());
    }
    let json = serde_json::to_string(&settings).map_err(|e| e.to_string())?;
    Sqlite::new(app_handle)
        .write_setting(SETTING, &json)
        .map_err(|e| e.to_string())
}

#[derive(Deserialize)]
struct ModelList {
    data: Vec<Model>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
}

#[tauri::command]
pub async fn list_custom_models_command(
    base_url: String,
    api_key: String,
    kind: Option<ProviderKind>,
) -> Result<Vec<String>, String> {
    let kind = kind.unwrap_or_default();
    let ChatEndpoint::Http(base_url) = provider_endpoint(kind, &base_url)? else {
        return Err("Claude Code で利用するモデル名またはモデル ID を入力してください。".into());
    };
    let url = base_url.join("models").map_err(|e| e.to_string())?;
    let client = custom_client(Duration::from_secs(12)).map_err(|e| e.to_string())?;
    let request = if kind == ProviderKind::Claude {
        claude_auth(client.get(url), api_key.trim()).query(&[("limit", 1000)])
    } else {
        with_api_key(client.get(url), api_key.trim())
    };
    let response = request
        .send()
        .await
        .map_err(|e| format!("モデル一覧に接続できませんでした。{e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "モデル一覧を取得できませんでした（HTTP {}）。",
            response.status().as_u16()
        ));
    }
    let mut ids: Vec<_> = response
        .json::<ModelList>()
        .await
        .map_err(|_| "モデル一覧の応答形式が正しくありません。")?
        .data
        .into_iter()
        .map(|model| model.id)
        .filter(|id| !id.trim().is_empty())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_converts_system_image_and_structured_output() {
        let schema = json!({"type": "object", "properties": {}, "additionalProperties": false});
        let request = claude_body(&json!({
            "model": "claude-test",
            "messages": [
                {"role": "system", "content": "instructions"},
                {"role": "user", "content": [
                    {"type": "text", "text": "question"},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AA=="}}
                ]}
            ],
            "response_format": {"type": "json_schema", "json_schema": {"schema": schema}}
        }))
        .unwrap();
        assert_eq!(request["system"], "instructions");
        assert_eq!(request["messages"].as_array().unwrap().len(), 1);
        assert_eq!(request["messages"][0]["content"][0]["text"], "question");
        assert_eq!(
            request["messages"][0]["content"][1]["source"],
            json!({
                "type": "base64", "media_type": "image/png", "data": "AA=="
            })
        );
        assert_eq!(request["output_config"]["format"]["schema"], schema);
    }

    #[test]
    fn prompt_cache_marks_system_block() {
        let request = with_prompt_cache(json!({ "system": "instructions", "messages": [] }));
        assert_eq!(request["system"][0]["text"], "instructions");
        assert_eq!(request["system"][0]["cache_control"]["type"], "ephemeral");
        let request = with_prompt_cache(json!({ "messages": [] }));
        assert!(request.get("system").is_none());
    }

    #[test]
    fn thinking_preserves_defaults_and_distinguishes_off_from_max() {
        assert!(Thinking::Default.template_kwargs().is_none());
        assert_eq!(
            Thinking::Off.template_kwargs().unwrap(),
            json!({ "enable_thinking": false })
        );
        assert_eq!(
            Thinking::Max.template_kwargs().unwrap(),
            json!({
                "enable_thinking": true, "reasoning_effort": "max"
            })
        );
    }
}
