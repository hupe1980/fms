//! Who may call: a bearer token compared by digest in constant time, and the person an
//! authenticating proxy names in a header.
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// A token, kept as its SHA-256 digest.
#[derive(Clone)]
pub struct Token([u8; 32]);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(***)")
    }
}

impl Token {
    /// The token `value`.
    pub fn new(value: &str) -> Token {
        Token(Sha256::digest(value.as_bytes()).into())
    }

    /// Whether `candidate` is the token. The digests are compared in constant time, so neither
    /// the length nor a prefix of the token leaks through timing.
    pub fn matches(&self, candidate: &str) -> bool {
        bool::from(self.0.ct_eq(&Sha256::digest(candidate.as_bytes())))
    }
}

/// The longest name an identity header may carry, in bytes.
pub const MAX_NAME: usize = 128;

/// The person an identity header names: printable, not blank, at most [`MAX_NAME`] bytes, trimmed.
pub fn person(value: &str) -> Option<String> {
    let name = value.trim();
    (!name.is_empty() && value.len() <= MAX_NAME && !value.chars().any(char::is_control)).then(|| name.to_owned())
}

/// `value` as a logfmt value: bare, or quoted when it holds a space, a quote or `=`.
pub fn logfmt(value: &str) -> String {
    if value.contains(|c: char| c.is_whitespace() || c == '"' || c == '=') { serde_json::Value::from(value).to_string() } else { value.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_and_names() {
        let t = Token::new("s3cret");
        assert!(t.matches("s3cret") && !t.matches("s3creT") && !t.matches("") && !t.matches("s3cret "));
        assert_eq!(format!("{t:?}"), "Token(***)");
        assert_eq!(person(" jana.schulz "), Some("jana.schulz".into()));
        for bad in ["", "  ", "a\nb", &"x".repeat(MAX_NAME + 1)] {
            assert_eq!(person(bad), None, "{bad:?}");
        }
        assert_eq!((logfmt("jana"), logfmt("Jana Schulz")), ("jana".into(), "\"Jana Schulz\"".into()));
    }
}
