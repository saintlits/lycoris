import { atom, selector } from "recoil";
import DB from "../../lib/sqlite";
import { settingKeyState } from "./settingKeyState";

export type CustomProvider = {
    id: string;
    name: string;
    kind?: "openAiCompatible" | "claude" | "claudeCode";
    thinking?: "default" | "off" | "low" | "medium" | "high" | "max";
    baseUrl: string;
    apiKey: string;
    model: string;
};

export type ChatProviders = {
    activeId: string | null;
    providers: CustomProvider[];
};

export const chatProvidersState = atom<ChatProviders | null>({
    key: "chatProvidersState",
    default: null,
    effects: [({ setSelf }) => {
        DB.getInstance()
            .then(db => db.loadSetting("settingChatProviders"))
            .then(setting => setSelf(setting ? JSON.parse(setting.setting_status) as ChatProviders : {
                activeId: null,
                providers: [],
            }))
            .catch(error => console.error("チャットのプロバイダー設定を読み込めませんでした。", error));
    }],
});

export const activeCustomProviderState = selector({
    key: "activeCustomProviderState",
    get: ({ get }) => {
        const settings = get(chatProvidersState);
        return settings?.providers.find(provider => provider.id === settings.activeId) ?? null;
    },
});

export const chatAvailableState = selector({
    key: "chatAvailableState",
    get: ({ get }) => get(activeCustomProviderState) !== null || get(settingKeyState("settingKeyOpenai")) !== "",
});
