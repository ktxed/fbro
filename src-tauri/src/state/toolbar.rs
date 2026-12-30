use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::bookmarks::BookmarkEntry;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Placement {
    Hidden,
    Top,
    Bottom,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Button {
    Command {
        id: String,
        show_label: bool,
    },
    Bro {
        id: String,
        label: String,
        show_label: bool,
    },
    Bookmark {
        path: String,
        label: String,
        show_label: bool,
    },
    Program {
        path: String,
        label: String,
        show_label: bool,
    },
    Separator,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Appearance {
    #[default]
    PerButton,
    Icons,
    Labels,
    Both,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Toolbar {
    pub placement: Placement,
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(deserialize_with = "read_items")]
    pub items: Vec<Button>,
}

fn read_items<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Button>, D::Error> {
    use serde::de::Error;
    let items = Vec::<Button>::deserialize(d)?;
    for item in &items {
        match item {
            Button::Command { id, .. } if valid_text(id) => {}
            Button::Bro { id, label, .. } if valid_text(id) && valid_text(label) => {}
            Button::Bookmark { path, label, .. } if valid_text(path) && valid_text(label) => {}
            Button::Program { path, label, .. } if valid_text(path) && valid_text(label) => {
                if !Path::new(path).is_absolute() {
                    return Err(D::Error::custom("Enter an absolute program path"));
                }
            }
            Button::Separator => {}
            _ => return Err(D::Error::custom("Missing toolbar target or label")),
        }
    }
    Ok(items)
}

fn valid_text(s: &str) -> bool {
    !s.trim().is_empty() && !s.contains('\0')
}

impl Toolbar {
    pub fn set_bookmark_pinned(
        &mut self,
        path: &str,
        pinned: bool,
        bookmarks: &[BookmarkEntry],
    ) -> Result<(), &'static str> {
        let matches_path =
            |item: &Button| matches!(item, Button::Bookmark { path: target, .. } if target == path);
        if !pinned {
            self.items.retain(|item| !matches_path(item));
        } else if !self.items.iter().any(matches_path) {
            let bookmark = bookmarks
                .iter()
                .find(|bookmark| bookmark.path == path)
                .filter(|bookmark| valid_text(&bookmark.path))
                .ok_or("Toolbar pin requires a saved bookmark with a path")?;
            let label = if valid_text(&bookmark.name) {
                &bookmark.name
            } else {
                &bookmark.path
            };
            self.items.push(Button::Bookmark {
                path: bookmark.path.clone(),
                label: label.clone(),
                show_label: true,
            });
        }
        Ok(())
    }

    pub fn matches_program(&self, index: usize, expected: &str) -> bool {
        self.placement != Placement::Hidden
            && matches!(self.items.get(index), Some(Button::Program { path, .. }) if path == expected)
    }
}

impl Default for Toolbar {
    fn default() -> Self {
        let command = |id: &str| Button::Command {
            id: id.into(),
            show_label: false,
        };
        let bro = |id: &str, label: &str| Button::Bro {
            id: id.into(),
            label: label.into(),
            show_label: true,
        };
        Self {
            placement: Placement::Hidden,
            appearance: Appearance::default(),
            items: vec![
                command("panel.disk_space"),
                command("panel.geo_grid"),
                Button::Separator,
                bro("native:zip", "ZIP"),
                bro("native:extract-zip", "Unzip"),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bookmark_pin_edits_one_path_and_is_idempotent() {
        let original = json!({"placement":"hidden","appearance":"icons","items":[
            {"kind":"command","id":"app.settings","showLabel":false},
            {"kind":"bookmark","path":"/other","label":"Other","showLabel":false}
        ]});
        let mut toolbar: Toolbar = serde_json::from_value(original.clone()).unwrap();
        let bookmarks = [BookmarkEntry {
            name: "Photos".into(),
            path: "/photos".into(),
        }];

        assert!(toolbar
            .set_bookmark_pinned("/missing", true, &bookmarks)
            .is_err());
        assert_eq!(serde_json::to_value(&toolbar).unwrap(), original);

        for _ in 0..2 {
            toolbar
                .set_bookmark_pinned("/photos", true, &bookmarks)
                .unwrap();
        }
        let mut pinned = serde_json::to_value(&toolbar).unwrap();
        let items = pinned["items"].as_array_mut().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(
            items[2],
            json!({"kind":"bookmark","path":"/photos","label":"Photos","showLabel":true})
        );

        // Existing settings can contain several shortcuts to one bookmark.
        items.push(items[2].clone());
        let mut toolbar: Toolbar = serde_json::from_value(pinned).unwrap();
        toolbar.set_bookmark_pinned("/photos", false, &[]).unwrap();
        assert_eq!(serde_json::to_value(&toolbar).unwrap(), original);
    }
}
