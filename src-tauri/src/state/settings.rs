use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Settings {
    pub general: GeneralSettings,
    /// Missing command IDs use defaults; empty lists explicitly unassign.
    #[serde(default)]
    pub command_bindings: HashMap<String, Vec<crate::ws::protocol::KeyBindingSchema>>,
    /// Per-panel view mode ("list" or "grid"), keyed by panel_id. Only
    /// honoured when `general.save_panel_view_mode` is true.
    #[serde(default)]
    pub panel_view_modes: HashMap<String, String>,
    /// Per-modal preferred dimensions, keyed by stable frontend modal id.
    #[serde(default)]
    pub modal_sizes: HashMap<String, ModalSizePreference>,
    /// Start of the grace period during which location sorts are retained
    /// after the feature is disabled. Internal persistence metadata only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_sort_disabled_at_ms: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ModalSizePreference {
    pub width: u32,
    pub height: u32,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct GeneralSettings {
    pub show_hidden_default: bool,
    /// Show the classic bottom command buttons without affecting shortcuts.
    #[serde(default = "default_true")]
    pub show_button_bar: bool,
    #[serde(default, deserialize_with = "read_toolbar")]
    pub toolbar: super::toolbar::Toolbar,
    /// Deliver selected operation feedback through the OS while fbro is inactive.
    #[serde(default = "default_true")]
    pub os_notifications_enabled: bool,
    /// Seconds a mounted remote fbro source nothing is using may stay
    /// unreachable (greyed out) before it is removed from the source list.
    /// 0 never removes it.
    #[serde(default = "default_remote_retire_idle_seconds")]
    pub remote_retire_idle_seconds: u64,
    /// The same while a job is reading from the source. A removed source
    /// fails that job (it can resume after reconnecting), so this is longer.
    /// 0 waits indefinitely. Never shorter than the idle wait.
    #[serde(default = "default_remote_retire_busy_seconds")]
    pub remote_retire_busy_seconds: u64,
    /// Built-in editor tabs wrap long lines.
    #[serde(default = "default_true")]
    pub editor_word_wrap: bool,
    /// Built-in editor tabs show a line-number gutter.
    #[serde(default)]
    pub editor_line_numbers: bool,
    /// Built-in editor tabs draw tabs, spaces and trailing whitespace.
    #[serde(default)]
    pub editor_show_whitespace: bool,
    pub remember_window_state: bool,
    #[serde(default = "default_true")]
    pub preserve_attributes: bool,
    #[serde(default = "default_true")]
    pub auto_resume_copies: bool,
    #[serde(default)]
    pub ludicrous_mode: bool,
    /// Opt-in browser HEIC/HEIF preview conversion on Windows and Linux.
    #[serde(default)]
    pub enable_heic2any: bool,
    #[serde(default = "default_max_image_size_mb")]
    pub max_image_size_mb: u64,
    /// Smallest share of the panel area, in percent, either panel may be
    /// dragged down to. Always a multiple of [`PANEL_SPLIT_STEP`].
    #[serde(default = "default_panel_min_width_percent")]
    pub panel_min_width_percent: u8,
    #[serde(default = "default_panel_size_cache_seconds")]
    pub panel_size_cache_seconds: u64,
    #[serde(default = "default_disk_explorer_cache_minutes")]
    pub disk_explorer_cache_minutes: u64,
    #[serde(default)]
    pub geo_map_style: String,
    /// When true, each panel's grid/list mode is persisted across sessions.
    /// When false (default), every session starts with both panels in list.
    #[serde(default)]
    pub save_panel_view_mode: bool,
    /// Remember sorting independently for each local filesystem location and Journal.
    #[serde(default)]
    pub remember_sort_per_location: bool,
    /// Linux fbro-managed thumbnailer: when false, skip video thumbnail
    /// generation entirely (returns no thumb so the FE falls back to icon).
    #[serde(default = "default_true")]
    pub enable_video_thumbnails: bool,
    /// Linux fbro-managed thumbnailer: skip image files larger than this many
    /// MiB rather than decoding them — protects against memory blowup on
    /// raw / multi-gigapixel images.
    #[serde(default = "default_thumb_max_image_size_mb")]
    pub thumbnail_max_image_size_mb: u64,
    /// Linux fbro-managed thumbnailer: number of decoded frames to discard at
    /// the start of a video before picking the thumbnail frame. Many videos
    /// open on black or studio cards.
    #[serde(default = "default_thumb_video_frame_skip")]
    pub thumbnail_video_frame_skip: u32,
    /// When true, this fbro will generate thumbnails for paired remote fbro
    /// clients browsing shared folders in grid mode.
    #[serde(default = "default_true")]
    pub stream_thumbnails: bool,
    /// When true, every tab in every slot is saved at shutdown and restored on
    /// startup. When false, only the active tab per slot is persisted (the
    /// pre-tabs behavior).
    #[serde(default = "default_true")]
    pub persist_panel_tabs: bool,
    /// When true, the process VFS lists processes as a navigable tree (enter a
    /// process to see its direct children). When false (default), all processes
    /// are shown in a single flat list with the full ancestor chain in the name.
    #[serde(default)]
    pub proc_tree_mode: bool,
    /// Selected frontend color scheme id. Unknown values are rejected by the
    /// settings intent handler; the default preserves the pre-existing look.
    #[serde(default = "default_color_scheme")]
    pub color_scheme: String,
    /// When true and the OS reports a light/dark preference, the active scheme
    /// follows it; `color_scheme` stays the preserved manual choice.
    #[serde(default)]
    pub follow_system_color_scheme: bool,
    /// How to extract .7z archives. `Auto` looks for `7z` / `7zz` / `7za` on
    /// PATH and falls back to the in-process Rust extractor if none is
    /// installed. `Custom` invokes whatever the user set in
    /// `sevenzip_custom_path`. `Internal` always uses the in-process path
    /// (slower for max-compression solid 7z, no native dependency).
    #[serde(default)]
    pub sevenzip_extractor: SevenzipExtractorMode,
    /// Absolute path to a 7-Zip binary, used only when `sevenzip_extractor`
    /// is `Custom`. Empty by default.
    #[serde(default)]
    pub sevenzip_custom_path: String,
    /// Default wildcard name patterns Fedup Bro ignores when requested.
    /// Newline or comma separated. Matched case-insensitively against file and
    /// directory names.
    #[serde(default = "default_fedup_ignore_patterns")]
    pub fedup_default_ignore_patterns: String,
    /// Wildcard entry names the Search dialog skips (not returned, folders not
    /// traversed). `;` separated; the last list used by a search.
    #[serde(default = "default_search_ignore_patterns")]
    pub search_ignore_patterns: String,
    /// Maximum size per text file for the built-in differ.
    #[serde(default = "default_compare_max_file_size_mb")]
    pub compare_max_file_size_mb: u64,
    /// Which differ to use for Compare files.
    #[serde(default)]
    pub compare_differ_mode: CompareDifferMode,
    /// Layout of the built-in diff window.
    #[serde(default)]
    pub diff_view_mode: DiffViewMode,
    /// External differ executable. fbro passes the two local file paths as args.
    #[serde(default)]
    pub compare_external_command: String,
    /// Terminal editor used by Quick Edit (nano/vim preference; Windows also probes Git, Scoop, Chocolatey, WinGet).
    #[serde(default)]
    pub quick_terminal_editor: QuickTerminalEditor,
    /// Start interactive zsh terminals with Emacs line-editing bindings.
    /// Other shells and Quick Edit commands keep their own keymaps.
    #[serde(default)]
    pub zsh_emacs_keymap: bool,
    /// Absolute folder where notes live. Empty means the default
    /// `config_dir()/scratch`. Existing notes are not moved when it changes.
    #[serde(default)]
    pub notes_folder: String,
    /// macOS only: default keys for the button-bar commands (View, Copy, …).
    /// `Numbers` (1–0) suits keyboards without usable F-keys (Touch Bar);
    /// `Function` (F1–F10) suits Macs set to use F-keys as standard keys.
    #[serde(default)]
    pub button_bar_keys: ButtonBarKeys,
    /// macOS only: the user answered the one-time offer to switch to
    /// function keys, so it is not shown again.
    #[serde(default)]
    pub function_keys_offer_answered: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ButtonBarKeys {
    #[default]
    Numbers,
    Function,
}

impl ButtonBarKeys {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Numbers => "numbers",
            Self::Function => "function",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "numbers" => Some(Self::Numbers),
            "function" => Some(Self::Function),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum QuickTerminalEditor {
    #[default]
    Nano,
    Vim,
}

impl QuickTerminalEditor {
    pub fn program(self) -> &'static str {
        match self {
            Self::Nano => "nano",
            Self::Vim => "vim",
        }
    }

    pub fn with_fallback(self) -> [Self; 2] {
        match self {
            Self::Nano => [Self::Nano, Self::Vim],
            Self::Vim => [Self::Vim, Self::Nano],
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "nano" => Some(Self::Nano),
            "vim" => Some(Self::Vim),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SevenzipExtractorMode {
    /// Find `7z` / `7zz` / `7za` on $PATH; fall back to internal if none
    /// found. Default — matches what most users want.
    #[default]
    Auto,
    /// Use the explicit path in `sevenzip_custom_path`.
    Custom,
    /// Always use the in-process Rust extractor (sevenz-rust2).
    Internal,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CompareDifferMode {
    #[default]
    Internal,
    External,
    Auto,
}

impl CompareDifferMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::External => "external",
            Self::Auto => "auto",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "internal" => Some(Self::Internal),
            "external" => Some(Self::External),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DiffViewMode {
    #[default]
    Split,
    Unified,
}

impl DiffViewMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Split => "split",
            Self::Unified => "unified",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "split" => Some(Self::Split),
            "unified" => Some(Self::Unified),
            _ => None,
        }
    }
}

impl SevenzipExtractorMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Custom => "custom",
            Self::Internal => "internal",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "custom" => Some(Self::Custom),
            "internal" => Some(Self::Internal),
            _ => None,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_max_image_size_mb() -> u64 {
    512
}

/// Panel divider position moves in steps of this many percent.
pub const PANEL_SPLIT_STEP: u8 = 5;
/// Even split between the two panels.
pub const DEFAULT_PANEL_SPLIT_PERCENT: u8 = 50;
pub const DEFAULT_PANEL_MIN_WIDTH_PERCENT: u8 = 25;
const MIN_PANEL_MIN_WIDTH_PERCENT: u8 = 10;
const MAX_PANEL_MIN_WIDTH_PERCENT: u8 = 45;

pub const MAX_PANEL_SIZE_CACHE_SECONDS: u64 = 86_400;
pub const MAX_DISK_EXPLORER_CACHE_MINUTES: u64 = 1_440;

fn default_panel_size_cache_seconds() -> u64 {
    60
}

fn default_disk_explorer_cache_minutes() -> u64 {
    5
}

fn default_panel_min_width_percent() -> u8 {
    DEFAULT_PANEL_MIN_WIDTH_PERCENT
}

/// Round `value` to the nearest [`PANEL_SPLIT_STEP`] (ties go up).
fn round_to_split_step(value: i64) -> i64 {
    let step = i64::from(PANEL_SPLIT_STEP);
    (value + step / 2).div_euclid(step) * step
}

/// Coerce a requested minimum panel width to a stored one: snapped to the
/// step and kept within 10–45 % so both panels always stay usable.
pub fn normalize_panel_min_width(value: i64) -> u8 {
    round_to_split_step(value).clamp(
        i64::from(MIN_PANEL_MIN_WIDTH_PERCENT),
        i64::from(MAX_PANEL_MIN_WIDTH_PERCENT),
    ) as u8
}

/// Coerce a requested left-panel width (percent) to a valid divider
/// position: snapped to the step and at least `min_width` from either edge.
pub fn snap_panel_split(percent: i64, min_width: u8) -> u8 {
    let min_width = normalize_panel_min_width(i64::from(min_width));
    round_to_split_step(percent).clamp(i64::from(min_width), i64::from(100 - min_width)) as u8
}

fn default_thumb_max_image_size_mb() -> u64 {
    100
}

fn default_thumb_video_frame_skip() -> u32 {
    5
}

pub const COLOR_SCHEME_DARK: &str = "fbro-dark";
pub const COLOR_SCHEME_LIGHT: &str = "daylight";

fn default_color_scheme() -> String {
    COLOR_SCHEME_DARK.to_string()
}

pub fn is_known_color_scheme(id: &str) -> bool {
    id == COLOR_SCHEME_DARK || id == COLOR_SCHEME_LIGHT
}

/// The built-in scheme every client renders. Following the system only takes
/// effect while the OS preference is known; otherwise the manual choice
/// applies. Unknown manual ids fall back to dark, like the frontend resolver.
pub fn resolve_active_color_scheme(
    follow_system: bool,
    manual: &str,
    system: Option<crate::platform::SystemColorScheme>,
) -> &'static str {
    use crate::platform::SystemColorScheme;
    match (follow_system, system) {
        (true, Some(SystemColorScheme::Dark)) => COLOR_SCHEME_DARK,
        (true, Some(SystemColorScheme::Light)) => COLOR_SCHEME_LIGHT,
        _ if manual == COLOR_SCHEME_LIGHT => COLOR_SCHEME_LIGHT,
        _ => COLOR_SCHEME_DARK,
    }
}

pub const MIN_REMOTE_RETIRE_AFTER_SECONDS: u64 = 10;
pub const MAX_REMOTE_RETIRE_AFTER_SECONDS: u64 = 86_400;

fn default_remote_retire_idle_seconds() -> u64 {
    crate::vfs::sftp::DEFAULT_RETIRE_IDLE.as_secs()
}

fn default_remote_retire_busy_seconds() -> u64 {
    crate::vfs::sftp::DEFAULT_RETIRE_BUSY.as_secs()
}

/// Normalise a requested value: 0 stays 0 (never), anything else is kept
/// within a sane range.
pub fn clamp_remote_retire_after_seconds(seconds: u64) -> u64 {
    match seconds {
        0 => 0,
        s => s.clamp(MIN_REMOTE_RETIRE_AFTER_SECONDS, MAX_REMOTE_RETIRE_AFTER_SECONDS),
    }
}

impl GeneralSettings {
    /// The idle and busy retire waits as the SFTP driver wants them: `None`
    /// is never (idle) or indefinitely (busy).
    pub fn remote_retire_limits(&self) -> (Option<std::time::Duration>, Option<std::time::Duration>) {
        let wait = |seconds: u64| (seconds != 0).then(|| std::time::Duration::from_secs(seconds));
        (wait(self.remote_retire_idle_seconds), wait(self.remote_retire_busy_seconds))
    }
}

fn default_compare_max_file_size_mb() -> u64 {
    10
}

pub fn default_fedup_ignore_patterns() -> String {
    [
        ".git",
        ".idea",
        ".vscode",
        ".venv",
        "node_modules",
        "__MACOSX",
        "._*",
        ".DS_Store",
        "artifacts/e2e",
        "dist/assets",
        "target/debug",
        "target/release",
        "target/bundle",
        ".m2",
    ]
    .join("\n")
}

pub fn default_search_ignore_patterns() -> String {
    [
        ".git",
        "node_modules",
        ".venv",
        "__pycache__",
        ".tox",
        ".gradle",
        ".m2",
        "target",
    ]
    .join(";")
}

fn legacy_fedup_ignore_patterns() -> String {
    [".git", "node_modules", "__MACOSX", "._*", ".DS_Store"].join("\n")
}

fn normalize_fedup_ignore_patterns(value: &str) -> String {
    value
        .split(|c| c == '\n' || c == '\r' || c == ',')
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn migrate_settings(settings: &mut Settings) {
    let general = &mut settings.general;
    general.panel_size_cache_seconds = general.panel_size_cache_seconds.min(MAX_PANEL_SIZE_CACHE_SECONDS);
    general.disk_explorer_cache_minutes = general.disk_explorer_cache_minutes.min(MAX_DISK_EXPLORER_CACHE_MINUTES);
    if normalize_fedup_ignore_patterns(&settings.general.fedup_default_ignore_patterns)
        == legacy_fedup_ignore_patterns()
    {
        settings.general.fedup_default_ignore_patterns = default_fedup_ignore_patterns();
    }
}

// A damaged toolbar must not reset unrelated preferences or key bindings.
fn read_toolbar<'de, D: serde::Deserializer<'de>>(d: D) -> Result<super::toolbar::Toolbar, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            show_hidden_default: false,
            show_button_bar: true,
            toolbar: Default::default(),
            os_notifications_enabled: true,
            remote_retire_idle_seconds: default_remote_retire_idle_seconds(),
            remote_retire_busy_seconds: default_remote_retire_busy_seconds(),
            editor_word_wrap: true,
            editor_line_numbers: false,
            editor_show_whitespace: false,
            remember_window_state: true,
            preserve_attributes: true,
            auto_resume_copies: true,
            ludicrous_mode: false,
            enable_heic2any: false,
            max_image_size_mb: 512,
            panel_min_width_percent: DEFAULT_PANEL_MIN_WIDTH_PERCENT,
            panel_size_cache_seconds: default_panel_size_cache_seconds(),
            geo_map_style: String::new(),
            disk_explorer_cache_minutes: default_disk_explorer_cache_minutes(),
            save_panel_view_mode: false,
            remember_sort_per_location: false,
            enable_video_thumbnails: true,
            thumbnail_max_image_size_mb: 100,
            thumbnail_video_frame_skip: 5,
            stream_thumbnails: true,
            persist_panel_tabs: true,
            proc_tree_mode: false,
            color_scheme: default_color_scheme(),
            follow_system_color_scheme: false,
            sevenzip_extractor: SevenzipExtractorMode::default(),
            sevenzip_custom_path: String::new(),
            fedup_default_ignore_patterns: default_fedup_ignore_patterns(),
            search_ignore_patterns: default_search_ignore_patterns(),
            compare_max_file_size_mb: default_compare_max_file_size_mb(),
            compare_differ_mode: CompareDifferMode::default(),
            diff_view_mode: DiffViewMode::default(),
            compare_external_command: String::new(),
            quick_terminal_editor: QuickTerminalEditor::default(),
            zsh_emacs_keymap: false,
            notes_folder: String::new(),
            button_bar_keys: ButtonBarKeys::default(),
            function_keys_offer_answered: false,
        }
    }
}

fn settings_path() -> PathBuf {
    crate::config::config_dir().join("settings.json")
}

pub fn load() -> Settings {
    let path = settings_path();
    let Ok(content) = std::fs::read_to_string(&path) else {
        return Settings::default();
    };
    let mut settings: Settings = serde_json::from_str(&content).unwrap_or_default();
    migrate_settings(&mut settings);
    settings
}

pub fn save(settings: &Settings) -> std::io::Result<()> {
    save_to_path(settings, &settings_path())
}

pub(crate) fn save_to_path(settings: &Settings, path: &std::path::Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let content = serde_json::to_string_pretty(settings)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, content)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn folder_size_cache_defaults_and_independent_settings_survive_reload() {
        let mut encoded = serde_json::to_value(Settings::default()).unwrap();
        let general = encoded["general"].as_object_mut().unwrap();
        general.remove("panel_size_cache_seconds");
        general.remove("disk_explorer_cache_minutes");
        let mut settings: Settings = serde_json::from_value(encoded).unwrap();
        assert_eq!(settings.general.panel_size_cache_seconds, 60);
        assert_eq!(settings.general.disk_explorer_cache_minutes, 5);
        settings.general.panel_size_cache_seconds = 0;
        settings.general.disk_explorer_cache_minutes = 12;
        let mut loaded: Settings = serde_json::from_value(serde_json::to_value(settings).unwrap()).unwrap();
        migrate_settings(&mut loaded);
        assert_eq!(loaded.general.panel_size_cache_seconds, 0);
        assert_eq!(loaded.general.disk_explorer_cache_minutes, 12);
    }

    #[test]
    fn remote_retire_threshold_is_zero_or_clamped_and_maps_to_a_duration() {
        assert_eq!(clamp_remote_retire_after_seconds(0), 0, "0 means never");
        assert_eq!(clamp_remote_retire_after_seconds(1), MIN_REMOTE_RETIRE_AFTER_SECONDS);
        assert_eq!(clamp_remote_retire_after_seconds(300), 300);
        assert_eq!(clamp_remote_retire_after_seconds(u64::MAX), MAX_REMOTE_RETIRE_AFTER_SECONDS);

        let mut general = GeneralSettings::default();
        assert_eq!(general.remote_retire_idle_seconds, 30);
        assert_eq!(general.remote_retire_busy_seconds, 300);
        let secs = std::time::Duration::from_secs;
        assert_eq!(general.remote_retire_limits(), (Some(secs(30)), Some(secs(300))));
        general.remote_retire_idle_seconds = 0;
        general.remote_retire_busy_seconds = 0;
        assert_eq!(general.remote_retire_limits(), (None, None));
    }

    use super::*;
    use crate::platform::SystemColorScheme;

    #[test]
    fn follow_system_color_scheme_defaults_off_for_existing_settings() {
        let mut encoded = serde_json::to_value(Settings::default()).unwrap();
        encoded["general"]
            .as_object_mut()
            .unwrap()
            .remove("follow_system_color_scheme");
        let decoded: Settings = serde_json::from_value(encoded).unwrap();
        assert!(!decoded.general.follow_system_color_scheme);
    }

    #[test]
    fn follow_system_color_scheme_survives_settings_roundtrip() {
        for follow in [false, true] {
            let mut settings = Settings::default();
            settings.general.follow_system_color_scheme = follow;
            settings.general.color_scheme = COLOR_SCHEME_LIGHT.to_string();
            let saved = serde_json::to_string(&settings).unwrap();
            let reloaded: Settings = serde_json::from_str(&saved).unwrap();
            assert_eq!(reloaded.general.follow_system_color_scheme, follow);
            assert_eq!(reloaded.general.color_scheme, COLOR_SCHEME_LIGHT);
        }
    }

    #[test]
    fn active_color_scheme_resolution() {
        let dark = Some(SystemColorScheme::Dark);
        let light = Some(SystemColorScheme::Light);
        let cases = [
            (true, COLOR_SCHEME_DARK, light, COLOR_SCHEME_LIGHT),
            (true, COLOR_SCHEME_LIGHT, dark, COLOR_SCHEME_DARK),
            (true, COLOR_SCHEME_LIGHT, None, COLOR_SCHEME_LIGHT),
            (true, COLOR_SCHEME_DARK, None, COLOR_SCHEME_DARK),
            (false, COLOR_SCHEME_DARK, light, COLOR_SCHEME_DARK),
            (false, COLOR_SCHEME_LIGHT, dark, COLOR_SCHEME_LIGHT),
            (false, "mystery", None, COLOR_SCHEME_DARK),
            (true, "mystery", light, COLOR_SCHEME_LIGHT),
        ];
        for (follow, manual, system, expected) in cases {
            assert_eq!(
                resolve_active_color_scheme(follow, manual, system),
                expected,
                "follow={follow} manual={manual} system={system:?}"
            );
        }
    }

    #[test]
    fn known_color_schemes() {
        assert!(is_known_color_scheme(COLOR_SCHEME_DARK));
        assert!(is_known_color_scheme(COLOR_SCHEME_LIGHT));
        assert!(!is_known_color_scheme("system"));
        assert!(!is_known_color_scheme(""));
    }

    #[test]
    fn editor_options_default_for_existing_settings_files() {
        let mut encoded = serde_json::to_value(Settings::default()).unwrap();
        let general = encoded["general"].as_object_mut().unwrap();
        for key in ["editor_word_wrap", "editor_line_numbers", "editor_show_whitespace"] {
            general.remove(key);
        }
        let decoded = serde_json::to_value(serde_json::from_value::<Settings>(encoded).unwrap()).unwrap();
        // Wrapping was always on before it became a setting.
        assert_eq!(decoded["general"]["editor_word_wrap"], true);
        assert_eq!(decoded["general"]["editor_line_numbers"], false);
        assert_eq!(decoded["general"]["editor_show_whitespace"], false);
    }

    #[test]
    fn diff_view_mode_defaults_to_split_and_roundtrips() {
        let mut encoded = serde_json::to_value(Settings::default()).unwrap();
        encoded["general"].as_object_mut().unwrap().remove("diff_view_mode");
        let decoded = serde_json::from_value::<Settings>(encoded).unwrap();
        assert_eq!(decoded.general.diff_view_mode, DiffViewMode::Split);

        let mut settings = Settings::default();
        settings.general.diff_view_mode = DiffViewMode::Unified;
        let json = serde_json::to_string(&settings).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.general.diff_view_mode, DiffViewMode::Unified);
        assert_eq!(DiffViewMode::from_str("unified"), Some(DiffViewMode::Unified));
        assert_eq!(DiffViewMode::from_str("bogus"), None);
    }

    #[test]
    fn button_bar_is_visible_for_existing_settings_files() {
        let mut encoded = serde_json::to_value(Settings::default()).unwrap();
        encoded["general"]
            .as_object_mut()
            .unwrap()
            .remove("show_button_bar");
        let decoded: Settings = serde_json::from_value(encoded).unwrap();

        assert_eq!(
            serde_json::to_value(decoded).unwrap()["general"]["show_button_bar"],
            true
        );
    }

    #[test]
    fn button_bar_visibility_survives_settings_roundtrip() {
        for visible in [false, true] {
            let mut encoded = serde_json::to_value(Settings::default()).unwrap();
            encoded["general"]["show_button_bar"] = serde_json::json!(visible);
            let decoded: Settings = serde_json::from_value(encoded).unwrap();
            let saved = serde_json::to_string(&decoded).unwrap();
            let reloaded: Settings = serde_json::from_str(&saved).unwrap();

            assert_eq!(
                serde_json::to_value(reloaded).unwrap()["general"]["show_button_bar"],
                visible
            );
        }
    }

    #[test]
    fn modal_sizes_default_when_missing_from_settings_file() {
        let settings = Settings {
            general: GeneralSettings::default(),
            panel_view_modes: HashMap::new(),
            modal_sizes: HashMap::new(),
            location_sort_disabled_at_ms: None,
            command_bindings: HashMap::new(),
        };
        let mut value = serde_json::to_value(settings).unwrap();
        value.as_object_mut().unwrap().remove("modal_sizes");

        let decoded: Settings = serde_json::from_value(value).unwrap();

        assert!(decoded.modal_sizes.is_empty());
    }

    #[test]
    fn location_sort_memory_defaults_off_for_existing_settings() {
        let settings = Settings::default();
        let mut value = serde_json::to_value(settings).unwrap();
        value["general"]
            .as_object_mut()
            .unwrap()
            .remove("remember_sort_per_location");
        value
            .as_object_mut()
            .unwrap()
            .remove("location_sort_disabled_at_ms");

        let decoded: Settings = serde_json::from_value(value).unwrap();

        assert!(!decoded.general.remember_sort_per_location);
        assert_eq!(decoded.location_sort_disabled_at_ms, None);
    }

    #[test]
    fn modal_sizes_round_trip_through_settings_file() {
        let mut modal_sizes = HashMap::new();
        modal_sizes.insert(
            "jobs".to_string(),
            ModalSizePreference {
                width: 720,
                height: 520,
            },
        );
        let settings = Settings {
            general: GeneralSettings::default(),
            panel_view_modes: HashMap::new(),
            modal_sizes,
            location_sort_disabled_at_ms: None,
            command_bindings: HashMap::new(),
        };

        let encoded = serde_json::to_string(&settings).unwrap();
        let decoded: Settings = serde_json::from_str(&encoded).unwrap();

        let size = decoded.modal_sizes.get("jobs").unwrap();
        assert_eq!(size.width, 720);
        assert_eq!(size.height, 520);
    }

    #[test]
    fn old_fedup_default_ignore_patterns_migrate_to_current_default() {
        let mut settings = Settings {
            general: GeneralSettings {
                fedup_default_ignore_patterns: legacy_fedup_ignore_patterns(),
                ..GeneralSettings::default()
            },
            panel_view_modes: HashMap::new(),
            modal_sizes: HashMap::new(),
            location_sort_disabled_at_ms: None,
            command_bindings: HashMap::new(),
        };

        migrate_settings(&mut settings);

        assert_eq!(
            settings.general.fedup_default_ignore_patterns,
            default_fedup_ignore_patterns()
        );
    }

    #[test]
    fn customized_fedup_ignore_patterns_do_not_migrate() {
        let custom = format!("{}\ncustom-cache", legacy_fedup_ignore_patterns());
        let mut settings = Settings {
            general: GeneralSettings {
                fedup_default_ignore_patterns: custom.clone(),
                ..GeneralSettings::default()
            },
            panel_view_modes: HashMap::new(),
            modal_sizes: HashMap::new(),
            location_sort_disabled_at_ms: None,
            command_bindings: HashMap::new(),
        };

        migrate_settings(&mut settings);

        assert_eq!(settings.general.fedup_default_ignore_patterns, custom);
    }

    #[test]
    fn quick_terminal_editor_uses_the_other_supported_editor_as_fallback() {
        assert_eq!(
            QuickTerminalEditor::Nano.with_fallback(),
            [QuickTerminalEditor::Nano, QuickTerminalEditor::Vim]
        );
        assert_eq!(
            QuickTerminalEditor::Vim.with_fallback(),
            [QuickTerminalEditor::Vim, QuickTerminalEditor::Nano]
        );
        assert_eq!(QuickTerminalEditor::from_str("nano"), Some(QuickTerminalEditor::Nano));
        assert_eq!(QuickTerminalEditor::from_str("vim"), Some(QuickTerminalEditor::Vim));
        assert_eq!(QuickTerminalEditor::from_str("emacs"), None);
    }

    #[test]
    fn os_notifications_default_enabled_for_legacy_settings_and_preserve_opt_out() {
        let defaults = serde_json::to_value(GeneralSettings::default()).unwrap();
        assert_eq!(defaults["os_notifications_enabled"], true);
        let mut legacy = defaults.clone();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("os_notifications_enabled");
        let restored: GeneralSettings = serde_json::from_value(legacy).unwrap();
        assert_eq!(
            serde_json::to_value(restored).unwrap()["os_notifications_enabled"],
            true
        );
        let mut disabled = defaults.clone();
        disabled["os_notifications_enabled"] = serde_json::json!(false);
        let restored: GeneralSettings = serde_json::from_value(disabled).unwrap();
        assert_eq!(
            serde_json::to_value(restored).unwrap()["os_notifications_enabled"],
            false
        );
        let mut invalid = defaults;
        invalid["os_notifications_enabled"] = serde_json::json!("false");
        assert!(serde_json::from_value::<GeneralSettings>(invalid).is_err());
    }

    #[test]
    fn heic_preview_is_opt_in_and_survives_settings_roundtrip() {
        let mut encoded = serde_json::to_value(GeneralSettings::default()).unwrap();
        encoded.as_object_mut().unwrap().remove("enable_heic2any");
        let legacy: GeneralSettings = serde_json::from_value(encoded).unwrap();
        assert!(!legacy.enable_heic2any);
        let enabled = GeneralSettings { enable_heic2any: true, ..legacy };
        let decoded: GeneralSettings = serde_json::from_str(
            &serde_json::to_string(&enabled).unwrap()).unwrap();
        assert!(decoded.enable_heic2any);
    }
}

#[cfg(test)]
mod shared_toolbar_tests {
    use super::Settings;
    use serde_json::json;

    #[test]
    fn old_settings_start_hidden_with_command_and_archive_shortcuts() {
        let mut file = serde_json::to_value(Settings::default()).unwrap();
        file["general"].as_object_mut().unwrap().remove("toolbar");
        let restored: Settings = serde_json::from_value(file).unwrap();
        let general = &serde_json::to_value(restored).unwrap()["general"];
        assert_eq!(general["toolbar"]["placement"], "hidden");
        assert_eq!(general["toolbar"]["items"][0], json!({"kind":"command","id":"panel.disk_space","showLabel":false}));
        assert_eq!(general["toolbar"]["items"][4]["id"], "native:extract-zip");
        assert_eq!(general["show_button_bar"], true);
    }

    #[test]
    fn ordered_buttons_survive_reload() {
        let mut file = serde_json::to_value(Settings::default()).unwrap();
        let path = std::env::current_exe().unwrap();
        let row = json!({"placement":"bottom","appearance":"labels","items":[
            {"kind":"bookmark","path":"/tmp","label":"Temp","showLabel":false},
            {"kind":"separator"},
            {"kind":"program","path":path,"label":"Editor","showLabel":true},
            {"kind":"command","id":"app.settings","showLabel":true}
        ]});
        file["general"]["toolbar"] = row.clone();
        let restored: Settings = serde_json::from_value(file).unwrap();
        assert_eq!(serde_json::to_value(restored).unwrap()["general"]["toolbar"], row);
    }
}

#[cfg(test)]
mod shared_toolbar_validation {
    use super::super::toolbar::Toolbar;
    use serde_json::json;

    #[test]
    fn rejects_unknown_placement_renamed_commands_and_relative_executables() {
        assert!(serde_json::from_value::<Toolbar>(json!({"placement":"replace","items":[]})).is_err());
        for item in [
            json!({"kind":"command","id":"app.settings","showLabel":true,"label":"Delete"}),
            json!({"kind":"program","path":"relative","label":"Tool","showLabel":true}),
            json!({"kind":"bro","id":"","label":"Pack","showLabel":false}),
        ] {
            assert!(serde_json::from_value::<Toolbar>(json!({"placement":"top","items":[item]})).is_err());
        }
    }

    #[test]
    fn launch_requires_matching_visible_program() {
        let path = std::env::current_exe().unwrap();
        let row = |placement| serde_json::from_value::<Toolbar>(json!({"placement":placement,"items":[
            {"kind":"program","path":path,"label":"Tool","showLabel":false}
        ]})).unwrap();
        let expected = path.to_str().unwrap();
        assert!(row("top").matches_program(0, expected));
        assert!(!row("top").matches_program(1, expected));
        assert!(!row("bottom").matches_program(0, "/another"));
        assert!(!row("hidden").matches_program(0, expected));
    }
}
