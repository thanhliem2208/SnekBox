use crate::AppState;
use mystack_core::{IpcResponse, WorkspaceInfo};
use mystack_storage::{
    cleanup_apply as apply_cleanup, cleanup_preview as preview_cleanup,
    export_v2_rollback_to_v1, inspect_v1_workspace, plan_v1_to_v2, run_v1_to_v2_migration,
    storage_overview as calc_storage_overview, CleanupApplyResult, CleanupPlan,
    MigrationPlanReport, MigrationRunReport, RollbackExportReport, StorageRegionSummary,
    V1InspectionReport,
};
use serde_json::{json, Value};
use std::path::PathBuf;
use tauri::State;

#[tauri::command]
pub fn workspace_info(st: State<'_, AppState>) -> IpcResponse<WorkspaceInfo> {
    IpcResponse::ok(st.paths.workspace_info())
}

#[tauri::command]
pub fn storage_overview(st: State<'_, AppState>) -> IpcResponse<Vec<StorageRegionSummary>> {
    IpcResponse::ok(calc_storage_overview(&st.paths))
}

#[tauri::command]
pub fn cleanup_preview(
    st: State<'_, AppState>,
    min_tmp_hours: Option<u64>,
    min_download_days: Option<u64>,
) -> IpcResponse<CleanupPlan> {
    IpcResponse::from_result(preview_cleanup(
        &st.paths,
        min_tmp_hours.unwrap_or(24),
        min_download_days.unwrap_or(30),
    ))
}

#[tauri::command]
pub fn cleanup_apply(st: State<'_, AppState>, plan_id: String) -> IpcResponse<CleanupApplyResult> {
    IpcResponse::from_result(apply_cleanup(&st.paths, &plan_id))
}

#[tauri::command]
pub fn migration_inspect(
    st: State<'_, AppState>,
    source_root: Option<String>,
) -> IpcResponse<V1InspectionReport> {
    let target = source_root
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| st.paths.root.clone());
    IpcResponse::from_result(inspect_v1_workspace(&target))
}

#[tauri::command]
pub fn migration_plan(
    source_root: String,
    target_root: String,
) -> IpcResponse<MigrationPlanReport> {
    IpcResponse::from_result(plan_v1_to_v2(
        &PathBuf::from(source_root),
        &PathBuf::from(target_root),
    ))
}

#[tauri::command]
pub fn migration_status(st: State<'_, AppState>) -> IpcResponse<Value> {
    IpcResponse::ok(json!({
        "layout": st.paths.layout.as_str(),
        "workspace": st.paths.workspace_info(),
        "activeMigration": null
    }))
}

#[tauri::command]
pub fn migration_run(source_root: String, target_root: String) -> IpcResponse<MigrationRunReport> {
    IpcResponse::from_result(run_v1_to_v2_migration(
        &PathBuf::from(source_root),
        &PathBuf::from(target_root),
    ))
}

#[tauri::command]
pub fn migration_rollback_export(
    v2_root: String,
    out_v1_dir: String,
) -> IpcResponse<RollbackExportReport> {
    IpcResponse::from_result(export_v2_rollback_to_v1(
        &PathBuf::from(v2_root),
        &PathBuf::from(out_v1_dir),
    ))
}
