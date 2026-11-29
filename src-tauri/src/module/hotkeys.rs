use std::{collections::HashMap, sync::Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use super::sqlite::Sqlite;

const SETTING: &str = "settingHotkeys";

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HotkeyAction {
    Record,
    Screenshot,
}

#[derive(Clone, PartialEq, Deserialize, Serialize)]
pub struct Binding {
    shortcut: String,
    global: bool,
}

impl Binding {
    fn parse(&self) -> Result<Shortcut, String> {
        self.shortcut
            .parse::<Shortcut>()
            .map_err(|_| "このキーの組み合わせは使えません。".into())
    }
}

#[derive(Clone, Default, Serialize)]
pub struct HotkeySettings {
    bindings: HashMap<HotkeyAction, Binding>,
    errors: HashMap<HotkeyAction, String>,
}

#[derive(Default)]
pub struct Hotkeys(Mutex<Option<HotkeySettings>>);

impl Hotkeys {
    fn initialize(&self, app: &AppHandle) -> Result<HotkeySettings, String> {
        let mut state = self.0.lock().map_err(|e| e.to_string())?;
        if let Some(settings) = state.as_ref() {
            return Ok(settings.clone());
        }
        let value = Sqlite::new(app.clone())
            .read_setting(SETTING)
            .map_err(|e| e.to_string())?;
        let bindings: HashMap<HotkeyAction, Binding> =
            serde_json::from_str(&value).map_err(|e| e.to_string())?;
        let mut errors = HashMap::new();
        for (&action, binding) in &bindings {
            if binding.global {
                if let Err(error) = binding
                    .parse()
                    .and_then(|shortcut| register(app, action, shortcut))
                {
                    errors.insert(action, error);
                }
            }
        }
        let settings = HotkeySettings { bindings, errors };
        *state = Some(settings.clone());
        Ok(settings)
    }
}

fn register(app: &AppHandle, action: HotkeyAction, shortcut: Shortcut) -> Result<(), String> {
    app.global_shortcut()
        .on_shortcut(shortcut, move |app, _, event| {
            if event.state() == ShortcutState::Pressed {
                let _ = app.emit("note-hotkey", action);
            }
        })
        .map_err(|e| format!("グローバルホットキーを登録できませんでした。{e}"))
}

#[tauri::command]
pub async fn load_hotkeys_command(
    app_handle: AppHandle,
    hotkeys: State<'_, Hotkeys>,
) -> Result<HotkeySettings, String> {
    hotkeys.initialize(&app_handle)
}

#[tauri::command]
pub async fn save_hotkey_command(
    app_handle: AppHandle,
    hotkeys: State<'_, Hotkeys>,
    action: HotkeyAction,
    binding: Option<Binding>,
) -> Result<HotkeySettings, String> {
    hotkeys.initialize(&app_handle)?;
    let mut state = hotkeys.0.lock().map_err(|e| e.to_string())?;
    let settings = state.as_mut().expect("hotkeys are initialized");
    let new_shortcut = binding.as_ref().map(Binding::parse).transpose()?;
    if let Some(shortcut) = new_shortcut {
        if settings
            .bindings
            .iter()
            .any(|(&other, binding)| other != action && binding.parse().ok() == Some(shortcut))
        {
            return Err("このキーは別の操作に割り当てられています。".into());
        }
    }

    let old_global = settings
        .bindings
        .get(&action)
        .filter(|binding| binding.global && !settings.errors.contains_key(&action))
        .and_then(|binding| binding.parse().ok());
    let new_global =
        new_shortcut.filter(|_| binding.as_ref().is_some_and(|binding| binding.global));
    let mut bindings = settings.bindings.clone();
    if let Some(binding) = binding {
        bindings.insert(action, binding);
    } else {
        bindings.remove(&action);
    }
    let json = serde_json::to_string(&bindings).map_err(|e| e.to_string())?;

    let manager = app_handle.global_shortcut();
    if new_global != old_global {
        if let Some(shortcut) = new_global {
            register(&app_handle, action, shortcut)?;
        }
        if let Some(shortcut) = old_global {
            if let Err(error) = manager.unregister(shortcut) {
                if let Some(shortcut) = new_global {
                    let _ = manager.unregister(shortcut);
                }
                return Err(error.to_string());
            }
        }
    }

    if let Err(error) = Sqlite::new(app_handle.clone()).write_setting(SETTING, &json) {
        if new_global != old_global {
            if let Some(shortcut) = new_global {
                let _ = manager.unregister(shortcut);
            }
            if let Some(shortcut) = old_global {
                register(&app_handle, action, shortcut)?;
            }
        }
        return Err(error.to_string());
    }
    settings.bindings = bindings;
    settings.errors.remove(&action);
    Ok(settings.clone())
}
