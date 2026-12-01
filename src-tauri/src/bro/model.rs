use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroInputItem {
    pub path: String,
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BroProtocol {
    Fnf,
    Fp,
}

impl BroProtocol {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Fnf => "fnf",
            Self::Fp => "fp",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BroSource {
    Native,
    Flatpak,
}

impl BroSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Flatpak => "flatpak",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BroLaunchInputKind {
    Int,
    Password,
    Bool,
    /// One value from a fixed list; the wire value is the choice `value`.
    Choice(Vec<BroParamChoice>),
}

impl BroLaunchInputKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Int => "int",
            Self::Password => "password",
            Self::Bool => "bool",
            Self::Choice(_) => "choice",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroParamChoice {
    pub value: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroParam {
    pub id: String,
    pub label: String,
    pub kind: BroLaunchInputKind,
    pub required: bool,
    pub default_value: Option<String>,
    pub min_value: Option<i32>,
    pub max_value: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroOutput {
    pub label: String,
    pub default_value: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroPre {
    pub score: i32,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroCatalogEntry {
    pub id: String,
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroOption {
    pub id: String,
    pub name: String,
    pub version: String,
    pub source: BroSource,
    pub detail: Option<String>,
    pub protocol: BroProtocol,
    pub output: Option<BroOutput>,
    pub params: Vec<BroParam>,
    pub pre: BroPre,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LaunchRecipe {
    Command {
        program: String,
        cwd: Option<LaunchCwd>,
        args: Vec<LaunchArg>,
    },
    BuiltInSevenZip,
    BuiltInZip,
    BuiltInSevenZipExtract,
    BuiltInZipExtract,
    BuiltInCopyPaths,
    BuiltInKillProc,
    BuiltInSyncBro,
    BuiltInFedupBro,
    BuiltInCheckHashes,
    BuiltInGenerateHashes,
    BuiltInCompareFiles,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LaunchCwd {
    FirstInputParent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum LaunchArg {
    Literal(String),
    TargetPaths,
    TargetNames,
    /// Writes all target paths to a temp M3U playlist file and passes `<flag><path>` as a
    /// single argument. Use this instead of TargetPaths for players that accept --playlist=.
    TargetPlaylistFile {
        flag: String,
    },
    OutputPath,
    PrefixedParam {
        id: String,
        prefix: String,
    },
    OptionalPrefixedParam {
        id: String,
        prefix: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedBro {
    pub option: BroOption,
    pub(crate) launch: LaunchRecipe,
}

impl ResolvedBro {
    /// Describe how resolved inputs are handed to the bro without materializing
    /// transient artifacts (such as the M3U playlist) or exposing secret
    /// parameter values. Used by the audit journal at the authoritative launch
    /// boundary.
    pub(crate) fn journal_launch_convention(&self) -> serde_json::Value {
        match &self.launch {
            LaunchRecipe::Command { program, cwd, args } => {
                let arguments = args
                    .iter()
                    .map(|arg| match arg {
                        LaunchArg::Literal(value) => {
                            serde_json::json!({ "kind": "literal", "value": value })
                        }
                        LaunchArg::TargetPaths => {
                            serde_json::json!({ "kind": "target-paths" })
                        }
                        LaunchArg::TargetNames => {
                            serde_json::json!({ "kind": "target-names" })
                        }
                        LaunchArg::TargetPlaylistFile { flag } => serde_json::json!({
                            "kind": "target-playlist-file",
                            "format": "m3u",
                            "pathEncoding": "file-uri",
                            "flag": flag,
                        }),
                        LaunchArg::OutputPath => {
                            serde_json::json!({ "kind": "output-path" })
                        }
                        LaunchArg::PrefixedParam { id, prefix } => serde_json::json!({
                            "kind": "parameter",
                            "id": id,
                            "prefix": prefix,
                            "required": true,
                        }),
                        LaunchArg::OptionalPrefixedParam { id, prefix } => serde_json::json!({
                            "kind": "parameter",
                            "id": id,
                            "prefix": prefix,
                            "required": false,
                        }),
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "kind": "command",
                    "program": program,
                    "workingDirectory": match cwd {
                        Some(LaunchCwd::FirstInputParent) => "first-input-parent",
                        None => "inherited",
                    },
                    "arguments": arguments,
                })
            }
            LaunchRecipe::BuiltInSevenZip => serde_json::json!({ "kind": "built-in", "name": "seven-zip" }),
            LaunchRecipe::BuiltInZip => serde_json::json!({ "kind": "built-in", "name": "zip" }),
            LaunchRecipe::BuiltInSevenZipExtract => serde_json::json!({ "kind": "built-in", "name": "seven-zip-extract" }),
            LaunchRecipe::BuiltInZipExtract => serde_json::json!({ "kind": "built-in", "name": "zip-extract" }),
            LaunchRecipe::BuiltInCopyPaths => serde_json::json!({ "kind": "built-in", "name": "copy-paths" }),
            LaunchRecipe::BuiltInKillProc => serde_json::json!({ "kind": "built-in", "name": "kill-process" }),
            LaunchRecipe::BuiltInSyncBro => serde_json::json!({ "kind": "built-in", "name": "sync" }),
            LaunchRecipe::BuiltInFedupBro => serde_json::json!({ "kind": "built-in", "name": "fedup" }),
            LaunchRecipe::BuiltInGenerateHashes => serde_json::json!({ "kind": "built-in", "name": "generate-hashes" }),
            LaunchRecipe::BuiltInCheckHashes => serde_json::json!({ "kind": "built-in", "name": "check-hashes" }),
            LaunchRecipe::BuiltInCompareFiles => serde_json::json!({ "kind": "built-in", "name": "compare-files" }),
        }
    }

    pub(crate) fn build_command(
        &self,
        target_inputs: &[BroInputItem],
        output_path: Option<&str>,
        launch_params: &HashMap<String, String>,
    ) -> Result<(String, Vec<String>, Option<PathBuf>), String> {
        match &self.launch {
            LaunchRecipe::Command { program, cwd, args } => {
                let cwd = match cwd {
                    Some(LaunchCwd::FirstInputParent) => {
                        let first = target_inputs.first().ok_or_else(|| {
                            "No input entries were resolved for this bro".to_string()
                        })?;
                        let parent = Path::new(&first.path).parent().ok_or_else(|| {
                            "Failed to resolve a working directory for this bro".to_string()
                        })?;
                        Some(parent.to_path_buf())
                    }
                    None => None,
                };

                let mut resolved_args = Vec::new();
                for arg in args {
                    match arg {
                        LaunchArg::Literal(value) => resolved_args.push(value.clone()),
                        LaunchArg::TargetPaths => resolved_args
                            .extend(target_inputs.iter().map(|input| input.path.clone())),
                        LaunchArg::TargetNames => resolved_args
                            .extend(target_inputs.iter().map(|input| input.name.clone())),
                        LaunchArg::TargetPlaylistFile { flag } => {
                            let playlist_path = write_m3u_playlist(target_inputs)?;
                            resolved_args.push(format!("{flag}{playlist_path}"));
                        }
                        LaunchArg::OutputPath => {
                            let value = output_path
                                .map(str::trim)
                                .filter(|value| !value.is_empty())
                                .ok_or_else(|| missing_output_message(&self.option))?;
                            resolved_args.push(value.to_string());
                        }
                        LaunchArg::PrefixedParam { id, prefix } => {
                            let value = launch_params
                                .get(id)
                                .map(|value| value.trim())
                                .filter(|value| !value.is_empty())
                                .ok_or_else(|| missing_param_message(&self.option, id))?;
                            resolved_args.push(format!("{prefix}{value}"));
                        }
                        LaunchArg::OptionalPrefixedParam { id, prefix } => {
                            let value = launch_params
                                .get(id)
                                .map(|value| value.trim())
                                .unwrap_or("");
                            if !value.is_empty() {
                                resolved_args.push(format!("{prefix}{value}"));
                            }
                        }
                    }
                }

                Ok((program.clone(), resolved_args, cwd))
            }
            LaunchRecipe::BuiltInSevenZip
            | LaunchRecipe::BuiltInZip
            | LaunchRecipe::BuiltInSevenZipExtract
            | LaunchRecipe::BuiltInZipExtract
            | LaunchRecipe::BuiltInCopyPaths
            | LaunchRecipe::BuiltInKillProc
            | LaunchRecipe::BuiltInSyncBro
            | LaunchRecipe::BuiltInFedupBro
            | LaunchRecipe::BuiltInCheckHashes
            | LaunchRecipe::BuiltInGenerateHashes
            | LaunchRecipe::BuiltInCompareFiles => Err(
                "This bro uses a built-in runtime and cannot be launched as a command".to_string(),
            ),
        }
    }

    pub(crate) fn output_path(&self, output_path: Option<&str>) -> Result<Option<String>, String> {
        let Some(output) = &self.option.output else {
            return Ok(None);
        };
        let value = output_path
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| missing_output_message_for_label(&output.label))?;
        Ok(Some(value.to_string()))
    }
}

fn write_m3u_playlist(inputs: &[BroInputItem]) -> Result<String, String> {
    let path = std::env::temp_dir().join("fbro_playlist.m3u");
    let mut file =
        std::fs::File::create(&path).map_err(|e| format!("Failed to create playlist: {e}"))?;
    writeln!(file, "#EXTM3U").map_err(|e| format!("Failed to write playlist: {e}"))?;
    for input in inputs {
        // Use file:/// URIs so players like VLC don't misparse "C:/..." as a URL scheme.
        // Paths are already forward-slash normalised; strip any leading slash before
        // prepending the three-slash prefix so both Unix (/home/…) and Windows (C:/…)
        // produce valid file:/// URIs.
        // Stream URLs (remote fbro media) are already valid playlist entries.
        let uri = if is_stream_url(&input.path) {
            input.path.clone()
        } else {
            format!("file:///{}", input.path.trim_start_matches('/'))
        };
        writeln!(file, "{uri}").map_err(|e| format!("Failed to write playlist: {e}"))?;
    }
    path.to_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "Playlist path is not valid UTF-8".to_string())
}

fn is_stream_url(path: &str) -> bool {
    path.starts_with("http://") || path.starts_with("https://")
}

fn missing_output_message(option: &BroOption) -> String {
    option
        .output
        .as_ref()
        .map(|output| missing_output_message_for_label(&output.label))
        .unwrap_or_else(|| "Missing required output".to_string())
}

fn missing_output_message_for_label(label: &str) -> String {
    format!("Missing required output: {label}")
}

fn missing_param_message(option: &BroOption, input_id: &str) -> String {
    option
        .params
        .iter()
        .find(|input| input.id == input_id)
        .map(|input| format!("Missing required input: {}", input.label))
        .unwrap_or_else(|| format!("Missing required input: {input_id}"))
}

#[cfg(test)]
mod playlist_tests {
    use super::*;

    fn item(path: &str) -> BroInputItem {
        BroInputItem {
            path: path.to_string(),
            name: "movie.mkv".to_string(),
            kind: "file".to_string(),
        }
    }

    #[test]
    fn playlist_keeps_stream_urls_and_wraps_local_paths() {
        let playlist = write_m3u_playlist(&[
            item("http://127.0.0.1:4000/__remote_media__/t/remote%3Ax/a.mkv"),
            item("/tmp/b.mkv"),
        ])
        .unwrap();
        let text = std::fs::read_to_string(playlist).unwrap();
        assert!(text.contains("\nhttp://127.0.0.1:4000/__remote_media__/t/remote%3Ax/a.mkv\n"));
        assert!(text.contains("\nfile:///tmp/b.mkv\n"));
    }
}
