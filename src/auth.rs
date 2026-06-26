use std::fmt;

/// A DeepL API authentication key.
///
/// Redacts itself in both `Debug` and `Display` so it can never leak into logs,
/// panic messages, or error output — even if an enclosing type derives `Debug`.
#[derive(Clone)]
pub(crate) struct AuthKey(String);

impl AuthKey {
    pub(crate) fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    /// DeepL Free-tier keys carry a `:fx` suffix.
    pub(crate) fn is_free(&self) -> bool {
        self.0.trim_end().ends_with(":fx")
    }

    /// The `Authorization` header value (`DeepL-Auth-Key <key>`).
    pub(crate) fn header_value(&self) -> String {
        format!("DeepL-Auth-Key {}", self.0)
    }
}

impl fmt::Debug for AuthKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuthKey(<redacted>)")
    }
}

impl fmt::Display for AuthKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_in_debug_and_display() {
        let k = AuthKey::new("super-secret-key:fx");
        assert_eq!(format!("{k:?}"), "AuthKey(<redacted>)");
        assert_eq!(format!("{k}"), "<redacted>");
        assert!(!format!("{k:?} {k}").contains("super-secret"));
    }

    #[test]
    fn detects_free_key() {
        assert!(AuthKey::new("abc-123:fx").is_free());
        assert!(!AuthKey::new("abc-123").is_free());
    }
}
