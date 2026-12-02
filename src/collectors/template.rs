use super::{lock, Assets, CollectorBase, DataCollector, Widgets};
use crate::util::now;
use serde_json::{json, Map, Value};
use std::sync::Mutex;

/// What to collect of the data passed to templates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectData {
    /// Collect the (shallowly formatted) values.
    Values,
    /// Collect only the names.
    Keys,
    /// Collect nothing.
    None,
}

/// When to group repeated templates into one row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateGrouping {
    Always,
    Never,
    /// Group when more than this many templates were rendered.
    Above(usize),
}

/// Collects rendered templates.
pub struct TemplateCollector {
    base: CollectorBase,
    collect_data: CollectData,
    exclude_paths: Vec<String>,
    grouping: TemplateGrouping,
    templates: Mutex<Vec<Map<String, Value>>>,
}

impl Default for TemplateCollector {
    fn default() -> Self {
        Self::new(CollectData::Values, Vec::new(), TemplateGrouping::Always)
    }
}

impl TemplateCollector {
    /// Templates whose path contains one of `exclude_paths` are ignored.
    pub fn new(
        collect_data: CollectData,
        exclude_paths: Vec<String>,
        grouping: TemplateGrouping,
    ) -> Self {
        Self {
            base: CollectorBase::new(),
            collect_data,
            exclude_paths,
            grouping,
            templates: Mutex::new(Vec::new()),
        }
    }

    /// Adds a rendered template.
    pub fn add_template(
        &self,
        name: &str,
        data: &Map<String, Value>,
        template_type: Option<&str>,
        path: Option<&str>,
    ) {
        if let Some(path) = path {
            let normalized = path.replace('\\', "/");
            if self
                .exclude_paths
                .iter()
                .any(|p| normalized.contains(p.as_str()))
            {
                return;
            }
        }
        let formatter = self.base.formatter();
        let mut hash = format!(
            "{}{}{name}",
            template_type.unwrap_or(""),
            path.unwrap_or("")
        );
        let params = match self.collect_data {
            CollectData::Keys => {
                hash.extend(data.keys().map(String::as_str));
                Value::Array(data.keys().map(|k| Value::String(k.clone())).collect())
            }
            CollectData::Values => {
                hash.extend(data.keys().map(String::as_str));
                Value::Object(
                    data.iter()
                        .map(|(k, v)| (k.clone(), formatter.format_var_shallow(v)))
                        .collect(),
                )
            }
            CollectData::None => Value::Array(Vec::new()),
        };
        let start = now();
        let mut template = Map::new();
        template.insert("name".into(), json!(name));
        template.insert(
            "param_count".into(),
            match self.collect_data {
                CollectData::None => Value::Null,
                _ => json!(data.len()),
            },
        );
        template.insert("params".into(), params);
        template.insert("params_html".into(), json!(false));
        template.insert("start".into(), json!(start));
        template.insert("type".into(), json!(template_type));
        template.insert("hash".into(), json!(hash));
        if let Some(link) = path.and_then(|p| self.base.editor_links().link(p, None)) {
            template.insert("xdebug_link".into(), link);
        }
        self.base
            .add_time_measure("templates", name, Some(start), None, None);
        lock(&self.templates).push(template);
    }
}

impl DataCollector for TemplateCollector {
    fn name(&self) -> String {
        "templates".into()
    }

    fn collect(&self) -> Value {
        let all = lock(&self.templates).clone();
        let group = match self.grouping {
            TemplateGrouping::Always => true,
            TemplateGrouping::Never => false,
            TemplateGrouping::Above(n) => all.len() > n,
        };
        let count = all.len();
        let templates: Vec<Map<String, Value>> = if group {
            let mut grouped: Vec<Map<String, Value>> = Vec::new();
            for mut template in all {
                let existing = grouped.iter_mut().find(|t| t["hash"] == template["hash"]);
                let entry = match existing {
                    Some(entry) => entry,
                    None => {
                        template.insert("render_count".into(), json!(0));
                        template.insert("name_original".into(), template["name"].clone());
                        grouped.push(template);
                        grouped.last_mut().expect("just pushed")
                    }
                };
                let renders = entry["render_count"].as_u64().unwrap_or(0) + 1;
                let name = format!(
                    "{renders}x {}",
                    entry["name_original"].as_str().unwrap_or_default()
                );
                entry.insert("render_count".into(), json!(renders));
                entry.insert("name".into(), json!(name));
            }
            grouped
        } else {
            all
        };
        json!({ "count": count, "nb_templates": count, "templates": templates })
    }

    fn widgets(&self) -> Widgets {
        vec![
            (
                "templates".into(),
                json!({
                    "icon": "file-code",
                    "widget": "PhpDebugBar.Widgets.TemplatesWidget",
                    "map": "templates",
                    "default": "[]",
                }),
            ),
            (
                "templates:badge".into(),
                json!({ "map": "templates.nb_templates", "default": 0 }),
            ),
        ]
    }

    fn assets(&self) -> Option<Assets> {
        Some(Assets::bundled(
            &["widgets/templates/widget.css"],
            &["widgets/templates/widget.js"],
        ))
    }

    fn reset(&self) {
        lock(&self.templates).clear();
    }

    fn base(&self) -> Option<&CollectorBase> {
        Some(&self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn groups_repeated_templates() {
        let c = TemplateCollector::default();
        let data = map(json!({"foo": "bar", "items": {"a": {"deep": {"er": 1}}}}));
        c.add_template(
            "index.html",
            &data,
            Some("tera"),
            Some("templates/index.html"),
        );
        c.add_template(
            "index.html",
            &data,
            Some("tera"),
            Some("templates/index.html"),
        );
        c.add_template("docs.html", &Map::new(), Some("tera"), None);
        let out = c.collect();
        assert_eq!(out["nb_templates"], 3);
        let templates = out["templates"].as_array().unwrap();
        assert_eq!(templates.len(), 2);
        assert_eq!(templates[0]["name"], "2x index.html");
        assert_eq!(templates[0]["render_count"], 2);
        assert_eq!(templates[0]["param_count"], 2);
        assert_eq!(
            templates[0]["params"]["items"],
            json!({"a": {"deep": {"_cut": 1}}})
        );
        assert_eq!(templates[1]["name"], "1x docs.html");
    }

    #[test]
    fn keys_only_no_grouping_and_excludes() {
        let c = TemplateCollector::new(
            CollectData::Keys,
            vec!["/vendor/".into()],
            TemplateGrouping::Above(5),
        );
        let data = map(json!({"foo": "bar"}));
        c.add_template("a", &data, None, None);
        c.add_template("a", &data, None, None);
        c.add_template("skipped", &data, None, Some("/app/vendor/x.html"));
        let out = c.collect();
        assert_eq!(out["count"], 2);
        assert_eq!(out["templates"][0]["name"], "a");
        assert_eq!(out["templates"][0]["params"], json!(["foo"]));

        let c = TemplateCollector::new(CollectData::None, vec![], TemplateGrouping::Never);
        c.add_template("a", &data, None, None);
        assert_eq!(c.collect()["templates"][0]["param_count"], Value::Null);
    }
}
