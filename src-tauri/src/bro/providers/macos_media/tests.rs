use super::{find_mpv_program, macos_mpv_bundle_candidates};

#[test]
fn includes_global_applications_bundle_path() {
    let candidates = macos_mpv_bundle_candidates();
    assert!(candidates
        .iter()
        .any(|path| path == "/Applications/mpv.app"));
}

#[test]
fn path_probe_is_safe_when_mpv_is_missing() {
    let _ = find_mpv_program();
}

#[test]
fn includes_macports_bundle_path() {
    assert!(macos_mpv_bundle_candidates()
        .iter()
        .any(|path| path == "/Applications/MacPorts/mpv.app"));
}

#[test]
fn includes_macports_cli_path() {
    assert!(crate::bro::probe::macos_common_cli_candidates(&["mpv"])
        .iter()
        .any(|path| path == "/opt/local/bin/mpv"));
}

#[test]
fn mpv_bundle_launch_uses_open_for_gui_session() {
    let bro = super::macos_bundle_open_bro(
        "native:mpv-bundle:/Applications/MacPorts/mpv.app",
        "mpv",
        "/Applications/MacPorts/mpv.app".to_string(),
        "0.42.0".to_string(),
        crate::bro::providers::mpv_playlist_args(),
    );
    let (program, args, cwd) = bro
        .build_command(
            &[crate::bro::model::BroInputItem {
                path: "/tmp/movie.mkv".to_string(),
                name: "movie.mkv".to_string(),
                kind: "file".to_string(),
            }],
            None,
            &std::collections::HashMap::new(),
        )
        .unwrap();
    assert_eq!(program, "/usr/bin/open");
    assert_eq!(cwd, None);
    assert_eq!(args[0], "-n");
    assert_eq!(args[1], "-a");
    assert_eq!(args[2], "/Applications/MacPorts/mpv.app");
    assert_eq!(args[3], "--args");
    assert_eq!(args[4], "--force-window=yes");
    assert!(args[5].starts_with("--playlist="));
    assert!(args[5].ends_with("fbro_playlist.m3u"));
}
