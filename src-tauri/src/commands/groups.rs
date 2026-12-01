//! 设备分组命令：每次修改后返回最新的完整分组列表，前端直接替换，无需再拉取一次。

use tauri::{Emitter, State};

use crate::domain::DeviceGroup;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// 修改后广播给所有窗口（主窗口与投屏窗口各自持有分组数据）
fn changed(state: &AppState) -> AppResult<Vec<DeviceGroup>> {
    let groups = state.groups_repo.list_groups()?;
    let _ = state.app.emit("groups:changed", &groups);
    Ok(groups)
}

#[tauri::command]
pub fn list_groups(state: State<'_, AppState>) -> AppResult<Vec<DeviceGroup>> {
    state.groups_repo.list_groups()
}

#[tauri::command]
pub fn save_group(state: State<'_, AppState>, id: i64, name: String, color: String) -> AppResult<Vec<DeviceGroup>> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::msg("分组名称不能为空"));
    }
    state.groups_repo.save_group(id, name, &color)?;
    changed(&state)
}

#[tauri::command]
pub fn delete_group(state: State<'_, AppState>, id: i64) -> AppResult<Vec<DeviceGroup>> {
    state.groups_repo.delete_group(id)?;
    changed(&state)
}

#[tauri::command]
pub fn add_group_members(state: State<'_, AppState>, group_id: i64, uids: Vec<String>) -> AppResult<Vec<DeviceGroup>> {
    state.groups_repo.add_members(group_id, &uids)?;
    changed(&state)
}

#[tauri::command]
pub fn remove_group_members(
    state: State<'_, AppState>,
    group_id: i64,
    uids: Vec<String>,
) -> AppResult<Vec<DeviceGroup>> {
    state.groups_repo.remove_members(group_id, &uids)?;
    changed(&state)
}
