import { invoke } from "@tauri-apps/api/core";
import { createContext, ReactNode, useContext, useRef, useState } from "react";
import { toast } from "react-toastify";
import { useRecoilState, useRecoilValue, useSetRecoilState } from "recoil";
import { appWindowState } from "../store/atoms/appWindowState";
import { audioDeviceState } from "../store/atoms/audioDeviceState";
import { desktopAudioState } from "../store/atoms/desktopAudioState";
import { emotionWithNoteState } from "../store/atoms/emotionWithNoteState";
import { hasPermissionState } from "../store/atoms/hasPermissionState";
import { recordState } from "../store/atoms/recordState";
import { recordingNoteState } from "../store/atoms/recordingNoteState";
import { selectedNoteState } from "../store/atoms/selectedNoteState";
import { speakerLanguageState } from "../store/atoms/speakerLanguageState";
import { tracingState } from "../store/atoms/tracingState";
import { transcriptionAccuracyState } from "../store/atoms/transcriptionAccuracyState";

type NoteControls = {
    canRecord: boolean;
    canScreenshot: boolean;
    startRecording: () => void;
    takeScreenshot: () => void;
};

const NoteControlsContext = createContext<NoteControls | null>(null);

export function NoteControlsProvider({ children }: { children: ReactNode }) {
    const note = useRecoilValue(selectedNoteState);
    const deviceLabel = useRecoilValue(audioDeviceState);
    const desktopAudio = useRecoilValue(desktopAudioState);
    const speakerLanguage = useRecoilValue(speakerLanguageState);
    const transcriptionAccuracy = useRecoilValue(transcriptionAccuracyState);
    const [recording, setRecording] = useRecoilState(recordState);
    const setRecordingNote = useSetRecoilState(recordingNoteState);
    const tracing = useRecoilValue(tracingState);
    const hasEmotion = useRecoilValue(emotionWithNoteState(note?.note_id ?? 0));
    const targetWindow = useRecoilValue(appWindowState);
    const screenPermission = useRecoilValue(hasPermissionState);
    const recordingPending = useRef(false);
    const screenshotPending = useRef(false);
    const [takingScreenshot, setTakingScreenshot] = useState(false);
    const canRecord = !!note?.note_id && (deviceLabel !== null || desktopAudio) && speakerLanguage !== null
        && transcriptionAccuracy !== "honyaku-13b" && !recording && !tracing;
    const canScreenshot = !!note?.note_id && !!targetWindow && screenPermission && !takingScreenshot;

    const startRecording = async () => {
        if (!canRecord || !note || recordingPending.current) return;

        recordingPending.current = true;
        setRecording(true);
        setRecordingNote(note.note_id);
        try {
            await invoke("start_command", {
                deviceLabel: deviceLabel ?? "none",
                speakerLanguage,
                transcriptionAccuracy,
                noteId: note.note_id,
                deviceType: desktopAudio ? (deviceLabel === null ? "desktop" : "both") : "microphone",
                hasEmotion: hasEmotion === 1,
            });
        } catch (error) {
            setRecording(false);
            setRecordingNote(null);
            toast.error(`録音を開始できませんでした。 ${String(error)}`);
        } finally {
            recordingPending.current = false;
        }
    };

    const takeScreenshot = async () => {
        if (!canScreenshot || !note || !targetWindow || screenshotPending.current) return;

        screenshotPending.current = true;
        setTakingScreenshot(true);
        try {
            const success = await invoke<boolean>("screenshot_command", { windowId: targetWindow.id, noteId: note.note_id });
            if (!success) throw new Error("撮影する画面を選び直してください。");
        } catch (error) {
            toast.error(`スクリーンショットに失敗しました。 ${error instanceof Error ? error.message : String(error)}`, { pauseOnFocusLoss: false });
        } finally {
            screenshotPending.current = false;
            setTakingScreenshot(false);
        }
    };

    return (
        <NoteControlsContext.Provider value={{ canRecord, canScreenshot, startRecording, takeScreenshot }}>
            {children}
        </NoteControlsContext.Provider>
    );
}

export function useNoteControls(): NoteControls {
    const controls = useContext(NoteControlsContext);
    if (!controls) throw new Error("NoteControlsProvider is required");
    return controls;
}
