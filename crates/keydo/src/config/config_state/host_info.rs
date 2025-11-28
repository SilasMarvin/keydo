use crate::config::config_state::ConfigState;
use crate::config::keydo::config::host_info;

impl host_info::Host for ConfigState {
    async fn get_host_working_directory(&mut self) -> String {
        match std::env::current_dir() {
            Ok(cwd) => cwd.display().to_string(),
            Err(_) => "/".to_string(),
        }
    }

    async fn get_host_os_info(&mut self) -> host_info::OsInfo {
        host_info::OsInfo {
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
        }
    }
}
