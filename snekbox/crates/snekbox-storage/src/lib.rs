pub mod activity;
pub mod atomic;
pub mod jobs;
pub mod lock;
pub mod logger;
pub mod migration;
pub mod paths;
pub mod performance;
pub mod sites;
pub mod sqlite;

pub use activity::{append_activity, clear_activities, list_activities};
pub use atomic::{read_json_strict, write_json_atomic, write_text_atomic};
pub use jobs::{JobContext, JobQueue, JobSpec};
pub use lock::WorkspaceLock;
pub use logger::ServiceLogger;
pub use migration::{
    cleanup_apply, cleanup_preview, export_v2_rollback_to_v1, inspect_v1_workspace,
    dir_size_estimate, plan_v1_to_v2, run_v1_to_v2_migration, safe_dir_size, storage_overview,
    CleanupApplyResult, CleanupCandidate, CleanupPlan, MigrationInventoryItem,
    MigrationPlanReport, MigrationRunReport, MigrationStepRecord, RollbackExportReport,
    StorageRegionSummary, V1InspectionReport,
};
pub use paths::{
    validate_non_overlapping_roots, LayoutMode, WorkspaceMarker, WorkspacePaths, WorkspaceRoots,
};
pub use sites::{
    apply_https, clear_site_cache, create_site, detect_env_info, format_stored_path, inside_dir,
    is_nasani_project, load_sites, remove_site, resolve_docroot, resolve_site_directory,
    scan_sites, set_site,
};
pub use sqlite::{AppDatabase, MigrationSummary};
