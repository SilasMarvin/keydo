use crate::config::config_state::ConfigState;
use crate::config::keydo::config::logger;

impl logger::Host for ConfigState {
    async fn log(&mut self, level: logger::LogLevel, message: String) {
        match level {
            logger::LogLevel::Debug => tracing::debug!("{}", message),
            logger::LogLevel::Info => tracing::info!("{}", message),
            logger::LogLevel::Warn => tracing::warn!("{}", message),
            logger::LogLevel::Error => tracing::error!("{}", message),
        }
    }
}
