//! Original Creative Studio template library and independent asset-free instantiation.
use super::{document::js_whitespace, error::utf16_prefix, validate_work_document};
use crate::{history_find::js_lowercase, protocol::valid_identifier};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};
static BUILTINS: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("creative_templates.json"))
        .expect("original Studio templates")
});
pub const LIMIT: usize = 32 * 1024 * 1024;
pub struct Catalog {
    store: Value,
}
#[derive(Clone)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub description: String,
    pub kind: String,
    pub category: String,
    pub builtin: bool,
    pub favorite: bool,
}
impl Catalog {
    pub fn open(bytes: Option<&[u8]>) -> Option<Self> {
        let store: Value = match bytes {
            Some(b) if b.len() <= LIMIT => serde_json::from_slice(b).ok()?,
            Some(_) => return None,
            None => json!({"version":1,"templates":[],"favorites":[]}),
        };
        if store["version"] != 1 {
            return None;
        }
        let saved = store["templates"].as_array()?;
        let favorites = store["favorites"].as_array()?;
        if saved.len() > 10000
            || favorites.len() > 10000
            || !favorites
                .iter()
                .all(|s| s.as_str().is_some_and(valid_identifier))
        {
            return None;
        }
        let mut ids = BUILTINS
            .iter()
            .map(|t| t["id"].as_str().unwrap())
            .collect::<BTreeSet<_>>();
        for tpl in saved {
            let id = tpl["id"].as_str()?;
            if !valid_identifier(id) || !ids.insert(id) || tpl["builtin"] != false {
                return None;
            }
            let title = tpl["title"].as_str()?;
            if title.trim_matches(js_whitespace).is_empty()
                || title.encode_utf16().count() > 200
                || tpl["category"].as_str().is_none()
                || tpl["description"].as_str().is_none()
                || tpl["kind"] != tpl["document"]["kind"]
            {
                return None;
            }
        }
        Some(Self { store })
    }
    pub fn row(&self, id: &str) -> Option<&Value> {
        BUILTINS
            .iter()
            .chain(self.store["templates"].as_array()?.iter())
            .find(|t| t["id"] == id)
    }
    pub fn rows(
        &self,
        query: &str,
        kind: Option<&str>,
        category: Option<&str>,
        favorites: bool,
    ) -> Vec<Row> {
        let query = js_lowercase(query);
        let terms = query
            .split(js_whitespace)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        let starred = self.store["favorites"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect::<BTreeSet<_>>();
        BUILTINS
            .iter()
            .chain(self.store["templates"].as_array().unwrap().iter())
            .filter_map(|v| {
                let id = v["id"].as_str()?;
                let title = v["title"].as_str()?;
                let desc = v["description"].as_str()?;
                let categ = v["category"].as_str()?;
                let format = v["kind"].as_str()?;
                let favorite = starred.contains(id);
                if kind.is_some_and(|k| k != format)
                    || category.is_some_and(|s| s != categ)
                    || favorites && !favorite
                {
                    return None;
                }
                let searchable = js_lowercase(&format!("{title} {desc} {categ} {format}"));
                if !terms.iter().all(|t| searchable.contains(*t)) {
                    return None;
                }
                Some(Row {
                    id: id.into(),
                    title: title.into(),
                    description: desc.into(),
                    kind: format.into(),
                    category: categ.into(),
                    builtin: v["builtin"] == true,
                    favorite,
                })
            })
            .collect()
    }
    pub fn favorite(&mut self, id: &str, on: bool) -> Option<()> {
        self.row(id)?;
        let list = self.store["favorites"].as_array_mut()?;
        // Keep every successful update readable by Catalog::open. A favorite
        // already present can be moved to the end without increasing the list.
        if on && list.len() >= 10000 && !list.iter().any(|x| x == id) {
            return None;
        }
        list.retain(|x| x != id);
        if on {
            list.push(id.into());
        }
        Some(())
    }
    pub fn remove(&mut self, id: &str) -> Option<()> {
        if self.row(id)?["builtin"] == true {
            return None;
        }
        self.store["favorites"].as_array_mut()?.retain(|x| x != id);
        self.store["templates"]
            .as_array_mut()?
            .retain(|x| x["id"] != id);
        Some(())
    }
    pub fn save(
        &mut self,
        doc: &Value,
        title: &str,
        category: &str,
        id: &str,
        at: &str,
    ) -> Option<()> {
        if title.trim_matches(js_whitespace).is_empty()
            || title.encode_utf16().count() > 200
            || !valid_identifier(id)
            || self.row(id).is_some()
            || self.store["templates"].as_array()?.len() >= 10000
        {
            return None;
        }
        let doc = validate_work_document(doc).ok()?;
        self.store["templates"].as_array_mut()?.push(json!({"id":id,"title":title.trim_matches(js_whitespace),"description":"Your reusable studio template","category":category,"kind":doc["kind"],"builtin":false,"document":doc,"updatedAt":at}));
        Some(())
    }
    pub fn bytes(&self) -> Option<Vec<u8>> {
        let data = super::json::js_stringify(&self.store).ok()?.into_bytes();
        (data.len() <= LIMIT).then_some(data)
    }
}
pub fn instantiate(
    template: &Value,
    title: Option<&str>,
    at: &str,
    mut next: impl FnMut() -> Option<String>,
) -> Option<Value> {
    let mut doc = validate_work_document(&template["document"]).ok()?;
    if !doc["assets"].as_array()?.is_empty() {
        return None;
    }
    let item = next()?;
    let mut ids = BTreeMap::new();
    fn fresh(
        v: &mut Value,
        ids: &mut BTreeMap<String, String>,
        next: &mut impl FnMut() -> Option<String>,
    ) -> Option<()> {
        if let Some(obj) = v.as_object_mut() {
            if let Some(id) = obj.get("id").and_then(Value::as_str) {
                let to = next()?;
                ids.insert(id.into(), to.clone());
                obj.insert("id".into(), to.into());
            }
            for (k, val) in obj {
                if k != "assets" {
                    fresh(val, ids, next)?;
                }
            }
        } else if let Some(rows) = v.as_array_mut() {
            for value in rows {
                fresh(value, ids, next)?;
            }
        }
        Some(())
    }
    fn refs(v: &mut Value, ids: &BTreeMap<String, String>) {
        if let Some(obj) = v.as_object_mut() {
            for (k, val) in obj {
                if let Some(s) = val.as_str() {
                    if k.ends_with("Id") {
                        if let Some(to) = ids.get(s) {
                            *val = to.clone().into();
                        }
                    }
                } else {
                    refs(val, ids);
                }
            }
        } else if let Some(rows) = v.as_array_mut() {
            for row in rows {
                refs(row, ids);
            }
        }
    }
    fresh(&mut doc["data"], &mut ids, &mut next)?;
    refs(&mut doc["data"], &ids);
    let title = utf16_prefix(
        title
            .unwrap_or(template["title"].as_str()?)
            .trim_matches(js_whitespace),
        200,
    )?;
    doc["id"] = item.into();
    doc["title"] = if title.is_empty() {
        "Untitled work".into()
    } else {
        title.into()
    };
    doc["revision"] = 0.into();
    doc["createdAt"] = at.into();
    doc["updatedAt"] = at.into();
    validate_work_document(&doc).ok()
}

#[cfg(test)]
mod favorite_limit_tests {
    use super::*;

    #[test]
    fn favorite_limit_rejects_growth_without_mutating_catalog() {
        let id = BUILTINS[0]["id"].as_str().unwrap();
        let bytes = serde_json::to_vec(&json!({"version": 1, "templates": [], "favorites": vec!["existing"; 10000]})).unwrap();
        let mut catalog = Catalog::open(Some(&bytes)).unwrap();
        assert!(catalog.favorite(id, true).is_none());
        let after = catalog.bytes().unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&after).unwrap(), serde_json::from_slice::<Value>(&bytes).unwrap());
        assert!(Catalog::open(Some(&after)).is_some());
    }

    #[test]
    fn favorite_at_limit_can_be_removed_or_refreshed() {
        let id = BUILTINS[0]["id"].as_str().unwrap();
        let bytes = serde_json::to_vec(&json!({"version": 1, "templates": [], "favorites": vec![id; 10000]})).unwrap();
        let mut catalog = Catalog::open(Some(&bytes)).unwrap();
        assert!(catalog.favorite(id, true).is_some());
        assert_eq!(catalog.store["favorites"].as_array().unwrap().len(), 1);
        assert!(catalog.favorite(id, false).is_some());
        assert!(catalog.store["favorites"].as_array().unwrap().is_empty());
    }
}
