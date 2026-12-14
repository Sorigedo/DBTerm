use std::time::Instant;

use crate::{
    commands::driver::DriverRegistry,
    models::{ConnConfig, ConnType, TestResult},
};

#[path = "tester/connection_test.rs"]
mod connection_test;

/// Expand `~` to the current user's home directory.
pub fn expand_home(path: &str) -> std::path::PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return std::path::PathBuf::from(home).join(rest);
        }
    }
    std::path::PathBuf::from(path)
}

/// Test a database, SSH, or local terminal connection.
pub async fn test(
    config: &ConnConfig,
    password: Option<&str>,
    registry: &DriverRegistry,
) -> TestResult {
    let start = Instant::now();

    match &config.conn_type {
        ConnType::Ssh => {
            let result = crate::ssh::exec_command(config, password, "echo ok").await;
            return match result {
                Ok(_) => TestResult {
                    success: true,
                    message: "SSH 认证成功，连接正常".to_string(),
                    latency_ms: Some(start.elapsed().as_millis() as u64),
                },
                Err(error) => TestResult {
                    success: false,
                    message: error,
                    latency_ms: Some(start.elapsed().as_millis() as u64),
                },
            };
        }
        ConnType::Local => {
            let shell_path = config.host.clone().unwrap_or_default();
            let shell_path = if shell_path.is_empty() {
                std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
            } else {
                match shell_path.as_str() {
                    "bash" => "/bin/bash".into(),
                    "zsh" => "/bin/zsh".into(),
                    other => other.into(),
                }
            };
            return if std::path::Path::new(&shell_path).exists() {
                TestResult {
                    success: true,
                    message: format!("Shell 可用: {shell_path}"),
                    latency_ms: None,
                }
            } else {
                TestResult {
                    success: false,
                    message: format!("Shell 未找到: {shell_path}"),
                    latency_ms: None,
                }
            };
        }
        _ => {}
    }

    let outcome = connection_test::test(config, password, registry)
        .await
        .expect("all database connection types must have a strategy");
    finish_outcome(start, outcome)
}

fn finish_outcome(start: Instant, outcome: connection_test::Outcome) -> TestResult {
    let result = match outcome {
        connection_test::Outcome::Complete(result) => return result,
        connection_test::Outcome::Standard(result) => result,
    };
    let latency_ms = Some(start.elapsed().as_millis() as u64);
    match result {
        Ok(message) => TestResult {
            success: true,
            message,
            latency_ms,
        },
        Err(message) => TestResult {
            success: false,
            message,
            latency_ms,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_home_with_tilde() {
        std::env::set_var("HOME", "/home/testuser");
        let expanded = expand_home("~/documents/file.txt");
        assert_eq!(
            expanded,
            std::path::PathBuf::from("/home/testuser/documents/file.txt")
        );
    }

    #[test]
    fn expand_home_without_tilde() {
        let path = "/absolute/path/file.txt";
        assert_eq!(expand_home(path), std::path::PathBuf::from(path));
    }

    #[test]
    fn expand_home_relative_path() {
        let path = "relative/path/file.txt";
        assert_eq!(expand_home(path), std::path::PathBuf::from(path));
    }

    #[test]
    fn completed_engine_result_is_not_reformatted() {
        let expected = TestResult {
            success: false,
            message: "原生引擎错误".to_string(),
            latency_ms: None,
        };
        let returned = finish_outcome(Instant::now(), connection_test::Outcome::Complete(expected));
        assert!(!returned.success);
        assert_eq!(returned.message, "原生引擎错误");
        assert_eq!(returned.latency_ms, None);
    }

    #[test]
    fn standard_engine_error_is_preserved_and_timed() {
        let returned = finish_outcome(
            Instant::now(),
            connection_test::Outcome::Standard(Err("数据库错误".to_string())),
        );
        assert!(!returned.success);
        assert_eq!(returned.message, "数据库错误");
        assert!(returned.latency_ms.is_some());
    }
}
