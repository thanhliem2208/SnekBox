pub mod conflicts;
mod credentials;
pub mod deploy;
pub mod ftp;
pub mod profiles;
pub mod sftp;

pub use conflicts::{
    build_baseline_key, classify_conflict, get_conflict_file_diff, load_baseline, save_baseline,
    sync_baseline_after_rollback, update_baseline_entries, ConflictCase,
};
pub use deploy::{
    append_deploy_history, build_remote_check_db_php, check_remote_database, clear_deploy_backups,
    collect_upload_files, compare_local_remote, compare_project_files, create_remote_file,
    create_remote_folder, delete_remote_entry, deploy_project, filter_by_quick_mode,
    inspect_deploy_conflicts_live, inspect_remote_changes, list_deploy_sessions,
    list_remote_directory, load_deploy_history, load_deploy_history_with_pending, prepare_rollback,
    preview_deploy, preview_rollback, read_project_deploy_meta, reconcile_deploy,
    resolve_import_method, run_pre_deploy_checks, sanitize_sql_for_remote_import,
    scan_remote_domains, sync_database_to_host, sync_database_to_host_cancellable,
    test_ftp_connection, transform_env_content, verify_deployed_url,
};
pub use ftp::{parse_list_output, FtpClient, FtpEntry, RemoteClient};
pub use profiles::{
    is_legacy_encrypted_secret, load_profiles, load_profiles_raw, remove_profile,
    resolve_db_credentials, resolve_ftp_credentials, sanitize_profile_for_ui, upsert_profile,
    DeployProfile,
};
pub use sftp::SftpClient;
