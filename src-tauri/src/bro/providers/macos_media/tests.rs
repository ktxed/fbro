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
