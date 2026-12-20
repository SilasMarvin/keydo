use snafu::Snafu;

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum MultiplexerError {
    #[snafu(display("Multiplexer {name} must include {{script}} or {{script_sh}}"))]
    #[non_exhaustive]
    MissingScriptPlaceholder { name: String },
}

pub type MultiplexerResult<T> = Result<T, MultiplexerError>;

// Placeholders in `args`; any other braces are literal:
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

    pub fn render_float(&self, vars: &CommandTemplateVars<'_>) -> RenderedCommand {
        self.float.render(vars)
    }

    pub fn render_new_window(&self, vars: &CommandTemplateVars<'_>) -> RenderedCommand {
        self.new_window.render(vars)
    }
}

impl CommandTemplate {
    fn render(&self, vars: &CommandTemplateVars<'_>) -> RenderedCommand {
        let script_sh = shell_escape(vars.script);
        let args = self
            .args
            .iter()
            .map(|arg| {
                let mut expanded = String::with_capacity(arg.len());
                let mut rest = *arg;
                while let Some((start, placeholder)) = next_placeholder(rest) {
                    expanded.push_str(&rest[..start]);
                    expanded.push_str(match placeholder {
                        Placeholder::Script => vars.script,
                        Placeholder::ScriptSh => &script_sh,
                    });
                    rest = &rest[start + placeholder.token().len()..];
                }
                expanded.push_str(rest);
                expanded
            })
            .collect();

        RenderedCommand { program: self.program, args }
    }

    fn validate(&self, name: &str) -> MultiplexerResult<()> {
        if !self.args.iter().any(|arg| next_placeholder(arg).is_some()) {
            return Err(MultiplexerError::MissingScriptPlaceholder { name: name.to_string() });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
enum Placeholder {
    Script,
    ScriptSh,
}

impl Placeholder {
    const ALL: [Self; 2] = [Self::Script, Self::ScriptSh];

    fn token(self) -> &'static str {
        match self {
            Self::Script => "{script}",
            Self::ScriptSh => "{script_sh}",
        }
    }
}

fn next_placeholder(input: &str) -> Option<(usize, Placeholder)> {
    Placeholder::ALL
        .into_iter()
        .filter_map(|placeholder| input.find(placeholder.token()).map(|start| (start, placeholder)))
        .min_by_key(|(start, _)| *start)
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

#[cfg(test)]
mod tests;
