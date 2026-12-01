use tauri::State;

use crate::error::AppResult;
use crate::services::discovery::Discovered;
use crate::state::AppState;

#[tauri::command]
pub async fn list_discovered(state: State<'_, AppState>) -> AppResult<Vec<Discovered>> {
    state.discovery.list().await
}
