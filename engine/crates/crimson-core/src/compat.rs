//! Read state and environment values created before Crimson's rename.

use std::{ffi::OsString, io, path::PathBuf};

pub const PORTABLE_PRECOMPILE_MARKER: &str = ".scarlett-portable-precompile";
pub const PORTABLE_WARM_MARKER: &str = ".scarlett-portable-warm";
pub const PORTABLE_LOCAL_MARKER: &str = ".scarlett-portable-local";
pub const OLD_PROMPTS: &str = "scarlett-pc-action-prompts";
pub const OLD_STREAMLINE: &str = "victory-nvidia-fg-runtime";
pub const OLD_PORTABLE_DATA: &str = "victory-scarlett";
pub const OLD_PORTABLE_CACHE: &str = "victory-scarlett-optimized";
pub const OLD_APPDATA: &str = "victory";

pub fn existing_dir(primary: PathBuf, former: impl IntoIterator<Item = PathBuf>) -> PathBuf {
    if primary.is_dir() {
        return primary;
    }
    former.into_iter().find(|path| path.is_dir()).unwrap_or(primary)
}

pub fn renamed_variable(name: &str) -> Option<String> {
    let (prefix, suffix) = name.split_at_checked(8)?;
    if prefix.eq_ignore_ascii_case("VICTORY_") {
        return Some(format!("CRIMSON_{suffix}"));
    }
    name.eq_ignore_ascii_case("SCARLETT_PROMPT_INVENTORY")
        .then(|| "CRIMSON_PROMPT_INVENTORY".to_owned())
}

/// Normalize before any configuration, logging, or graphics worker reads the environment.
pub fn apply_environment() -> io::Result<()> {
    let aliases: Vec<(String, OsString)> = std::env::vars_os()
        .filter_map(|(key, value)| Some((renamed_variable(key.to_str()?)?, value)))
        .filter(|(key, _)| std::env::var_os(key).is_none())
        .collect();
    #[cfg(windows)]
    for (key, value) in aliases {
        // SAFETY: setting process environment variables is safe on Windows.
        unsafe { std::env::set_var(key, value) };
    }
    #[cfg(unix)]
    if !aliases.is_empty() {
        use std::os::unix::process::CommandExt;
        return Err(std::process::Command::new(std::env::current_exe()?)
            .args(std::env::args_os().skip(1))
            .envs(aliases)
            .exec());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_old_names_without_remapping_current_names() {
        assert_eq!(renamed_variable("VICTORY_CACHE_DIR").as_deref(), Some("CRIMSON_CACHE_DIR"));
        assert_eq!(renamed_variable("SCARLETT_PROMPT_INVENTORY").as_deref(), Some("CRIMSON_PROMPT_INVENTORY"));
        assert_eq!(renamed_variable("CRIMSON_CACHE_DIR"), None);
        assert_eq!(renamed_variable("PATH"), None);
    }
}
