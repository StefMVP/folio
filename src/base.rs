use crate::index::NoteMeta;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaseFile {
    #[serde(default)]
    pub filters: Option<serde_yaml::Value>,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyDisplay>,
    #[serde(default)]
    pub views: Vec<BaseViewSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PropertyDisplay {
    #[serde(rename = "displayName", default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaseViewSpec {
    #[serde(rename = "type", default = "default_table")]
    pub view_type: String,
    pub name: String,
    #[serde(default)]
    pub filters: Option<serde_yaml::Value>,
    #[serde(default)]
    pub order: Vec<String>,
    #[serde(default)]
    pub sort: Vec<SortSpec>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SortSpec {
    pub property: String,
    #[serde(default = "default_asc")]
    pub direction: String,
}

fn default_table() -> String {
    "table".into()
}
fn default_asc() -> String {
    "ASC".into()
}

#[derive(Debug, Clone, Serialize)]
pub struct EvaluatedBase {
    pub path: String,
    pub columns: Vec<ColumnDef>,
    pub views: Vec<EvaluatedView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ColumnDef {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EvaluatedView {
    pub name: String,
    pub columns: Vec<ColumnDef>,
    pub rows: Vec<BTreeMap<String, String>>,
}

pub fn evaluate_base(path: &str, yaml: &str, notes: &[NoteMeta]) -> Result<EvaluatedBase, String> {
    let spec: BaseFile =
        serde_yaml::from_str(yaml).map_err(|e| format!("parse base {path}: {e}"))?;

    let label_for = |key: &str| -> String {
        spec.properties
            .get(key)
            .and_then(|p| p.display_name.clone())
            .unwrap_or_else(|| key.to_string())
    };

    let mut views = Vec::new();
    for v in &spec.views {
        let mut matched: Vec<&NoteMeta> = notes
            .iter()
            .filter(|n| {
                eval_filter(spec.filters.as_ref(), n) && eval_filter(v.filters.as_ref(), n)
            })
            .collect();

        if !v.sort.is_empty() {
            matched.sort_by(|a, b| {
                for s in &v.sort {
                    let av = field_value(a, &s.property);
                    let bv = field_value(b, &s.property);
                    let ord = av.to_lowercase().cmp(&bv.to_lowercase());
                    if ord != std::cmp::Ordering::Equal {
                        return if s.direction.eq_ignore_ascii_case("DESC") {
                            ord.reverse()
                        } else {
                            ord
                        };
                    }
                }
                std::cmp::Ordering::Equal
            });
        }

        if let Some(lim) = v.limit {
            matched.truncate(lim);
        }

        let col_keys: Vec<String> = if v.order.is_empty() {
            vec!["file.name".into(), "status".into(), "updated".into()]
        } else {
            v.order.clone()
        };

        let columns: Vec<ColumnDef> = col_keys
            .iter()
            .map(|k| ColumnDef {
                key: k.clone(),
                label: label_for(k),
            })
            .collect();

        let rows = matched
            .into_iter()
            .map(|n| {
                let mut row = BTreeMap::new();
                row.insert("_path".into(), n.path.clone());
                for k in &col_keys {
                    row.insert(k.clone(), field_value(n, k));
                }
                row
            })
            .collect();

        views.push(EvaluatedView {
            name: v.name.clone(),
            columns,
            rows,
        });
    }

    let columns = views
        .first()
        .map(|v| v.columns.clone())
        .unwrap_or_default();

    Ok(EvaluatedBase {
        path: path.to_string(),
        columns,
        views,
    })
}

fn field_value(note: &NoteMeta, prop: &str) -> String {
    match prop {
        "file.name" => note.title.clone(),
        "file.path" => note.path.clone(),
        other => note
            .frontmatter
            .get(other)
            .map(json_to_string)
            .unwrap_or_default(),
    }
}

fn json_to_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Array(arr) => arr
            .iter()
            .map(json_to_string)
            .collect::<Vec<_>>()
            .join(", "),
        serde_json::Value::Object(_) => v.to_string(),
    }
}

fn eval_filter(filter: Option<&serde_yaml::Value>, note: &NoteMeta) -> bool {
    let Some(f) = filter else { return true };
    match f {
        serde_yaml::Value::Mapping(m) => {
            if let Some(and_list) = m.get(serde_yaml::Value::String("and".into()))
                && let Some(seq) = and_list.as_sequence() {
                    return seq.iter().all(|item| eval_filter(Some(item), note));
                }
            if let Some(or_list) = m.get(serde_yaml::Value::String("or".into()))
                && let Some(seq) = or_list.as_sequence() {
                    return seq.iter().any(|item| eval_filter(Some(item), note));
                }
            true
        }
        serde_yaml::Value::String(expr) => eval_expr(expr.trim(), note),
        _ => true,
    }
}

fn eval_expr(expr: &str, note: &NoteMeta) -> bool {
    if let Some(inner) = expr
        .strip_prefix("file.inFolder(\"")
        .and_then(|s| s.strip_suffix("\")"))
    {
        let prefix = format!("{}/", inner.trim_end_matches('/'));
        return note.path.starts_with(&prefix);
    }
    if let Some(prop) = expr.strip_suffix(".isEmpty()") {
        return field_value(note, prop.trim()).trim().is_empty();
    }
    if let Some((lhs, rhs)) = expr.split_once("==") {
        let val = rhs.trim().trim_matches('"').trim_matches('\'');
        return field_value(note, lhs.trim()) == val;
    }
    if let Some((lhs, rhs)) = expr.split_once("!=") {
        let val = rhs.trim().trim_matches('"').trim_matches('\'');
        return field_value(note, lhs.trim()) != val;
    }
    true
}
