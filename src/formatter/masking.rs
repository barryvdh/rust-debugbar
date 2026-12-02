use crate::util::fnmatch;
use serde_json::Value;

/// Keys that are always treated as sensitive when they appear anywhere in a key name.
pub const SENSITIVE_KEYS: [&str; 4] = ["password", "secret", "token", "authorization"];

/// Hides the values of sensitive keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MaskedKeys {
    keys: Vec<String>,
}

impl MaskedKeys {
    /// Adds keys to mask. Keys are case-insensitive and may contain glob wildcards.
    pub fn add<I, S>(&mut self, keys: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for key in keys {
            let key = key.as_ref().to_lowercase();
            if !self.keys.contains(&key) {
                self.keys.push(key);
            }
        }
    }

    pub fn is_masked(&self, key: &str) -> bool {
        let key = key.to_lowercase();
        if key == "phpdebugbar_stack_data" {
            return true;
        }
        if self
            .keys
            .iter()
            .any(|k| *k == key || (k.contains(['*', '?', '[', ']']) && fnmatch(k, &key)))
        {
            return true;
        }
        SENSITIVE_KEYS.iter().any(|needle| key.contains(needle))
    }

    /// Masks a single value, keeping a hint of longer strings.
    pub fn mask_value(value: &Value) -> Value {
        let Value::String(s) = value else {
            return Value::String("***".into());
        };
        let chars: Vec<char> = s.chars().collect();
        let n = chars.len();
        let masked = if n > 9 {
            let head: String = chars[..2].iter().collect();
            let tail: String = chars[n - 2..].iter().collect();
            format!("{head}***{tail}")
        } else if n > 5 {
            let head: String = chars[..2].iter().collect();
            format!("{head}***")
        } else {
            "*".repeat(n)
        };
        Value::String(masked)
    }

    /// Recursively masks sensitive keys in objects. Nested keys can be addressed
    /// with dot notation (`parent.child`).
    pub fn hide(&self, data: &Value) -> Value {
        self.hide_inner(data, None)
    }

    fn hide_inner(&self, data: &Value, prefix: Option<&str>) -> Value {
        match data {
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, value)| {
                        let prefixed = prefix.map(|p| format!("{p}.{key}"));
                        let masked = self.is_masked(key)
                            || prefixed.as_deref().is_some_and(|p| self.is_masked(p));
                        let value = if masked {
                            Self::mask_value(value)
                        } else {
                            self.hide_inner(value, Some(prefixed.as_deref().unwrap_or(key)))
                        };
                        (key.clone(), value)
                    })
                    .collect(),
            ),
            Value::Array(items) => {
                Value::Array(items.iter().map(|v| self.hide_inner(v, prefix)).collect())
            }
            other => other.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn masks_values() {
        assert_eq!(MaskedKeys::mask_value(&json!("abc")), json!("***"));
        assert_eq!(MaskedKeys::mask_value(&json!("abcdefg")), json!("ab***"));
        assert_eq!(
            MaskedKeys::mask_value(&json!("abcdefghijk")),
            json!("ab***jk")
        );
        assert_eq!(MaskedKeys::mask_value(&json!(123)), json!("***"));
    }

    #[test]
    fn hides_sensitive_and_configured_keys() {
        let mut masked = MaskedKeys::default();
        masked.add(["API_KEY", "db.*", "user.email"]);
        let data = json!({
            "name": "x",
            "user_password": "hunter2hunter2",
            "api_key": "abcdef",
            "db": {"host": "localhost", "nested": {"a": 1}},
            "user": {"email": "a@b.c", "name": "n"},
            "list": [{"token": "t"}],
        });
        assert_eq!(
            masked.hide(&data),
            json!({
                "name": "x",
                "user_password": "hu***r2",
                "api_key": "ab***",
                "db": {"host": "lo***", "nested": "***"},
                "user": {"email": "*****", "name": "n"},
                "list": [{"token": "*"}],
            })
        );
    }
}
