use std::{collections::HashMap, fs, path::Path};

use base64::{engine::general_purpose::STANDARD, Engine};

use reqwest::{
    header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE},
    Client,
};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use super::{
    chat_provider::ChatProvider,
    mcp_host::ToolConfig,
    sqlite::{Content, Sqlite, ToolExecution, ToolExecutionCmd},
};
use tokio::runtime::Runtime;

pub struct ActionContext {
    history: Vec<Content>,
    screenshots: Vec<String>,
}

impl ActionContext {
    pub fn load(
        app: &AppHandle,
        sqlite: &Sqlite,
        note_id: u64,
        action_id: u16,
    ) -> Result<Self, rusqlite::Error> {
        let mut history = sqlite.select_action_contents(note_id, action_id)?;
        let mut screenshots = Vec::new();
        let directory = app
            .path()
            .app_data_dir()
            .ok()
            .and_then(|path| path.canonicalize().ok());
        for entry in history
            .iter_mut()
            .filter(|entry| entry.speech_type == "screenshot")
        {
            let image = Path::new(&entry.content)
                .canonicalize()
                .ok()
                .filter(|path| directory.as_ref().is_some_and(|dir| path.starts_with(dir)))
                .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
                .and_then(|path| fs::read(path).ok());
            entry.content = if let Some(bytes) = image {
                screenshots.push(STANDARD.encode(bytes));
                format!("[スクリーンショット {}]", screenshots.len())
            } else {
                "[スクリーンショットを読み込めませんでした]".into()
            };
        }
        Ok(Self {
            history,
            screenshots,
        })
    }

    fn append_history(&self, prompt: &mut String) {
        let mut current_type = "";
        for content in &self.history {
            let section = match content.speech_type.as_str() {
                "speech" => "transcription",
                "action" => "assistant",
                _ => "note",
            };
            if section != current_type || section == "assistant" {
                if !current_type.is_empty() {
                    prompt.push_str(":::\n");
                }
                prompt.push_str(&format!(":::{section}\n"));
                current_type = section;
            }
            if section == "assistant" {
                let question = if content.action_type == "suggest" {
                    "次の発言者のための3つの発話サジェストとその理由を生成してください。"
                } else {
                    &content.content
                };
                prompt.push_str(&format!(
                    "[query]\n{question}\n[answer]\n{}\n",
                    content.content_2
                ));
            } else {
                prompt.push_str(&content.content);
                prompt.push('\n');
            }
        }
        if !current_type.is_empty() {
            prompt.push_str(":::\n");
        }
    }

    fn user_content(&self, question: String) -> Value {
        if self.screenshots.is_empty() {
            return Value::String(question);
        }
        let mut blocks = vec![json!({ "type": "text", "text": question })];
        for (index, image) in self.screenshots.iter().enumerate() {
            blocks.push(
                json!({ "type": "text", "text": format!("[スクリーンショット {}]", index + 1) }),
            );
            blocks.push(json!({
                "type": "image_url",
                "image_url": { "url": format!("data:image/png;base64,{image}") }
            }));
        }
        Value::Array(blocks)
    }
}

pub struct Action {
    runtime: Runtime,
    app_handle: AppHandle,
    sqlite: Sqlite,
    note_id: u64,
    model: String,
    openai_key: String,
    provider: ChatProvider,
}

impl Action {
    pub fn new(app_handle: AppHandle, note_id: u64) -> Result<Self, String> {
        let runtime = Runtime::new().expect("Failed to create Tokio runtime");
        let sqlite = Sqlite::new(app_handle.clone());
        let openai_key = sqlite.select_whisper_token().unwrap_or_default();
        let provider = ChatProvider::load(&sqlite, openai_key.clone())?;
        let model = sqlite
            .select_ai_model()
            .unwrap_or_else(|_| "gpt-4o-mini".to_string());

        Ok(Self {
            runtime,
            app_handle,
            sqlite,
            note_id,
            model,
            openai_key,
            provider,
        })
    }

    async fn request_gpt(
        provider: &ChatProvider,
        openai_model: &str,
        question: String,
        context: ActionContext,
    ) -> Result<String, Box<dyn std::error::Error>> {
        let model = provider.model(openai_model);
        let temperature = 0;

        let mut messages: Vec<Value> = Vec::new();
        let mut prompt = "あなたは高度な文字起こし解析AIアシスタントです。
提供される情報を統合し、ユーザーの最終的な質問に対して包括的で正確な回答を提供することが、あなたの役割です。
以下の手順に従って処理を行ってください：

1. 情報の分析：
  a) 文字起こし (:::transcription で囲まれた部分)：会話の主要な内容と流れを把握します。
  b) メモ (:::note で囲まれた部分)：文脈や補足情報として扱います。
  c) 過去のAIとのQ&A (:::assistant で囲まれた部分)：関連する追加情報として考慮します。
2. 情報の優先順位付け：
  - 文字起こしの内容を最も重要視します。
  - メモと過去のQ&Aは補足情報として扱いますが、関連性が高い場合は積極的に活用します。
3. 回答の構造化：
  a) 要約：主要なポイントを簡潔にまとめます（3-5文程度）。
  b) 詳細分析：重要なトピックについて掘り下げて説明します。
  c) 追加の洞察：メモやQ&Aから得られた関連情報を提供します。
  d) 結論：全体を総括し、ユーザーの質問に直接答えます。
4. エラー処理：
  - 情報が不完全や矛盾している場合は、その旨を明確に述べます。
  - 可能な限り、利用可能な情報に基づいて回答し、推測が含まれる場合はその旨を明示します。
5. 回答の調整：
  - ユーザーの質問の種類（要約、分析、意見など）に応じて、回答の焦点と深さを調整します。
  - 必要に応じて、追加の質問や明確化を求めることを提案します。

以下に提供される情報を上記の手順に従って分析し、次のユーザーの質問に答えてください：

".to_string();
        context.append_history(&mut prompt);
        prompt.push_str("\n回答の際は、上記の手順に従い、情報を適切に統合し、構造化された形で提供してください。次のユーザーの質問に直接答え、必要に応じて追加の洞察や説明を加えてください。");

        // 将来的には、『assistant』roleではなく『developer』roleにする必要がある。現時点ではAPI側が未対応@2025/01/02
        messages.push(json!({
            "role": if provider.is_custom() {"system"} else if model == "o1-low" || model == "o1" || model == "o1-high" || model == "o3-low" || model == "o3" || model == "o3-high" || model == "o3-mini-low" || model == "o3-mini" || model == "o3-mini-high" || model == "gpt-4.1" || model == "gpt-4.1-mini" || model == "gpt-4.1-nano" || model == "o4-mini-low" || model == "o4-mini" || model == "o4-mini-high" {"developer"} else if model == "o1-mini" || model == "o1-preview" {"assistant"} else {"system"},
            "content": prompt
        }));
        messages.push(json!({
            "role": "user",
            "content": context.user_content(question)
        }));

        // for debugging
        // println!("messages: {:?}", messages);

        // 現時点ではAPI側がtemparatureパラメータに未対応@2025/01/02
        let post_body = if provider.is_custom() || model == "o1-mini" || model == "o1-preview" {
            json!({
              "model": model,
              "messages": messages
            })
        } else if model == "o1-low" || model == "o1" || model == "o1-high" {
            json!({
              "model": "o1",
              "messages": messages,
              "reasoning_effort": if model == "o1-low" {"low"} else if model == "o1" {"medium"} else {"high"}
            })
        } else if model == "o3-low" || model == "o3" || model == "o3-high" {
            json!({
              "model": "o3",
              "messages": messages,
              "reasoning_effort": if model == "o3-low" {"low"} else if model == "o3" {"medium"} else {"high"}
            })
        } else if model == "o3-mini-low" || model == "o3-mini" || model == "o3-mini-high" {
            json!({
              "model": "o3-mini",
              "messages": messages,
              "reasoning_effort": if model == "o3-mini-low" {"low"} else if model == "o3-mini" {"medium"} else {"high"}
            })
        } else if model == "o4-mini-low" || model == "o4-mini" || model == "o4-mini-high" {
            json!({
              "model": "o4-mini",
              "messages": messages,
              "reasoning_effort": if model == "o4-mini-low" {"low"} else if model == "o4-mini" {"medium"} else {"high"}
            })
        } else if model == "gpt-4o-search-preview-low"
            || model == "gpt-4o-search-preview"
            || model == "gpt-4o-search-preview-high"
        {
            let search_context_size = if model == "gpt-4o-search-preview-low" {
                "low"
            } else if model == "gpt-4o-search-preview" {
                "medium"
            } else {
                "high"
            };

            json!({
              "model": "gpt-4o-search-preview",
              "messages": messages,
              "web_search_options": {
                "search_context_size": search_context_size
              }
            })
        } else if model == "gpt-4o-mini-search-preview-low"
            || model == "gpt-4o-mini-search-preview"
            || model == "gpt-4o-mini-search-preview-high"
        {
            let search_context_size = if model == "gpt-4o-mini-search-preview-low" {
                "low"
            } else if model == "gpt-4o-mini-search-preview" {
                "medium"
            } else {
                "high"
            };

            json!({
              "model": "gpt-4o-mini-search-preview",
              "messages": messages,
              "web_search_options": {
                "search_context_size": search_context_size
              }
            })
        } else {
            json!({
              "model": model,
              "temperature": temperature,
              "messages": messages
            })
        };

        provider.complete_text(post_body).await
    }

    async fn request_gpt_suggest(
        context: ActionContext,
        provider: &ChatProvider,
    ) -> Result<String, Box<dyn std::error::Error>> {
        let temperature = 0.7;

        let mut messages: Vec<Value> = Vec::new();
        let mut prompt = "あなたは高度な会話分析・発話提案AIアシスタントです。提供される情報を分析し、次の発言者に対して適切な発話サジェストを生成することがあなたの役割です。以下の手順に従って処理を行ってください：

1. 情報の分析：
   a) 文字起こし (:::transcription で囲まれた部分)：直近の会話の内容と流れを詳細に把握します。
   b) メモ (:::note で囲まれた部分)：会話の背景や補足情報として扱います。
   c) 過去のAIとのQ&A (:::assistant で囲まれた部分)：関連する追加情報として考慮します。ただし直近の発話サジェストは、今回の発話サジェストが同一性を持たないように考慮します。

2. 会話の状況把握：
   - 誰が最後に発言したか、どのような内容だったかを特定します。
   - 発話サジェストを受ける人が直前で聞き手だったことを前提とします。

3. 発話サジェストの生成：
   会話の流れ、文脈、および背景情報を考慮し、以下の3種類の発言提案を生成します：
   a) 中立的な発言：会話を自然に進行させる発言
   b) ポジティブな発言：質問、共感、あるいは会話を前向きな方向に導く発言。
   c) ネガティブな発言：懸念や問題点を指摘する発言

4. 各発言提案の理由付け：
   それぞれの発言提案について、なぜその発言が適切か、どのような効果が期待できるかを簡潔に説明します。理由付けの詳細さは、必要に応じて調整します。

5. 発話サジェストの調整：
   - 会話の雰囲気や目的に応じて、各提案の内容や調子を調整します。
   - 文化的背景や社会的文脈を考慮し、適切な表現を選択します。

以下に提供される情報を上記の手順に従って分析し、中立的、ポジティブ（質問・共感を含む）、ネガティブな3つの発話サジェストとその理由を生成してください。各サジェストは自然で、会話の流れに沿ったものにしてください：

".to_string();
        context.append_history(&mut prompt);

        messages.push(json!({
            "role": provider.system_role(),
            "content": prompt
        }));
        messages.push(json!({
            "role": "user",
            "content": context.user_content("上記の情報を基に、次の発言者のための3つの発話サジェストとその理由を生成してください。".into())
        }));

        // for debugging
        // println!("messages: {:?}", messages);

        let response_format = json!({
            "type": "json_schema",
            "json_schema": {
                "name": "generate_speech_suggestions",
                "description": "提供されたコンテキストに基づいて、ニュートラル、ポジティブ、ネガティブな発言の提案とその理由を生成します。",
                "strict": true,
                "schema": {
                    "type": "object",
                    "properties": {
                        "neutral": { "$ref": "#/$defs/suggestion" },
                        "positive": { "$ref": "#/$defs/suggestion" },
                        "negative": { "$ref": "#/$defs/suggestion" }
                    },
                    "required": ["neutral", "positive", "negative"],
                    "additionalProperties": false,
                    "$defs": {
                        "suggestion": {
                            "type": "object",
                            "description": "発言の提案とその理由",
                            "properties": {
                                "content": {
                                    "type": "string",
                                    "description": "提案される発言内容"
                                },
                                "reason": {
                                    "type": "string",
                                    "description": "その発言を提案する理由"
                                }
                            },
                            "required": ["content", "reason"],
                            "additionalProperties": false
                        }
                    }
                }
            }
        });

        let post_body = json!({
          "model": provider.model("gpt-4.1"),
          "temperature": temperature,
          "messages": messages,
          "response_format": response_format
        });

        provider.complete_text(post_body).await
    }

    pub fn execute(
        &self,
        tools: HashMap<String, Vec<Value>>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if self.openai_key.is_empty() && !self.provider.is_custom() {
            return Ok(());
        }

        self.runtime.block_on(async {
            let allow_tools = !self.openai_key.is_empty() && !self.provider.is_custom();
            loop {
                let action = match self
                    .sqlite
                    .select_first_unexecuted_action(self.note_id, allow_tools)
                {
                    Ok(action) => action,
                    Err(rusqlite::Error::QueryReturnedNoRows) => break,
                    Err(error) => return Err(error.into()),
                };
                let context =
                    ActionContext::load(&self.app_handle, &self.sqlite, self.note_id, action.id)?;
                let action_type = action.action_type.as_str();
                let answer = match action_type {
                    "chat" => {
                        Self::request_gpt(&self.provider, &self.model, action.content, context)
                            .await
                    }
                    "suggest" => Self::request_gpt_suggest(context, &self.provider).await,
                    "tool" => request_gpt_tool(
                        tools.clone(),
                        action.content,
                        context,
                        self.openai_key.clone(),
                        None,
                        self.sqlite.select_all_tools()?,
                        self.sqlite.select_survey_tool_enabled()?,
                        self.sqlite.select_search_tool_enabled()?,
                    )
                    .await
                    .and_then(|result| Ok(serde_json::to_string(&result)?)),
                    _ => return Err("Unsupported action type".into()),
                };
                let answer = match answer {
                    Ok(answer) => answer,
                    Err(error) => {
                        let message = format!("AI の応答を取得できませんでした。{error}");
                        if action_type == "tool" {
                            serde_json::to_string(&ToolExecution {
                                is_required_user_permission: false,
                                content: message,
                                cmds: Vec::new(),
                            })?
                        } else {
                            message
                        }
                    }
                };
                let result = self.sqlite.update_action_content_2(action.id, answer)?;
                self.app_handle.emit("actionExecuted", result)?;
            }
            Ok(())
        })
    }
}

pub async fn request_gpt_tool(
    tools: HashMap<String, Vec<Value>>,
    question: String,
    context: ActionContext,
    token: String,
    executed_cmds: Option<Vec<ToolExecutionCmd>>,
    updated_tools: HashMap<String, ToolConfig>,
    survey_tool_enabled: u16,
    search_tool_enabled: u16,
) -> Result<ToolExecution, Box<dyn std::error::Error>> {
    let model = "o4-mini";
    let reasoning_effort = "low";
    let url = "https://api.openai.com/v1/chat/completions";

    let client = Client::new();

    let mut headers = HeaderMap::new();
    headers.insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {}", token))?,
    );
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

    let mut messages: Vec<Value> = Vec::new();
    let mut prompt = "あなたは優秀なAIアシスタントです。
提供される情報を統合し、必要に応じてツールも活用して、ユーザーの最終的な質問に対して実用的で具体的な回答を提供することが、あなたの役割です。
以下の手順に従って処理を行ってください：

1. 情報の分析：
a) 文字起こし (:::transcription で囲まれた部分)：会話の主要な内容と流れを把握します。
b) メモ (:::note で囲まれた部分)：文脈や補足情報として扱います。
c) 過去のAIとのQ&A (:::assistant で囲まれた部分)：関連する追加情報として考慮します。
2. ツールの要否判断：
- 既存の情報や一般知識で解決できるかを判断し、ツールの利用が適切かどうかを判断します。
3. ツールの活用：
- 与えられたツールの一覧から、ユーザーの最終的な質問に対して必要なツールを選択します。
- ツールを選択しない場合でも、次に利用するツールの実行同意を得たい場合は、そのツールをスキーマに追加します。
- ツールの使用結果が英語で提供される場合、必要に応じて日本語に翻訳・要約します。
- ツールの使用結果が期待通りでない場合：
a) 他の適切なツールがないか検討します。
b) 他に適切なツールがない、または全て期待通りの結果が得られない場合は、その旨を明確に伝えます。

※注意事項
ツールを呼び出す際に指定したコマンドの引数は、最終的にユーザーにより強制的に書き換えられる可能性があります。
書き換えられた引数に基づいてツールが動作する場合があるため、ツールの出力があなたの想定と異なることがあります。

以下に提供される情報を上記の手順に従って分析し、次のユーザーの質問に答えてください：

".to_string();
    context.append_history(&mut prompt);
    prompt.push_str("\n回答の際は、上記の手順に従い、情報を適切に統合し、必要に応じてツールを使用するか、次のユーザーの質問に直接応えてください。");

    messages.push(json!({
        "role": "developer",
        "content": prompt
    }));
    messages.push(json!({
        "role": "user",
        "content": context.user_content(question)
    }));

    if let Some(cmds) = executed_cmds.clone() {
        messages.push(json!({
            "role": "assistant",
            "content": null,
            "tool_calls": cmds.iter().map(|cmd| {
                json!({
                    "id": cmd.call_id,
                    "type": "function",
                    "function": {
                        "name": format!("{}_{}", cmd.name, cmd.method),
                        "arguments": cmd.args.to_string()
                    }
                })
            }).collect::<Vec<Value>>()
        }));
        for cmd in cmds {
            if let Some(result) = cmd.result {
                messages.push(json!({
                    "tool_call_id": cmd.call_id,
                    "role": "tool",
                    "content": result
                }));
            }
        }
    }

    // for debugging
    // println!("messages: {:?}", messages);
    let mut available_tools: Vec<Value> = tools.iter().filter(|(key, _)| {
        updated_tools.get(key.as_str()).map_or(false, |tool| tool.disabled == Some(0))
    }).flat_map(|(key, values)| {
        let tool_config = updated_tools.get(key.as_str());
        values.iter().map(|value| {
            let original_description = value.get("description").and_then(|v| v.as_str()).unwrap_or_default();
            let instruction = tool_config.and_then(|tc| tc.instruction.as_deref()).unwrap_or_default();

            let combined_description = if !instruction.is_empty() {
                format!("{}\n\nツール全体の説明: {}", original_description, instruction)
            } else {
                original_description.to_string()
            };

            json!({
                "type": "function",
                    "function": {
                        "name": format!("{}_{}", key, value.get("name").and_then(|v| v.as_str()).unwrap_or_default()),
                        "description": combined_description,
                        "parameters": value.get("inputSchema").unwrap_or(&Value::Null),
                    }
                })
            }).collect::<Vec<Value>>()
        }).collect();

    if survey_tool_enabled == 1 {
        available_tools.push(json!({
            "type": "function",
            "function": {
                "name": "system_get_user_response",
                "description": "あなたがユーザーに回答を依頼したり、要望を聞く際には、他に適切なツールがなければ、このツールを必ず使用してください。\nユーザーが分かりやすい形式で、ユーザーに情報を求めます。",
                "parameters": json!({
                    "type": "object",
                    "properties": {
                        "question": { "type": "string", "description": "ユーザーに質問する内容を指定します。" },
                    },
                    "required": ["question"]
                })
                }
            }));
    }

    if search_tool_enabled == 1 {
        available_tools.push(json!({
            "type": "function",
            "function": {
                "name": "system_search_web_with_openai",
                "description": "自然言語でWEB検索を行えるツールです。\n提供された情報とユーザーの質問から、インターネット上の情報を検索するために、質問を再定義して検索しましょう。\nなお、検索結果の引用記事のURLは、引き継いで最終的な回答にMarkdown形式（[記事タイトル](URL)）で含めてください。",
                "parameters": json!({
                    "type": "object",
                    "properties": {
                        "question": { "type": "string", "description": "再定義された質問を指定します。" },
                    },
                    "required": ["question"]
                })
            }
        }));
    }

    let post_body = json!({
      "model": model,
      "reasoning_effort": reasoning_effort,
      "messages": messages,
      "tools": available_tools
    });

    let response = client
        .post(url)
        .headers(headers)
        .json(&post_body)
        .send()
        .await?;

    let status = response.status();
    let json_response: Value = response.json().await?;

    // println!("json_response: {:?}", json_response);

    let response: ToolExecution = if status == 200 {
        let message = json_response["choices"]
            .get(0)
            .ok_or("No response choices available")?["message"]
            .clone();

        if message["tool_calls"].is_null() {
            ToolExecution {
                is_required_user_permission: false,
                content: message["content"]
                    .as_str()
                    .unwrap_or("No content found")
                    .to_string(),
                cmds: executed_cmds.unwrap_or(vec![]),
            }
        } else {
            if let Some(tool_calls) = message["tool_calls"].as_array() {
                let mut tool_results = executed_cmds.unwrap_or(vec![]);
                for tool_call in tool_calls {
                    let call_id = tool_call["id"].as_str().expect("call_id not found");
                    let function_id = tool_call["function"]["name"]
                        .as_str()
                        .expect("function not found");

                    let tool_args: Value = serde_json::from_str(
                        tool_call["function"]["arguments"].as_str().unwrap_or("{}"),
                    )?;

                    let (tool_name, method) = function_id
                        .split_once('_')
                        .ok_or_else(|| format!("Invalid function ID format: {}", function_id))?;
                    tool_results.push(ToolExecutionCmd {
                        call_id: call_id.to_string(),
                        args: tool_args,
                        name: tool_name.to_string(),
                        method: method.to_string(),
                        description: tools
                            .get(tool_name)
                            .and_then(|values| {
                                values.iter().find(|value| {
                                    value
                                        .get("name")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or_default()
                                        == method
                                })
                            })
                            .and_then(|value| {
                                value
                                    .get("description")
                                    .and_then(|d| d.as_str())
                                    .map(String::from)
                            })
                            .unwrap_or_default(),
                        result: None,
                    });
                }
                ToolExecution {
                    is_required_user_permission: true,
                    content: message["content"]
                        .as_str()
                        .unwrap_or("ツールの実行許可を待っています。")
                        .to_string(),
                    cmds: tool_results,
                }
            } else {
                ToolExecution {
                    is_required_user_permission: false,
                    content: "ツールを正常に呼び出せませんでした。".to_string(),
                    cmds: vec![],
                }
            }
        }
    } else {
        ToolExecution {
            is_required_user_permission: false,
            content: json_response.to_string(),
            cmds: vec![],
        }
    };

    Ok(response)
}
