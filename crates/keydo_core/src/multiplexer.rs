use snafu::Snafu;

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum MultiplexerError {
    #[snafu(display("Multiplexer {name} must include {{script}} or {{script_sh}}"))]
    #[non_exhaustive]
    MissingScriptPlaceholder { name: String },

    #[snafu(display("Multiplexer {name} arg {arg:?} has unsupported placeholders"))]
    #[non_exhaustive]
    UnsupportedPlaceholder { name: String, arg: &'static str },
}

pub type MultiplexerResult<T> = Result<T, MultiplexerError>;

// Supported placeholders in `args`:
// - `{script}`: raw script contents inserted directly into the arg.
// - `{script_sh}`: shell-escaped script, safe to pass as a single shell argument.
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
    /// Raw script contents inserted directly into the template.
    pub script: &'a str,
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

        let script_sh = shell_escape(vars.script);

        let mut args = Vec::new();
        for arg in self.args {
            if arg.contains('{') && !has_known_placeholder(arg) {
                return Err(MultiplexerError::UnsupportedPlaceholder {
                    name: name.to_string(),
                    arg,
                });
            }
            let mut expanded = arg.to_string();

            expanded = expanded.replace("{script}", vars.script);
            expanded = expanded.replace("{script_sh}", &script_sh);

            args.push(expanded);
        }

        Ok(RenderedCommand { program: self.program, args })
    }

    fn validate(&self, name: &str) -> MultiplexerResult<()> {
        let has_script =
            self.args.iter().any(|arg| arg.contains("{script}") || arg.contains("{script_sh}"));

        if !has_script {
            return Err(MultiplexerError::MissingScriptPlaceholder { name: name.to_string() });
        }

        Ok(())
    }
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
    arg.contains("{script}") || arg.contains("{script_sh}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(script: &str) -> CommandTemplateVars<'_> {
        CommandTemplateVars { script }
    }

    #[test]
    fn render_expands_script_sh() {
        let template = CommandTemplate {
            program: "tmux",
            args: &["display-popup", "-E", "bash -c {script_sh}"],
        };
        let vars = vars("echo 'hi'");
        let rendered = template.render("float", &vars).unwrap();
        assert!(rendered.args[2].contains("bash -c 'echo '\"'\"'hi'\"'\"''"));
    }

    #[test]
    fn render_rejects_unsupported_placeholders() {
        let vars = vars("echo hi");
        let template = CommandTemplate { program: "zellij", args: &["run", "{script}", "{nope}"] };
        let err = template.render("float", &vars).unwrap_err();
        assert!(matches!(err, MultiplexerError::UnsupportedPlaceholder { .. }));
    }

    #[test]
    fn render_supports_multiple_placeholders() {
        let vars = vars("echo hi");
        let template =
            CommandTemplate { program: "zellij", args: &["run", "{script}", "{script_sh}"] };
        let rendered = template.render("float", &vars).unwrap();
        assert_eq!(rendered.args, vec!["run", "echo hi", "'echo hi'"]);
    }

    #[test]
    fn validate_requires_script() {
        let template = CommandTemplate { program: "zellij", args: &["run"] };
        let err = template.render("float", &vars("echo hi")).unwrap_err();
        assert!(err.to_string().contains("script"));
    }
}
