use core_graphics::access::ScreenCaptureAccess;
use block2::RcBlock;
use objc2::{class, msg_send, runtime::{AnyObject, Bool}};
use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

use super::sqlite::Sqlite;

pub fn has_accessibility_permission() -> bool {
    let trusted = macos_accessibility_client::accessibility::application_is_trusted_with_prompt();
    return trusted;
}

const AVAUDIO_RECORD_PERMISSION_UNDETERMINED: i64 = 0x756e6474; // 'undt'
const AVAUDIO_RECORD_PERMISSION_GRANTED: i64 = 0x67726e74; // 'grnt'

fn microphone_record_permission() -> i64 {
    unsafe {
        let av_audio_application: *mut AnyObject =
            msg_send![class!(AVAudioApplication), sharedInstance];
        msg_send![av_audio_application, recordPermission]
    }
}

/// 未決定のときに OS のマイク許可ダイアログを出し、ユーザーの回答を待つ。
/// 一度もリクエストしないとシステム設定のマイク一覧にアプリが表示されず、許可できない。
fn request_microphone_permission() -> bool {
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    let handler = RcBlock::new(move |granted: Bool| {
        let _ = tx.send(granted.as_bool());
    });
    unsafe {
        let av_audio_application: *mut AnyObject =
            msg_send![class!(AVAudioApplication), sharedInstance];
        let _: () = msg_send![
            av_audio_application,
            requestRecordPermissionWithCompletionHandler: &*handler
        ];
    }
    rx.recv_timeout(std::time::Duration::from_secs(120))
        .unwrap_or(false)
}

fn show_open_settings_dialog(app_handle: &AppHandle, title: &str, pane: &'static str) {
    app_handle
        .dialog()
        .message("システム設定の\"プライバシーとセキュリティ\"設定で、このアプリケーションへのアクセスを許可してください。")
        .title(title)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "OK".to_string(),
            "キャンセル".to_string(),
        ))
        .show(move |ok| {
            if ok {
                let _ = std::process::Command::new("open")
                    .arg(format!(
                        "x-apple.systempreferences:com.apple.preference.security?{}",
                        pane
                    ))
                    .spawn();
            }
        });
}

/// 非同期コマンドから呼ぶこと (許可ダイアログの回答を待つため、メインスレッドで呼ぶとブロックする)
pub fn has_microphone_permission(app_handle: AppHandle) -> bool {
    let status = microphone_record_permission();
    if status == AVAUDIO_RECORD_PERMISSION_GRANTED {
        return true;
    }
    if status == AVAUDIO_RECORD_PERMISSION_UNDETERMINED && request_microphone_permission() {
        return true;
    }
    show_open_settings_dialog(
        &app_handle,
        "\"Lycoris.app\"からマイクにアクセスしようとしています。",
        "Privacy_Microphone",
    );
    false
}

pub fn has_screen_capture_permission(app_handle: AppHandle) -> bool {
    let access = ScreenCaptureAccess::default();
    if access.preflight() {
        return true;
    }
    let sqlite = Sqlite::new(app_handle.clone());
    let has_accessed = sqlite
        .select_has_accessed_screen_capture_permission()
        .map(|s| s == "has_accessed")
        .unwrap_or(false);
    // 署名の変更や tccutil reset で TCC の記録が消えている場合があるので、毎回リクエストする。
    // 未登録ならシステムのダイアログが出てシステム設定の一覧にアプリが追加される。
    if access.request() {
        return true;
    }
    if has_accessed {
        // 画面収録の許可はアプリを再起動するまで反映されない
        show_open_settings_dialog(
            &app_handle,
            "\"Lycoris.app\"から画面収録にアクセスしようとしています。許可した後はアプリを再起動してください。",
            "Privacy_ScreenCapture",
        );
    } else {
        let _ = sqlite.update_has_accessed_screen_capture_permission();
    }
    false
}
