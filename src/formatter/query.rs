use crate::util::basename;
use serde_json::Value;

/// Where a query was issued from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub namespace: Option<String>,
    pub name: Option<String>,
    pub file: Option<String>,
    pub line: Option<u32>,
}

/// Formats SQL statements and their bindings.
#[derive(Clone, Debug, Default)]
pub struct QueryFormatter;

/// Walks over SQL, yielding `(byte index, char, inside single quotes)`.
fn scan(sql: &str) -> Vec<(usize, char, bool)> {
    let mut out = Vec::with_capacity(sql.len());
    let mut in_quote = false;
    let mut escaped = false;
    for (i, c) in sql.char_indices() {
        if in_quote {
            out.push((i, c, true));
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '\'' {
                in_quote = false;
            }
        } else {
            if c == '\'' {
                in_quote = true;
            }
            out.push((i, c, c == '\''));
        }
    }
    out
}

impl QueryFormatter {
    /// Removes escaped placeholders and collapses whitespace around newlines.
    pub fn format_sql(&self, sql: &str) -> String {
        let chars = scan(sql);
        let mut out = String::with_capacity(sql.len());
        let mut i = 0;
        while i < chars.len() {
            let (_, c, quoted) = chars[i];
            if c == '?' && !quoted && chars.get(i + 1).is_some_and(|(_, n, q)| *n == '?' && !q) {
                i += 1;
            }
            out.push(c);
            i += 1;
        }
        out.split('\n')
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_owned()
    }

    /// Converts bindings to scalars that can be rendered into a statement.
    #[allow(clippy::only_used_in_recursion)]
    pub fn check_bindings(&self, bindings: &[Value]) -> Vec<Value> {
        bindings
            .iter()
            .map(|binding| match binding {
                Value::Array(items) => {
                    let inner: Vec<String> = self
                        .check_bindings(items)
                        .iter()
                        .map(scalar_to_string)
                        .collect();
                    Value::String(format!("[{}]", inner.join(",")))
                }
                Value::Object(_) => Value::String(binding.to_string()),
                other => other.clone(),
            })
            .collect()
    }

    /// Formats the origin of a query as `name:line`.
    pub fn format_source(&self, source: Option<&Source>, short: bool) -> String {
        let Some(source) = source else {
            return String::new();
        };
        let mut out = String::new();
        if !short {
            if let Some(ns) = source.namespace.as_deref().filter(|s| !s.is_empty()) {
                out.push_str(ns);
                out.push_str("::");
            }
        }
        if let Some(name) = source.name.as_deref().filter(|s| !s.is_empty()) {
            out.push_str(if short { basename(name) } else { name });
        } else if let Some(file) = source.file.as_deref().filter(|s| !s.is_empty()) {
            out.push_str(basename(file));
        } else {
            return String::new();
        }
        out.push(':');
        out.push_str(&source.line.unwrap_or(1).to_string());
        out
    }

    /// Replaces positional (`?`, `$1`) placeholders with the given bindings.
    pub fn format_sql_with_bindings(&self, sql: &str, bindings: &[Value]) -> String {
        let bindings: Vec<String> = self
            .check_bindings(bindings)
            .iter()
            .map(|b| self.render_binding(b))
            .collect();
        let chars = scan(sql);
        let mut out = String::with_capacity(sql.len() + 16 * bindings.len());
        let mut next = 0;
        let mut i = 0;
        while i < chars.len() {
            let (_, c, quoted) = chars[i];
            if quoted {
                out.push(c);
                i += 1;
                continue;
            }
            if c == '?' {
                // `??` is an escaped question mark
                if chars.get(i + 1).is_some_and(|(_, n, q)| *n == '?' && !q) {
                    out.push_str("??");
                    i += 2;
                    continue;
                }
                if let Some(binding) = bindings.get(next) {
                    out.push_str(binding);
                    next += 1;
                    i += 1;
                    continue;
                }
            } else if c == '$' {
                let digits: String = chars[i + 1..]
                    .iter()
                    .take_while(|(_, d, _)| d.is_ascii_digit())
                    .map(|(_, d, _)| *d)
                    .collect();
                let binding = digits
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|n| bindings.get(n));
                if let Some(binding) = binding {
                    out.push_str(binding);
                    i += 1 + digits.len();
                    continue;
                }
            }
            out.push(c);
            i += 1;
        }
        out
    }

    /// Replaces named (`:name`) placeholders with the given bindings.
    pub fn format_sql_with_named_bindings<K: AsRef<str>>(
        &self,
        sql: &str,
        bindings: &[(K, Value)],
    ) -> String {
        let values: Vec<Value> = bindings.iter().map(|(_, v)| v.clone()).collect();
        let rendered: Vec<String> = self
            .check_bindings(&values)
            .iter()
            .map(|b| self.render_binding(b))
            .collect();
        let names: Vec<&str> = bindings
            .iter()
            .map(|(k, _)| k.as_ref().trim_start_matches([':', '@', '$']))
            .collect();

        let chars = scan(sql);
        let mut out = String::with_capacity(sql.len() + 16 * bindings.len());
        let mut i = 0;
        while i < chars.len() {
            let (_, c, quoted) = chars[i];
            let prev_is_colon = i > 0 && chars[i - 1].1 == ':';
            if !quoted && matches!(c, ':' | '@') && !prev_is_colon {
                let ident: String = chars[i + 1..]
                    .iter()
                    .take_while(|(_, d, _)| d.is_ascii_alphanumeric() || *d == '_')
                    .map(|(_, d, _)| *d)
                    .collect();
                if let Some(pos) = names.iter().position(|n| *n == ident) {
                    out.push_str(&rendered[pos]);
                    i += 1 + ident.chars().count();
                    continue;
                }
            }
            out.push(c);
            i += 1;
        }
        out
    }

    fn render_binding(&self, binding: &Value) -> String {
        match binding {
            Value::Null => "NULL".into(),
            Value::Bool(true) => "TRUE".into(),
            Value::Bool(false) => "FALSE".into(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => self.quote(s),
            other => self.quote(&other.to_string()),
        }
    }

    /// Quotes a string for display inside a statement.
    pub fn quote(&self, value: &str) -> String {
        let mut out = String::with_capacity(value.len() + 2);
        out.push('\'');
        for c in value.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '\0' => out.push_str("\\0"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\'' => out.push_str("\\'"),
                '"' => out.push_str("\\\""),
                '\x1a' => out.push_str("\\Z"),
                c => out.push(c),
            }
        }
        out.push('\'');
        out
    }
}

fn scalar_to_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn replaces_named_params() {
        let f = QueryFormatter;
        let sql = "select *\n                from geral.exame_part ep\n                where ep.id_exame = :id_exame and \n                      ep.id_exame_situacao = :id_exame_situacao";
        let expected = "select *\n                from geral.exame_part ep\n                where ep.id_exame = 1 and \n                      ep.id_exame_situacao = 2";
        let params = [(":id_exame", json!(1)), (":id_exame_situacao", json!(2))];
        assert_eq!(f.format_sql_with_named_bindings(sql, &params), expected);
    }

    #[test]
    fn quotes_strings() {
        let f = QueryFormatter;
        let params = [(":id", json!(1)), (":name", json!("Barry"))];
        assert_eq!(
            f.format_sql_with_named_bindings(
                "select * from users where id = :id and name = :name",
                &params
            ),
            "select * from users where id = 1 and name = 'Barry'"
        );
    }

    #[test]
    fn back_reference_syntax_is_kept() {
        let f = QueryFormatter;
        let hash = "$2y$10$S3Y/kSsx8Z5BPtdd9.k3LOkbQ0egtsUHBT9EGQ.spxsmaEWbrxBW2";
        assert_eq!(
            f.format_sql_with_named_bindings(
                "UPDATE user SET password = :password",
                &[(":password", json!(hash))]
            ),
            format!("UPDATE user SET password = '{hash}'")
        );
    }

    #[test]
    fn question_mark_inside_binding_is_not_a_placeholder() {
        let f = QueryFormatter;
        assert_eq!(
            f.format_sql_with_bindings(
                "INSERT INTO questions SET question = ?, detail = ?",
                &[json!("Asking a question?"), json!("Asking for a friend")]
            ),
            "INSERT INTO questions SET question = 'Asking a question?', detail = 'Asking for a friend'"
        );
    }

    #[test]
    fn named_placeholder_inside_binding_is_not_replaced() {
        let f = QueryFormatter;
        let params = [
            (
                ":question",
                json!("Asking a question with a :string inside"),
            ),
            (":string", json!("Asking for a friend")),
        ];
        assert_eq!(
            f.format_sql_with_named_bindings("INSERT INTO questions SET question = :question, detail = :string", &params),
            "INSERT INTO questions SET question = 'Asking a question with a :string inside', detail = 'Asking for a friend'"
        );
    }

    #[test]
    fn null_and_bool_bindings() {
        let f = QueryFormatter;
        let sql = "UPDATE user SET login_failed_reason = :nullable_reason WHERE id = :id";
        assert_eq!(
            f.format_sql_with_named_bindings(
                sql,
                &[("id", json!(1234)), ("nullable_reason", json!(null))]
            ),
            "UPDATE user SET login_failed_reason = NULL WHERE id = 1234"
        );
        assert_eq!(
            f.format_sql_with_bindings("a = ? and b = ?", &[json!(true), json!(false)]),
            "a = TRUE and b = FALSE"
        );
    }

    #[test]
    fn repeated_and_prefixed_names() {
        let f = QueryFormatter;
        let params = [(":status", json!(1)), (":status_code", json!("x"))];
        assert_eq!(
            f.format_sql_with_named_bindings(
                "a = :status and b <> :status and c = :status_code and d = :other",
                &params
            ),
            "a = 1 and b <> 1 and c = 'x' and d = :other"
        );
    }

    #[test]
    fn placeholders_inside_literals_are_untouched() {
        let f = QueryFormatter;
        assert_eq!(
            f.format_sql_with_bindings("select '?' , 'it\\'s ?', ? ?? ?", &[json!(1), json!(2)]),
            "select '?' , 'it\\'s ?', 1 ?? 2"
        );
        assert_eq!(
            f.format_sql_with_named_bindings("select ':a', x::text, :a", &[("a", json!(5))]),
            "select ':a', x::text, 5"
        );
    }

    #[test]
    fn numbered_placeholders() {
        let f = QueryFormatter;
        assert_eq!(
            f.format_sql_with_bindings("select $2, $1, $9", &[json!("a"), json!(2)]),
            "select 2, 'a', $9"
        );
    }

    #[test]
    fn array_and_object_bindings() {
        let f = QueryFormatter;
        assert_eq!(
            f.format_sql_with_bindings("in ? and ?", &[json!([1, "a", [2]]), json!({"k": 1})]),
            "in '[1,a,[2]]' and '{\\\"k\\\":1}'"
        );
    }

    #[test]
    fn formats_sql() {
        let f = QueryFormatter;
        assert_eq!(
            f.format_sql("  select *  \n     from t \n where a ?? 'b ??'  "),
            "select *\nfrom t\nwhere a ? 'b ??'"
        );
    }

    #[test]
    fn formats_source() {
        let f = QueryFormatter;
        assert_eq!(f.format_source(None, false), "");
        let source = Source {
            namespace: Some("app".into()),
            name: Some("src/db/users.rs".into()),
            file: None,
            line: Some(7),
        };
        assert_eq!(
            f.format_source(Some(&source), false),
            "app::src/db/users.rs:7"
        );
        assert_eq!(f.format_source(Some(&source), true), "users.rs:7");
        let source = Source {
            file: Some("/a/b/c.rs".into()),
            ..Default::default()
        };
        assert_eq!(f.format_source(Some(&source), true), "c.rs:1");
        assert_eq!(f.format_source(Some(&Source::default()), true), "");
    }
}
