use std::path::Path;

use snafu::Snafu;

#[derive(Debug, Snafu)]
pub enum MultiplexerError {
    #[snafu(display("Multiplexer {name} must include {{script}} or {{script_sh}}"))]
    MissingScriptPlaceholder { name: String },

    #[snafu(display("Multiplexer {name} must include {{env_kv}} or {{env_kv_sh}}"))]
    MissingEnvPlaceholder { name: String },

    #[snafu(display(
        "Multiplexer {name} arg {arg:?} uses {{env_kv}} with extra text; use it as a standalone arg"
    ))]
    EnvKvInline { name: String, arg: &'static str },

    #[snafu(display("Multiplexer {name} arg {arg:?} has unsupported placeholders"))]
    UnsupportedPlaceholder { name: String, arg: &'static str },
}

pub type MultiplexerResult<T> = Result<T, MultiplexerError>;

#[derive(Debug, Clone, Copy)]
pub struct CommandTemplate {
    pub program: &'static str,
    pub args: &'static [&'static str],
}

#[derive(Debug, Clone, Copy)]
pub struct MultiplexerConfig {
    float: CommandTemplate,
    new_window: CommandTemplate,
}

#[derive(Debug)]
pub struct CommandTemplateVars<'a> {
    pub script: &'a str,
    pub env: Vec<(String, String)>,
    pub server_id: u32,
    pub window_id: u64,
    pub log_path: &'a Path,
}

#[derive(Debug)]
pub struct RenderedCommand {
    pub program: &'static str,
    pub args: Vec<String>,
}

impl MultiplexerConfig {
    pub fn new(float: CommandTemplate, new_window: CommandTemplate) -> MultiplexerResult<Self> {
        float.validate("float")?;
        new_window.validate("new_window")?;
        Ok(Self { float, new_window })
    }

    pub fn validate(&self) -> MultiplexerResult<()> {
        self.float.validate("float")?;
        self.new_window.validate("new_window")?;
        Ok(())
    }

    pub fn render_float(
        &self,
        vars: &CommandTemplateVars<'_>,
    ) -> MultiplexerResult<RenderedCommand> {
        self.float.render("float", vars)
    }

    pub fn render_new_window(
        &self,
        vars: &CommandTemplateVars<'_>,
    ) -> MultiplexerResult<RenderedCommand> {
        self.new_window.render("new_window", vars)
    }
}

impl CommandTemplate {
    pub fn render(
        &self,
        name: &str,
        vars: &CommandTemplateVars<'_>,
    ) -> MultiplexerResult<RenderedCommand> {
        self.validate(name)?;

        let env_kv_args = env_kv_args(&vars.env);
        let env_kv_sh = env_kv_sh(&vars.env);
        let script_sh = shell_escape(vars.script);

        let mut args = Vec::new();
        for arg in self.args {
            if arg.contains('{') && !has_known_placeholder(arg) {
                return Err(MultiplexerError::UnsupportedPlaceholder {
                    name: name.to_string(),
                    arg,
                });
            }
            if *arg == "{env_kv}" {
                args.extend(env_kv_args.iter().cloned());
                continue;
            }

            let mut expanded = arg.to_string();
            if expanded.contains("{env_kv}") {
                return Err(MultiplexerError::EnvKvInline { name: name.to_string(), arg });
            }

            expanded = expanded.replace("{script}", vars.script);
            expanded = expanded.replace("{script_sh}", &script_sh);
            expanded = expanded.replace("{env_kv_sh}", &env_kv_sh);
            expanded = expanded.replace("{server_id}", &vars.server_id.to_string());
            expanded = expanded.replace("{window_id}", &vars.window_id.to_string());
            expanded = expanded.replace("{log_path}", &vars.log_path.display().to_string());

            args.push(expanded);
        }

        Ok(RenderedCommand { program: self.program, args })
    }

    fn validate(&self, name: &str) -> MultiplexerResult<()> {
        let has_script =
            self.args.iter().any(|arg| arg.contains("{script}") || arg.contains("{script_sh}"));
        let has_env =
            self.args.iter().any(|arg| arg.contains("{env_kv}") || arg.contains("{env_kv_sh}"));

        if !has_script {
            return Err(MultiplexerError::MissingScriptPlaceholder { name: name.to_string() });
        }
        if !has_env {
            return Err(MultiplexerError::MissingEnvPlaceholder { name: name.to_string() });
        }

        Ok(())
    }
}

fn env_kv_args(env: &[(String, String)]) -> Vec<String> {
    env.iter().map(|(k, v)| format!("{k}={v}")).collect()
}

fn env_kv_sh(env: &[(String, String)]) -> String {
    env.iter().map(|(k, v)| format!("{k}={}", shell_escape(v))).collect::<Vec<_>>().join(" ")
}

fn shell_escape(input: &str) -> String {
    let mut escaped = String::from("'");
    for ch in input.chars() {
        if ch == '\'' {
            escaped.push_str("'\"'\"'");
        } else {
            escaped.push(ch);
        }
    }
    escaped.push('\'');
    escaped
}

fn has_known_placeholder(arg: &str) -> bool {
    arg.contains("{script}")
        || arg.contains("{script_sh}")
        || arg.contains("{env_kv}")
        || arg.contains("{env_kv_sh}")
        || arg.contains("{server_id}")
        || arg.contains("{window_id}")
        || arg.contains("{log_path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(script: &str, env: Vec<(String, String)>) -> CommandTemplateVars<'_> {
        CommandTemplateVars {
            script,
            env,
            server_id: 7,
            window_id: 42,
            log_path: Path::new("/tmp/keydo.log"),
        }
    }

    #[test]
    fn validate_requires_script_and_env() {
        let template = CommandTemplate { program: "zellij", args: &["run"] };
        let err = template.render("float", &vars("echo hi", vec![])).unwrap_err();
        assert!(err.to_string().contains("script"));

        let template = CommandTemplate { program: "zellij", args: &["run", "{script}"] };
        let err = template.render("float", &vars("echo hi", vec![])).unwrap_err();
        assert!(err.to_string().contains("env_kv"));
    }

    #[test]
    fn render_expands_env_kv_as_args() {
        let template = CommandTemplate {
            program: "zellij",
            args: &["run", "env", "{env_kv}", "bash", "-c", "{script}"],
        };
        let vars = vars("echo hi", vec![("A".into(), "1".into()), ("B".into(), "two".into())]);
        let rendered = template.render("float", &vars).unwrap();
        assert_eq!(rendered.args, vec!["run", "env", "A=1", "B=two", "bash", "-c", "echo hi"]);
    }

    #[test]
    fn render_rejects_env_kv_inlined() {
        let template = CommandTemplate {
            program: "zellij",
            args: &["run", "env", "--foo={env_kv}", "bash", "-c", "{script}"],
        };
        let vars = vars("echo hi", vec![("A".into(), "1".into())]);
        let err = template.render("float", &vars).unwrap_err();
        assert!(err.to_string().contains("standalone"));
    }

    #[test]
    fn render_expands_script_sh() {
        let template = CommandTemplate {
            program: "tmux",
            args: &["display-popup", "-E", "env {env_kv_sh} bash -c {script_sh}"],
        };
        let vars = vars("echo 'hi'", vec![("A".into(), "1".into())]);
        let rendered = template.render("float", &vars).unwrap();
        assert!(rendered.args[2].contains("bash -c 'echo '\"'\"'hi'\"'\"''"));
    }

    #[test]
    fn render_replaces_ids_and_log_path() {
        let template = CommandTemplate {
            program: "cmd",
            args: &[
                "--server",
                "{server_id}",
                "--window",
                "{window_id}",
                "--log",
                "{log_path}",
                "env",
                "{env_kv}",
                "bash",
                "-c",
                "{script}",
            ],
        };
        let vars = vars("echo hi", vec![("A".into(), "1".into())]);
        let rendered = template.render("float", &vars).unwrap();
        assert_eq!(
            rendered.args,
            vec![
                "--server",
                "7",
                "--window",
                "42",
                "--log",
                "/tmp/keydo.log",
                "env",
                "A=1",
                "bash",
                "-c",
                "echo hi"
            ]
        );
    }
}
