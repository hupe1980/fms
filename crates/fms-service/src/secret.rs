//! Secrets from the environment: `NAME`, or a file named by `NAME_FILE` (a mounted Kubernetes
//! or Docker secret). A [`Secret`] never shows its value in `Debug` or `Display`, so a log
//! line or an error cannot carry it.
use std::fmt;

/// A secret value. Read it with [`Secret::expose`], at the one place that needs it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Wrap `value`.
    pub fn new(value: impl Into<String>) -> Self {
        Secret(value.into())
    }

    /// The value.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

/// The secret `name`, from the variable `name` or from the file `name_FILE` names, trimmed.
/// `None` when neither is set or the value is blank. Both set, or a file that cannot be
/// read, is an error naming the variables, never the value.
pub fn secret(name: &str) -> Result<Option<Secret>, String> {
    from(name, |var| std::env::var(var).ok())
}

/// [`secret`] over any lookup, for tests and for configuration that is not the environment.
pub fn from(name: &str, var: impl Fn(&str) -> Option<String>) -> Result<Option<Secret>, String> {
    let file_var = format!("{name}_FILE");
    let value = match (var(name), var(&file_var)) {
        (Some(_), Some(_)) => return Err(format!("set {name} or {file_var}, not both")),
        (Some(v), None) => v,
        (None, Some(path)) => std::fs::read_to_string(path.trim()).map_err(|e| format!("{file_var}: {e}"))?,
        (None, None) => return Ok(None),
    };
    let value = value.trim();
    Ok((!value.is_empty()).then(|| Secret(value.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn a_secret_comes_from_the_variable_or_its_file_never_both_and_never_shows() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("token");
        std::fs::write(&file, "from-file\n")?;
        let env = |pairs: &[(&str, &str)]| -> HashMap<String, String> { pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect() };
        let path = file.display().to_string();
        let read = |e: HashMap<String, String>| from("T", move |k| e.get(k).cloned());
        assert_eq!(read(env(&[("T", " direct ")]))?.map(|s| s.expose().to_owned()), Some("direct".into()));
        assert_eq!(read(env(&[("T_FILE", &path)]))?.map(|s| s.expose().to_owned()), Some("from-file".into()));
        assert_eq!(read(env(&[("T", "  ")]))?, None);
        assert_eq!(read(env(&[]))?, None);
        let both = read(env(&[("T", "direct"), ("T_FILE", &path)])).err().unwrap_or_default();
        assert!(both.contains("T or T_FILE") && !both.contains("direct"), "{both}");
        assert!(read(env(&[("T_FILE", "/no/such/file")])).is_err());
        let s = Secret::new("hunter2");
        assert_eq!((format!("{s:?}"), format!("{s}")), ("Secret(***)".into(), "***".into()));
        Ok(())
    }
}
