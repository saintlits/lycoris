export type Agent = {
    id: number;
    name: string;
    has_workspace: number;
    mode: number;
    role_prompt: string;
    tool_list: string[];
    ref_recent_conversation: number;
    /** 空文字: 全体設定に従う / "openai": OpenAI / それ以外: カスタムプロバイダー ID */
    provider_id: string;
    /** 空文字: プロバイダーの既定モデル */
    model: string;
}
