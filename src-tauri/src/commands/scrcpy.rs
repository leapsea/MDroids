use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::State;

use crate::error::AppResult;
use crate::services::scrcpy::{ControlMsg, SessionInfo};
use crate::state::AppState;

#[tauri::command]
pub async fn scrcpy_start(
    state: State<'_, AppState>,
    serial: String,
    on_video: Channel<InvokeResponseBody>,
) -> AppResult<SessionInfo> {
    state.devices.require_online(&serial).await?;
    state.scrcpy.start(&serial, on_video).await
}

#[tauri::command]
pub async fn scrcpy_control(state: State<'_, AppState>, session_id: String, msg: ControlMsg) -> AppResult<()> {
    state.scrcpy.control(&session_id, msg).await
}

#[tauri::command]
pub fn scrcpy_stop(state: State<'_, AppState>, session_id: String) {
    state.scrcpy.stop(&session_id);
}
