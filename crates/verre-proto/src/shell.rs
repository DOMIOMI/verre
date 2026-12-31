//! The command in what an agent asked a shell to run, for what clients show and the core searches.

/// Agents often run commands through a shell wrapper; show the command the user cares about.
pub fn unwrap_shell(command: &str) -> String {
    let trimmed = command.trim();
    let (program, rest) = match trimmed.strip_prefix('"') {
        Some(quoted) => match quoted.split_once('"') {
            Some((program, rest)) => (program, rest),
            None => return command.to_owned(),
        },
        None => match trimmed.split_once(char::is_whitespace) {
            Some((program, rest)) => (program, rest),
            None => return command.to_owned(),
        },
    };
    let name = program
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(program)
        .to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    if !matches!(name, "pwsh" | "powershell" | "bash" | "sh" | "zsh" | "cmd") {
        return command.to_owned();
    }
    let mut rest = rest.trim_start();
    loop {
        let Some((flag, after)) = rest.split_once(char::is_whitespace) else {
            return command.to_owned();
        };
        let lower = flag.to_ascii_lowercase();
        match lower.as_str() {
            "-noprofile" | "-nologo" | "-noninteractive" => rest = after.trim_start(),
            "-command" | "-c" | "-lc" | "/c" => {
                let inner = after.trim();
                let quote = inner.chars().next();
                return match quote {
                    Some(q @ ('"' | '\'')) if inner.len() > 1 && inner.ends_with(q) => {
                        inner[1..inner.len() - 1].to_owned()
                    }
                    _ => inner.to_owned(),
                };
            }
            _ => return command.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwraps_shells() {
        assert_eq!(
            unwrap_shell(
                r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoProfile -Command 'git status'"#
            ),
            "git status"
        );
        assert_eq!(unwrap_shell("bash -lc \"ls -la\""), "ls -la");
        assert_eq!(unwrap_shell("cargo test -c x"), "cargo test -c x");
    }
}
