//! The canvas tools' edits: scaling, placing an Item in the draw order, and
//! pasting copies. Each is one undo step, as in [`items`](super::items).

use serde_json::{json, Value};

use super::items::{index_of, items_mut};
use super::{json_number, new_id, EditError, ThemeDocument};

impl ThemeDocument {
    /// Sets an Item's `scale` pair, which may differ between the axes. A
    /// group has none of its own. Returns the Item's full id.
    pub fn set_scale(&mut self, query: &str, x: f64, y: f64) -> Result<String, EditError> {
        if !(x.is_finite() && y.is_finite() && x > 0.0 && y > 0.0) {
            return Err(EditError::BadValue("a scale is above 0".into()));
        }
        let item = self.item(query)?;
        if item.item_type == "group" {
            return Err(EditError::NotMovable(item.id.clone()));
        }
        let id = item.id.clone();
        let mut json = self.json.clone();
        let items = items_mut(&mut json)?;
        let index = index_of(items, &id)?;
        items[index]["scale"] = json!([json_number(x), json_number(y)]);
        self.replace_json(json)?;
        Ok(id)
    }

    /// Puts an Item where `at` is now in the draw order, moving the Items
    /// between them one step the other way.
    pub fn move_in_order(&mut self, query: &str, at: &str) -> Result<(), EditError> {
        let id = self.item(query)?.id.clone();
        let target = self.item(at)?.id.clone();
        let mut json = self.json.clone();
        let items = items_mut(&mut json)?;
        let to = index_of(items, &target)?;
        let entry = items.remove(index_of(items, &id)?);
        items.insert(to, entry);
        self.replace_json(json)
    }

    /// The JSON of one Item, as a clipboard keeps it.
    pub fn item_json(&self, query: &str) -> Result<Value, EditError> {
        let id = &self.item(query)?.id;
        self.json["children"]
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| item["id"].as_str() == Some(id.as_str()))
            })
            .cloned()
            .ok_or_else(|| EditError::NoSuchItem(id.clone()))
    }

    /// Adds copies of `entries` (from [`item_json`](Self::item_json)) on top,
    /// each with a new id and `offset` px right and down. Returns the ids.
    pub fn insert_copies(
        &mut self,
        entries: &[Value],
        offset: f64,
    ) -> Result<Vec<String>, EditError> {
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        let mut json = self.json.clone();
        if json.get("children").is_none_or(Value::is_null) {
            json["children"] = Value::Array(Vec::new());
        }
        let items = items_mut(&mut json)?;
        let mut ids = Vec::new();
        for entry in entries {
            let mut copy = entry.clone();
            let (_, id) = new_id();
            copy["id"] = id.as_str().into();
            if let Some(style) = copy.get_mut("children").and_then(Value::as_object_mut) {
                for key in ["x", "y"] {
                    let at = style.get(key).and_then(Value::as_f64).unwrap_or(0.0);
                    style.insert(key.into(), json_number(at + offset));
                }
            }
            items.push(copy);
            ids.push(id);
        }
        self.replace_json(json)?;
        Ok(ids)
    }
}
