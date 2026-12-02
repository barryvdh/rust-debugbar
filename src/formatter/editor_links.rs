use crate::util::{basename, raw_url_encode};
use serde_json::{json, Value};

/// Builds links that open source files in an editor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditorLinks {
    template: String,
    ajax: bool,
    replacements: Vec<(String, String)>,
}

/// Link templates for well-known editors. `%f` is the file, `%l` the line.
pub const EDITOR_TEMPLATES: &[(&str, &str)] = &[
    ("sublime", "subl://open?url=file://%f&line=%l"),
    ("textmate", "txmt://open?url=file://%f&line=%l"),
    ("emacs", "emacs://open?url=file://%f&line=%l"),
    ("macvim", "mvim://open/?url=file://%f&line=%l"),
    ("codelite", "codelite://open?file=%f&line=%l"),
    ("phpstorm", "phpstorm://open?file=%f&line=%l"),
    ("rustrover", "rustrover://open?file=%f&line=%l"),
    ("idea", "idea://open?file=%f&line=%l"),
    (
        "idea-remote",
        "javascript:(()=>{let r=new XMLHttpRequest;r.open('get','http://localhost:63342/api/file/?file=%f&line=%l');r.send();})()",
    ),
    ("vscode", "vscode://file/%f:%l"),
    ("vscode-insiders", "vscode-insiders://file/%f:%l"),
    ("vscode-remote", "vscode://vscode-remote/%f:%l"),
    ("vscode-insiders-remote", "vscode-insiders://vscode-remote/%f:%l"),
    ("vscodium", "vscodium://file/%f:%l"),
    ("nova", "nova://open?path=%f&line=%l"),
    ("xdebug", "xdebug://%f@%l"),
    ("atom", "atom://core/open/file?filename=%f&line=%l"),
    ("espresso", "x-espresso://open?filepath=%f&lines=%l"),
    ("netbeans", "netbeans://open/?f=%f:%l"),
    ("cursor", "cursor://file/%f:%l"),
    ("cursor-remote", "cursor://vscode-remote/%f:%l"),
    ("windsurf", "windsurf://file/%f:%l"),
    ("zed", "zed://file/%f:%l"),
    ("antigravity", "antigravity://file/%f:%l"),
];

impl EditorLinks {
    /// Selects a known editor by name (e.g. `vscode`). Unknown names are ignored.
    pub fn set_editor(&mut self, editor: &str) -> bool {
        match EDITOR_TEMPLATES.iter().find(|(name, _)| *name == editor) {
            Some((_, template)) => {
                self.set_template(template, false);
                true
            }
            None => false,
        }
    }

    /// Sets a custom link template. `%f` is replaced by the file, `%l` by the line.
    pub fn set_template(&mut self, template: &str, use_ajax: bool) {
        self.template = template.to_owned();
        self.ajax = use_ajax;
    }

    pub fn template(&self) -> &str {
        &self.template
    }

    pub fn is_enabled(&self) -> bool {
        !self.template.is_empty()
    }

    /// Maps paths on the server to local paths, e.g. `/var/www/` to `/home/me/project/`.
    pub fn set_replacements(&mut self, replacements: Vec<(String, String)>) {
        self.replacements = replacements;
    }

    pub fn add_replacement(
        &mut self,
        server_path: impl Into<String>,
        replacement: impl Into<String>,
    ) {
        let server_path = server_path.into();
        self.replacements.retain(|(path, _)| *path != server_path);
        self.replacements.push((server_path, replacement.into()));
    }

    pub fn replacements(&self) -> &[(String, String)] {
        &self.replacements
    }

    fn resolve(file: &str) -> String {
        std::fs::canonicalize(file)
            .ok()
            .and_then(|p| p.to_str().map(str::to_owned))
            .unwrap_or_else(|| file.to_owned())
    }

    /// Shortens a file path by removing the configured server path prefix.
    pub fn normalize_file_path(&self, file: &str) -> String {
        if file.is_empty() {
            return String::new();
        }
        let mut file = Self::resolve(file);
        if let Some((path, _)) = self
            .replacements
            .iter()
            .find(|(path, _)| file.starts_with(path.as_str()))
        {
            file = file[path.len()..].to_owned();
        }
        file.replace('\\', "/").trim_start_matches('/').to_owned()
    }

    /// Builds the link data for a file, or `None` when no editor is configured.
    pub fn link(&self, file: &str, line: Option<u32>) -> Option<Value> {
        if file.is_empty() || self.template.is_empty() {
            return None;
        }
        let mut file = Self::resolve(file);
        let mut normalized = None;
        if let Some((path, replacement)) = self
            .replacements
            .iter()
            .find(|(path, _)| file.starts_with(path.as_str()))
        {
            let rest = file[path.len()..].to_owned();
            file = format!("{replacement}{rest}");
            normalized = Some(rest);
        }
        let line_str = line.filter(|l| *l > 0).map(|l| l.to_string());
        let url = self
            .template
            .replace("%f", &raw_url_encode(&file.replace('\\', "/")))
            .replace("%l", line_str.as_deref().unwrap_or("1"));
        let mut link = json!({
            "url": url,
            "ajax": self.ajax,
            "filename": basename(&file),
            "line": line_str.unwrap_or_else(|| "?".into()),
        });
        if let Some(path) = normalized {
            link["path"] = Value::String(path);
        }
        Some(link)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_link_without_template() {
        assert_eq!(EditorLinks::default().link("/nope/main.rs", Some(1)), None);
    }

    #[test]
    fn builds_links() {
        let mut links = EditorLinks::default();
        assert!(links.set_editor("vscode"));
        assert!(!links.set_editor("notepad"));
        let link = links.link("/nope/src/main.rs", Some(12)).unwrap();
        assert_eq!(link["url"], "vscode://file/%2Fnope%2Fsrc%2Fmain.rs:12");
        assert_eq!(link["filename"], "main.rs");
        assert_eq!(link["line"], "12");
        assert_eq!(link["ajax"], false);

        let link = links.link("/nope/src/main.rs", None).unwrap();
        assert_eq!(link["url"], "vscode://file/%2Fnope%2Fsrc%2Fmain.rs:1");
        assert_eq!(link["line"], "?");
    }

    #[test]
    fn replacements() {
        let mut links = EditorLinks::default();
        links.set_template("x://%f:%l", true);
        links.add_replacement("/nope/remote/", "/home/local/");
        let link = links.link("/nope/remote/app/a.rs", Some(3)).unwrap();
        assert_eq!(link["url"], "x://%2Fhome%2Flocal%2Fapp%2Fa.rs:3");
        assert_eq!(link["path"], "app/a.rs");
        assert_eq!(link["ajax"], true);
        assert_eq!(
            links.normalize_file_path("/nope/remote/app/a.rs"),
            "app/a.rs"
        );
        assert_eq!(
            links.normalize_file_path("/nope/other/a.rs"),
            "nope/other/a.rs"
        );
    }
}
