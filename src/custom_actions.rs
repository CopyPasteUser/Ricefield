//! Thunar-compatible User Custom Actions (UCA) for file and folder context menus.
//!
//! Commands are tokenized into an explicit argv list and executed directly via
//! `std::process::Command` without invoking a shell, preventing filename-based
//! shell injection even for paths containing spaces, quotes or `$()` sequences.

use crate::file_view::CompiledGlob;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::Command,
    thread,
};

pub const MAX_CUSTOM_ACTIONS: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomAction {
    pub name: String,
    pub description: String,
    /// Program and arguments separated by whitespace (supports single/double quotes).
    /// Placeholders:
    /// - `%f` first selected absolute path
    /// - `%F` all selected absolute paths (each as its own argument)
    /// - `%n` first selected filename
    /// - `%N` all selected filenames (each as its own argument)
    /// - `%d` current directory absolute path
    pub command: String,
    /// Semicolon-separated glob patterns (e.g. `*.png;*.jpg`), or `*` / empty for all.
    pub pattern: String,
    pub on_files: bool,
    pub on_directories: bool,
    pub on_background: bool,
}

impl Default for CustomAction {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            command: String::new(),
            pattern: "*".to_owned(),
            on_files: true,
            on_directories: true,
            on_background: false,
        }
    }
}

impl CustomAction {
    pub fn is_valid(&self) -> bool {
        let name = self.name.trim();
        let command = self.command.trim();
        !name.is_empty()
            && name.len() <= 80
            && !command.is_empty()
            && command.len() <= 512
            && self.description.len() <= 200
            && self.pattern.len() <= 200
            && tokenize_command(command).is_some_and(|tokens| !tokens.is_empty())
    }

    pub fn matches_background(&self) -> bool {
        self.is_valid() && self.on_background
    }

    pub fn matches_selection(&self, entries: &[(&Path, bool)]) -> bool {
        if !self.is_valid() || entries.is_empty() {
            return false;
        }
        let globs = compile_patterns(&self.pattern);
        entries.iter().all(|(path, is_dir)| {
            let kind_ok = if *is_dir {
                self.on_directories
            } else {
                self.on_files
            };
            if !kind_ok {
                return false;
            }
            if globs.is_empty() {
                return true;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            globs.iter().any(|glob| glob.matches(&name))
        })
    }

    pub fn launch(&self, current_dir: &Path, selected: &[PathBuf]) -> io::Result<()> {
        let (program, args) =
            expand_argv(&self.command, current_dir, selected).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid custom action command syntax",
                )
            })?;
        let mut child = Command::new(&program)
            .args(&args)
            .current_dir(current_dir)
            .spawn()?;
        thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

fn compile_patterns(pattern: &str) -> Vec<CompiledGlob> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() || trimmed == "*" {
        return Vec::new();
    }
    trimmed
        .split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(CompiledGlob::new)
        .collect()
}

/// Split a command string into argv tokens supporting single and double quotes.
/// Rejects unmatched quotes rather than guessing.
pub fn tokenize_command(input: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut token_started = false;

    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            token_started = true;
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                current.push(ch);
            }
            continue;
        }
        if in_double {
            match ch {
                '"' => in_double = false,
                '\\' => escaped = true,
                _ => current.push(ch),
            }
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                token_started = true;
            }
            '"' => {
                in_double = true;
                token_started = true;
            }
            '\\' => {
                escaped = true;
                token_started = true;
            }
            c if c.is_whitespace() => {
                if token_started {
                    tokens.push(std::mem::take(&mut current));
                    token_started = false;
                }
            }
            _ => {
                current.push(ch);
                token_started = true;
            }
        }
    }
    if in_single || in_double || escaped {
        return None;
    }
    if token_started {
        tokens.push(current);
    }
    Some(tokens)
}

pub fn expand_argv(
    command: &str,
    current_dir: &Path,
    selected: &[PathBuf],
) -> Option<(OsString, Vec<OsString>)> {
    let tokens = tokenize_command(command)?;
    let mut iter = tokens.into_iter();
    let program = OsString::from(iter.next()?);
    let mut args = Vec::new();
    for token in iter {
        match token.as_str() {
            "%F" => {
                for path in selected {
                    args.push(path.as_os_str().to_os_string());
                }
            }
            "%N" => {
                for path in selected {
                    if let Some(name) = path.file_name() {
                        args.push(name.to_os_string());
                    }
                }
            }
            "%f" => {
                if let Some(first) = selected.first() {
                    args.push(first.as_os_str().to_os_string());
                }
            }
            "%n" => {
                if let Some(name) = selected.first().and_then(|p| p.file_name()) {
                    args.push(name.to_os_string());
                }
            }
            "%d" => {
                args.push(current_dir.as_os_str().to_os_string());
            }
            other => {
                let mut replaced = other.to_owned();
                if let Some(first) = selected.first() {
                    replaced = replaced.replace("%f", &first.to_string_lossy());
                    if let Some(name) = first.file_name() {
                        replaced = replaced.replace("%n", &name.to_string_lossy());
                    }
                }
                replaced = replaced.replace("%d", &current_dir.to_string_lossy());
                args.push(OsString::from(replaced));
            }
        }
    }
    Some((program, args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_quoted_commands_and_rejects_unclosed_quotes() {
        assert_eq!(
            tokenize_command("code --new-window \"%d\" %F"),
            Some(vec![
                "code".into(),
                "--new-window".into(),
                "%d".into(),
                "%F".into()
            ])
        );
        assert_eq!(tokenize_command("echo 'unterminated"), None);
    }

    #[test]
    fn expands_placeholders_as_literal_argv_without_shell_interpolation() {
        let dir = PathBuf::from("/tmp/work dir");
        let files = vec![
            PathBuf::from("/tmp/work dir/$(rm -rf /).txt"),
            PathBuf::from("/tmp/work dir/two.txt"),
        ];
        let (prog, args) = expand_argv("gedit %F", &dir, &files).unwrap();
        assert_eq!(prog, OsString::from("gedit"));
        assert_eq!(
            args,
            vec![
                OsString::from("/tmp/work dir/$(rm -rf /).txt"),
                OsString::from("/tmp/work dir/two.txt"),
            ]
        );
    }

    #[test]
    fn matches_patterns_and_entry_kinds() {
        let action = CustomAction {
            name: "Optimize PNG".into(),
            command: "optipng %F".into(),
            pattern: "*.png;*.jpg".into(),
            on_files: true,
            on_directories: false,
            on_background: false,
            ..CustomAction::default()
        };
        assert!(action.matches_selection(&[(Path::new("/a/photo.PNG"), false)]));
        assert!(!action.matches_selection(&[(Path::new("/a/readme.txt"), false)]));
        assert!(!action.matches_selection(&[(Path::new("/a/folder.png"), true)]));
    }
}
