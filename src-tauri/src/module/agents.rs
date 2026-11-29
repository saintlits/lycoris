use super::{chat_provider::ChatProvider, sqlite::Sqlite};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::runtime::Runtime;

pub struct Agent {
    runtime: Runtime,
    app_handle: AppHandle,
    note_id: u64,
    agent: String,
    sqlite: Sqlite,
    provider: ChatProvider,
}

impl Agent {
    pub fn new(app_handle: AppHandle, note_id: u64, agent: String) -> Result<Self, String> {
        let runtime = Runtime::new().expect("Failed to create Tokio runtime");
        let sqlite = Sqlite::new(app_handle.clone());
        let provider =
            ChatProvider::load(&sqlite, sqlite.select_whisper_token().unwrap_or_default())?;

        Ok(Agent {
            runtime,
            app_handle,
            sqlite,
            note_id,
            agent,
            provider,
        })
    }

    async fn request(
        content: String,
        provider: &ChatProvider,
        agent: &super::sqlite::Agent,
        agent_speeches: Vec<super::sqlite::AgentHistory>,
        speeches: Vec<super::sqlite::Speech>,
        workspace_content: String,
    ) -> Result<String, Box<dyn std::error::Error>> {
        let temperature = 0.2;

        let mut messages: Vec<Value> = Vec::new();
        let mut system_prompt = format!(
            "あなたは『{}』という名前の優秀なアシスタントです。
ユーザーから指定がない限りは、口頭での会話となるよう、長くても300文字以内で、Markdown形式を用いない、通常のテキストで返答してください。

**最終出力は必ず次の JSON だけにしてください。**

```json
{{
\"result\": \"プロンプトの実行結果をここに挿入\"
}}
```",
        agent.name
    );

        if !workspace_content.is_empty() {
            system_prompt += &format!(
                "
あなたは自身の記憶として、下記ワークスペースの内容を参照しています。
なお更新等は別のアシスタントが行いますので、あなたは会話に注力してください。

{}",
                workspace_content
            );
        }

        messages.push(json!({
            "role": provider.system_role(),
            "content": system_prompt
        }));

        messages.push(json!({
            "role": "user",
            "content": agent.role_prompt
        }));

        if agent.ref_recent_conversation == 1 {
            if speeches.len() > 0 {
                let user_additional_prompt = format!(
                    "こちらは、過去のユーザーの発言です。

{}",
                    speeches
                        .iter()
                        .map(|speech| format!(
                            "- [unixtime: {}]: {}",
                            speech.created_at_unixtime,
                            speech.content.clone()
                        ))
                        .collect::<Vec<String>>()
                        .join("\n")
                );

                messages.push(json!({
                    "role": "assistant",
                    "content": user_additional_prompt
                }));
            }
            if agent_speeches.len() > 0 {
                let assistant_additional_prompt = format!(
                    "こちらは、過去の『{}』アシスタントである、あなたの発言です。

{}",
                    agent.name,
                    agent_speeches
                        .iter()
                        .map(|speech| format!(
                            "- [unixtime: {}]: {}",
                            speech.created_at_unixtime,
                            speech.content.clone()
                        ))
                        .collect::<Vec<String>>()
                        .join("\n")
                );

                messages.push(json!({
                    "role": "assistant",
                    "content": assistant_additional_prompt
                }));
            }
        }

        messages.push(json!({
            "role": "user",
            "content": content
        }));

        // for debugging
        // println!("messages: {:?}", messages);

        let response_format = json!({
            "type": "json_schema",
            "json_schema": {
                "name": "generate_result",
                "description": "プロンプトの実行結果を格納します。",
                "strict": true,
                "schema": {
                    "type": "object",
                    "properties": {
                        "result": {
                            "type": "string",
                            "description": "プロンプトの実行結果。"
                        }
                    },
                    "required": ["result"],
                    "additionalProperties": false,
                }
            }
        });

        let post_body = json!({
            "model": provider.model("gpt-4.1"),
            "temperature": temperature,
            "messages": messages,
            "response_format": response_format
        });

        let response = provider.complete_text(post_body).await?;
        let content: Value = serde_json::from_str(&response)?;
        Ok(content["result"]
            .as_str()
            .ok_or("result field not found")?
            .to_string())
    }

    async fn request_with_workspace(
        content: String,
        provider: &ChatProvider,
        agent: &super::sqlite::Agent,
        workspace_content: String,
        agent_speeches: Vec<super::sqlite::AgentHistory>,
        speeches: Vec<super::sqlite::Speech>,
    ) -> Result<(String, bool), Box<dyn std::error::Error>> {
        let temperature = 0.2;

        let mut messages: Vec<Value> = Vec::new();
        let mut system_prompt = format!(
            "あなたは『{}』という名前の優秀なアシスタントです。

あなたは「ワークスペース」というノートを保持しており、新しい指示や実行結果があればワークスペースを更新・上書きしてください。
なお、ワークスペースはあなたの返答で完全に上書きされるので、必要な情報は残すようにしてください。

あなたがユーザーに返す **最終的な出力** は必ず以下のJSON形式「だけ」にしてください。
「ワークスペースを更新します」等のメッセージは不要です。あくまでワークスペースの内容を返してください。
なお、ワークスペースの更新が不要の場合は、should_update_workspaceをfalseとし、workspaceは空文字としてください。

```json
{{
\"should_update_workspace\": boolean,
\"workspace\": \"あなたが保持しているワークスペースの最新内容\"
}}
```",
            agent.name
        );

        if agent.ref_recent_conversation == 1 {
            system_prompt += "

なお、直近の会話履歴を参考のため添付することがありますが、あなたは会話内容に言及することなく、ワークスペースの更新に注力してください。"
        }

        messages.push(json!({
            "role": provider.system_role(),
            "content": system_prompt
        }));

        let assistant_prompt = format!(
            "こちらは、現在のワークスペースの内容です。

{}",
            workspace_content
        );

        messages.push(json!({
            "role": "assistant",
            "content": assistant_prompt
        }));

        messages.push(json!({
            "role": "user",
            "content": agent.role_prompt
        }));

        if agent.ref_recent_conversation == 1 {
            if speeches.len() > 0 {
                let user_additional_prompt = format!(
                    "こちらは、過去のユーザーの発言です。

{}",
                    speeches
                        .iter()
                        .map(|speech| format!(
                            "- [unixtime: {}]: {}",
                            speech.created_at_unixtime,
                            speech.content.clone()
                        ))
                        .collect::<Vec<String>>()
                        .join("\n")
                );

                messages.push(json!({
                    "role": "assistant",
                    "content": user_additional_prompt
                }));
            }
            if agent_speeches.len() > 0 {
                let assistant_additional_prompt = format!(
                    "こちらは、過去の『{}』アシスタントである、あなたの発言です。

{}",
                    agent.name,
                    agent_speeches
                        .iter()
                        .map(|speech| format!(
                            "- [unixtime: {}]: {}",
                            speech.created_at_unixtime,
                            speech.content.clone()
                        ))
                        .collect::<Vec<String>>()
                        .join("\n")
                );

                messages.push(json!({
                    "role": "assistant",
                    "content": assistant_additional_prompt
                }));
            }
        }

        messages.push(json!({
            "role": "user",
            "content": content
        }));

        // for debugging
        // println!("messages: {:?}", messages);

        let response_format = json!({
            "type": "json_schema",
            "json_schema": {
                "name": "update_workspace",
                "description": "ワークスペースの内容を更新します。",
                "strict": true,
                "schema": {
                    "type": "object",
                    "properties": {
                        "should_update_workspace": {
                            "type": "boolean",
                            "description": "ワークスペースの更新が不要の場合はfalse、更新が必要な場合はtrue"
                        },
                        "workspace": {
                            "type": "string",
                            "description": "ワークスペースの内容。"
                        }
                    },
                    "required": ["workspace", "should_update_workspace"],
                    "additionalProperties": false,
                }
            }
        });

        let post_body = json!({
            "model": provider.model("gpt-4.1"),
            "temperature": temperature,
            "messages": messages,
            "response_format": response_format
        });

        let response = provider.complete_text(post_body).await?;
        let content: Value = serde_json::from_str(&response)?;
        let workspace = content["workspace"]
            .as_str()
            .ok_or("workspace field not found")?;
        let should_update = content["should_update_workspace"]
            .as_bool()
            .unwrap_or(false);
        Ok((workspace.to_string(), should_update))
    }

    fn execute(&mut self) -> Result<(), rusqlite::Error> {
        let agent = self.sqlite.select_agent(self.agent.clone()).unwrap();
        let whisper_speech_with_no_agent = self.sqlite.select_whisper_with_no_agent(self.note_id);

        whisper_speech_with_no_agent.and_then(|speech| {
            self.runtime.block_on(async {
                let content = speech.content.clone();
                let mut agent_speeches = Vec::new();
                let mut speeches = Vec::new();
                if agent.ref_recent_conversation == 1 {
                    let max_history_count = 7;
                    agent_speeches = self
                        .sqlite
                        .select_latest_agent_speeches(self.note_id, agent.id, max_history_count)
                        .unwrap_or(Vec::new());
                    speeches = self
                        .sqlite
                        .select_lateset_speeches(self.note_id, max_history_count)
                        .unwrap_or(Vec::new());
                }
                let mut workspace: Option<super::sqlite::AgentWorkspace> = None;
                let mut workspace_content = "".to_string();
                if agent.has_workspace == 1 {
                    workspace = self
                        .sqlite
                        .select_agent_workspace(self.note_id, agent.id)
                        .unwrap();
                    workspace_content = workspace
                        .clone()
                        .is_some()
                        .then(|| workspace.clone().unwrap().content)
                        .unwrap_or("現在のワークスペースは空です。".to_string());
                }
                if agent.mode == 0 {
                    match Self::request(
                        content.clone(),
                        &self.provider,
                        &agent,
                        agent_speeches.clone(),
                        speeches.clone(),
                        workspace_content.clone(),
                    )
                    .await
                    {
                        Ok(response) => {
                            let inserted = self.sqlite.insert_agent_speech(
                                speech.id,
                                agent.id,
                                response,
                                self.note_id,
                            );

                            if let Ok(agent_speech) = inserted {
                                self.app_handle
                                    .clone()
                                    .emit("agentHandled", agent_speech)
                                    .unwrap();
                            }
                        }
                        Err(_) => {
                            println!("api is temporally failed, so skipping...");
                        }
                    }
                }

                if agent.has_workspace == 1 {
                    let workspace_id: Option<u16> = workspace.map(|w| w.id);

                    match Self::request_with_workspace(
                        content,
                        &self.provider,
                        &agent,
                        workspace_content,
                        agent_speeches,
                        speeches,
                    )
                    .await
                    {
                        Ok((response, should_update_workspace)) => {
                            if should_update_workspace {
                                let upserted = self.sqlite.upsert_agent_workspace(
                                    workspace_id,
                                    response,
                                    agent.id,
                                    self.note_id,
                                );

                                if let Ok(agent_workspace) = upserted {
                                    self.app_handle
                                        .clone()
                                        .emit("agentWorkspaceHandled", agent_workspace)
                                        .unwrap();
                                }
                            }
                        }
                        Err(_) => {
                            println!("api is temporally failed, so skipping...");
                        }
                    }
                }
                let _ = self.sqlite.update_speech_agent_done(speech.id);

                Ok(())
            })
        })
    }

    pub fn start(&mut self) {
        while self.execute().is_ok() {
            println!("Processed one item. Checking if there's next...");
        }
        println!("No more items or encountered an error. Stop loop.");
    }
}
