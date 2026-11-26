use std::fmt;

/// A DeepL API authentication key.
///
/// Redacts itself in both `Debug` and `Display` so it can never leak into logs,
/// panic messages, or error output — even if an enclosing type derives `Debug`.
#[derive(Clone)]
pub(crate) struct AuthKey(String);

impl AuthKey {
    /// The key with surrounding whitespace removed; `None` if nothing is left.
    pub(crate) fn new(key: &str) -> Option<Self> {
        let key = key.trim();
        (!key.is_empty()).then(|| Self(key.to_string()))
    }

    pub(crate) fn is_free(&self) -> bool {
        is_free_account_auth_key(&self.0)
    }

    /// The `Authorization` header value (`DeepL-Auth-Key <key>`).
    pub(crate) fn header_value(&self) -> String {
        format!("DeepL-Auth-Key {}", self.0)
    }
}

/// Whether `auth_key` is a DeepL API Free key (it ends with `:fx`, ignoring
/// surrounding whitespace, as the client does).
///
/// ```
/// assert!(deepl::is_free_account_auth_key("0000-0000:fx"));
/// assert!(!deepl::is_free_account_auth_key("0000-0000"));
/// ```
#[must_use]
pub fn is_free_account_auth_key(auth_key: &str) -> bool {
    auth_key.trim().ends_with(":fx")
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
        let k = AuthKey::new("super-secret-key:fx").unwrap();
        assert_eq!(format!("{k:?}"), "AuthKey(<redacted>)");
        assert_eq!(format!("{k}"), "<redacted>");
        assert!(!format!("{k:?} {k}").contains("super-secret"));
    }

    #[test]
    fn trims_and_rejects_empty_keys() {
        assert!(AuthKey::new(" \t\n").is_none());
        let k = AuthKey::new("  abc:fx \n").unwrap();
        assert_eq!(k.header_value(), "DeepL-Auth-Key abc:fx");
        assert!(k.is_free());
    }
}
