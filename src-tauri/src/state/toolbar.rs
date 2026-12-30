use serde::{Deserialize, Serialize};
use std::path::Path;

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
    let valid = |s: &str| !s.trim().is_empty() && !s.contains('\0');
    for item in &items {
        match item {
            Button::Command { id, .. } if valid(id) => {}
            Button::Bro { id, label, .. } if valid(id) && valid(label) => {}
            Button::Bookmark { path, label, .. } if valid(path) && valid(label) => {}
            Button::Program { path, label, .. } if valid(path) && valid(label) => {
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

impl Toolbar {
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
