import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef } from "react";
import { toast } from "react-toastify";
import { useRecoilState } from "recoil";
import { useNoteControls } from "../hooks/NoteControls";
import { HotkeyAction, HotkeySettings, hotkeyState, shortcutFromEvent } from "../store/atoms/hotkeyState";

export function NoteHotkeys() {
    const [settings, setSettings] = useRecoilState(hotkeyState);
    const controls = useNoteControls();
    const current = useRef({ settings, controls });
    current.current = { settings, controls };

    useEffect(() => {
        let disposed = false;
        const run = (action: HotkeyAction) => {
            if (action === "record") current.current.controls.startRecording();
            if (action === "screenshot") current.current.controls.takeScreenshot();
        };
        const isCapturing = () => document.activeElement?.hasAttribute("data-hotkey-capture");
        const unlisten = listen<HotkeyAction>("note-hotkey", event => {
            if (!disposed && !isCapturing()) run(event.payload);
        });
        unlisten
            .then(() => disposed ? null : invoke<HotkeySettings>("load_hotkeys_command"))
            .then(result => {
                if (!disposed && result) setSettings(result);
            })
            .catch(error => {
                if (!disposed) toast.error(`ホットキーを読み込めませんでした。 ${String(error)}`);
            });

        const keydown = (event: KeyboardEvent) => {
            if (event.defaultPrevented || event.repeat || isCapturing()) return;
            const shortcut = shortcutFromEvent(event);
            if (!shortcut) return;

            const { settings, controls } = current.current;
            if (controls.canRecord && settings?.bindings.record?.shortcut === shortcut && !settings.bindings.record.global) {
                event.preventDefault();
                run("record");
            } else if (controls.canScreenshot && settings?.bindings.screenshot?.shortcut === shortcut && !settings.bindings.screenshot.global) {
                event.preventDefault();
                run("screenshot");
            }
        };
        window.addEventListener("keydown", keydown);
        return () => {
            disposed = true;
            window.removeEventListener("keydown", keydown);
            void unlisten.then(remove => remove()).catch(() => {});
        };
    }, [setSettings]);
    return null;
}
