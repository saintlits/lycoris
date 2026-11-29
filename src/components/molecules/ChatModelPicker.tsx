import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { useRecoilState, useRecoilValue } from "recoil";
import { ChatProviders, chatProvidersState } from "../../store/atoms/chatProvidersState";
import { settingKeyState } from "../../store/atoms/settingKeyState";
import { ModelInput } from "./ModelInput";
import { SettingModel } from "./SettingModel";

/** ノートのアクション入力欄右下の、プロバイダーとモデルの切り替えボタン。 */
const ChatModelPicker = ({ action }: { action: string | null }): JSX.Element => {
    const dialogRef = useRef<HTMLDialogElement>(null);
    const [settings, setSettings] = useRecoilState(chatProvidersState);
    const openaiModel = useRecoilValue(settingKeyState("settingModel"));
    const [providerId, setProviderId] = useState("");
    const [model, setModel] = useState("");
    const [busy, setBusy] = useState(false);
    const [message, setMessage] = useState("");

    const active = settings?.providers.find(p => p.id === settings.activeId) ?? null;
    const draftProvider = settings?.providers.find(p => p.id === providerId) ?? null;

    const reset = () => {
        setProviderId(active?.id ?? "");
        setModel(active?.model ?? "");
        setMessage("");
    };
    useEffect(reset, [settings]);

    const open = () => {
        reset();
        dialogRef.current?.showModal();
    };

    const apply = async () => {
        if (!settings) return;
        if (draftProvider && !model.trim()) {
            setMessage("モデル ID を入力してください。");
            return;
        }
        const next: ChatProviders = {
            activeId: draftProvider?.id ?? null,
            providers: settings.providers.map(p => p.id === draftProvider?.id ? { ...p, model: model.trim() } : p),
        };
        setBusy(true);
        setMessage("");
        try {
            await invoke("save_chat_providers_command", { settings: next });
            setSettings(next);
            dialogRef.current?.close();
        } catch (error) {
            setMessage(String(error));
        } finally {
            setBusy(false);
        }
    };

    const label = active ? `${active.name} · ${active.model}` : openaiModel || "モデル";

    return (
        <>
            <button type="button" title={`利用モデル: ${label}`}
                className="flex items-center absolute right-2 bottom-2 bg-base-100 border border-base-200 rounded-lg px-[3px] py-[2px] text-black/60 text-xs hover:shadow-inner shadow-sm cursor-pointer"
                onClick={e => { e.stopPropagation(); open(); }}>
                <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor" className="size-3">
                    <path d="M6.5 2.25a.75.75 0 0 0-1.5 0v3a.75.75 0 0 0 1.5 0V4.5h6.75a.75.75 0 0 0 0-1.5H6.5v-.75ZM11 6.5a.75.75 0 0 0-1.5 0v3a.75.75 0 0 0 1.5 0v-.75h2.25a.75.75 0 0 0 0-1.5H11V6.5ZM5.75 10a.75.75 0 0 1 .75.75v.75h6.75a.75.75 0 0 1 0 1.5H6.5v.75a.75.75 0 0 1-1.5 0v-3a.75.75 0 0 1 .75-.75ZM2.75 7.25H8.5v1.5H2.75a.75.75 0 0 1 0-1.5ZM4 3H2.75a.75.75 0 0 0 0 1.5H4V3ZM2.75 11.5H4V13H2.75a.75.75 0 0 1 0-1.5Z" />
                </svg>
                <span className="ml-1 max-w-40 truncate">{label}</span>
            </button>
            <dialog ref={dialogRef} className="modal cursor-default"
                onClick={e => { e.stopPropagation(); if (e.target === dialogRef.current) dialogRef.current?.close(); }}>
                <div className="modal-box w-[360px] space-y-4">
                    <h3 className="font-bold text-lg">利用モデルの変更</h3>
                    {!settings ? <p className="text-sm">プロバイダー設定を読み込んでいます。</p> : <>
                        <label className="block space-y-1">
                            <span>プロバイダー</span>
                            <select className="select select-bordered select-sm w-full" value={providerId} disabled={busy}
                                onChange={e => {
                                    const id = e.target.value;
                                    setProviderId(id);
                                    setModel(settings.providers.find(p => p.id === id)?.model ?? "");
                                    setMessage("");
                                }}>
                                <option value="">OpenAI</option>
                                {settings.providers.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
                            </select>
                        </label>
                        {draftProvider
                            ? <div className="space-y-1">
                                <span>モデル</span>
                                <ModelInput provider={draftProvider} value={model} onChange={setModel} disabled={busy} />
                            </div>
                            : <SettingModel />}
                        <p className="text-xs text-black/50">
                            チャット・発話サジェスト・エージェント（個別指定なし）で使われます。
                            {!draftProvider && " OpenAI の発話サジェストは gpt-4.1 を使います。"}
                            {draftProvider && action === "ツール" && " ツールは OpenAI 利用時のみ使えます。"}
                        </p>
                        {message && <p role="status" className="text-sm text-error break-words">{message}</p>}
                    </>}
                    <div className="modal-action">
                        <button type="button" className="btn" disabled={busy} onClick={() => dialogRef.current?.close()}>キャンセル</button>
                        <button type="button" className="btn btn-primary" disabled={busy || !settings} onClick={() => void apply()}>適用</button>
                    </div>
                </div>
            </dialog>
        </>
    );
};

export { ChatModelPicker };
