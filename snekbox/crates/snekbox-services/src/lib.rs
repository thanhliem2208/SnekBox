pub mod health;
pub mod hosts;
pub mod installer;
pub mod manager;
pub mod php_config;
pub mod ports;
pub mod ssl;
pub mod telemetry;
pub mod vhosts;

pub use health::{check_hosts_writable, parse_php_info, run_health, VC_URL};
pub use hosts::sync_hosts;
pub use installer::{
    apply_post_install, download_archive, extract_zip_safe, install_phar, install_zip,
};
pub use manager::{
    is_service_installed, prepare_templates, replace_value, resolve_command, ServiceManager,
};
pub use php_config::{
    discover_mysql_versions, discover_node_versions, ensure_apache_deps, list_php_extensions,
    prepare_phpmyadmin, read_editable_config, set_php_extension, write_editable_config,
};
pub use ports::{
    check_port_free, cleanup_orphans, is_port_listening, list_listening_ports, owned_processes,
    parse_netstat, remember_processes, wait_for_port_free, wait_for_port_listening, ListeningPort,
    ProcessRecord,
};
pub use ssl::{certificate_paths, existing_certificates, prepare_certificates, trust_ca, SiteCertificate};
pub use telemetry::{get_port_conflicts, get_process_metrics, get_storage_stats, get_system_metrics};
pub use vhosts::{
    config_path, hosts_block, hosts_status, render_ssl_vhost, render_vhost, render_vhosts,
    update_hosts, write_vhosts,
};
