//! Connectivity monitor (`Event::Offline`), Raspberry Pi system health reader, and the problem log behind the
//! Health page (`report`, a bounded ring plus a small rotating file under `<data>/health/`).

mod events;
mod numbers;
mod online;
mod problems;
mod status;
mod view;

// Every public name of the former single-file module stays reachable as `health::<name>`; some are only used by tests.
#[allow(unused_imports)]
pub use events::spawn_log;
#[allow(unused_imports)]
pub use numbers::{fmt_uptime, numbers_lines, parse_meminfo_mb, read_numbers, HealthNumbers};
#[allow(unused_imports)]
pub use online::{check_online_at, local_ip, spawn, spawn_stats};
#[allow(unused_imports)]
pub use problems::{
    init_log, recent_problems, report, sanitize, Problem, ProblemLog, LOG_FILE_MAX, RING_MAX,
};
#[allow(unused_imports)]
pub use status::{
    format_system_status, parse_df_k_mb, parse_proc_net_wireless, parse_proc_rss_mb,
    parse_thermal_temp_c, read_system_status, SystemStatus,
};
#[allow(unused_imports)]
pub use view::{build_view, current_view, demo_view, kind_label, HealthView, ProblemView};

#[cfg(test)]
mod tests;
