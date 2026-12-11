use std::env;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{
    contains_bytes, detected_game, env_value, files_match, find_proton, host_path_to_wine_z,
    parse_args_from, select_game, Game,
};

#[test]
fn reads_values_from_nul_separated_environment() {
    let environ = b"A=1\0STEAM_COMPAT_DATA_PATH=/tmp/compat data\0B=2\0";
    assert_eq!(
        env_value(environ, b"STEAM_COMPAT_DATA_PATH")
            .unwrap()
            .to_string_lossy(),
        "/tmp/compat data"
    );
}

#[test]
fn default_launch_has_no_required_mode_or_game_flags() {
    let args = parse_args_from(std::iter::empty()).unwrap().unwrap();
    assert_eq!(args.game, None);
    assert!(args.helper_args.is_empty());
}

#[test]
fn poe1_selection_does_not_require_auto_or_debug() {
    let args = parse_args_from([OsString::from("--game"), OsString::from("poe1")].into_iter())
        .unwrap()
        .unwrap();
    assert_eq!(args.game, Some(Game::Poe1));
    assert!(args.helper_args.is_empty());
}

#[test]
fn debug_remains_an_explicit_override() {
    let args = parse_args_from([OsString::from("--debug")].into_iter())
        .unwrap()
        .unwrap();
    assert_eq!(args.game, None);
    assert_eq!(args.helper_args, vec![OsString::from("--debug")]);
}

#[test]
fn auto_flag_remains_backwards_compatible() {
    let args = parse_args_from([OsString::from("--auto")].into_iter())
        .unwrap()
        .unwrap();
    assert_eq!(args.helper_args, vec![OsString::from("--auto")]);
}

#[test]
fn recognizes_only_consistent_game_app_ids() {
    assert_eq!(
        detected_game(b"STEAM_COMPAT_APP_ID=2694490\0OTHER=value\0"),
        Some(Game::Poe2)
    );
    assert_eq!(detected_game(b"SteamAppId=2694490\0"), Some(Game::Poe2));
    assert_eq!(detected_game(b"SteamAppId=238960\0"), Some(Game::Poe1));
    assert_eq!(
        detected_game(b"STEAM_COMPAT_APP_ID=238960\0SteamAppId=238960\0"),
        Some(Game::Poe1)
    );
    assert_eq!(detected_game(b"SteamAppId=1234\0"), None);
    assert_eq!(detected_game(b"OTHER=value\0"), None);
    assert_eq!(
        detected_game(b"STEAM_COMPAT_APP_ID=238960\0SteamAppId=2694490\0"),
        None
    );
    assert_eq!(
        detected_game(b"STEAM_COMPAT_APP_ID=1234\0SteamAppId=238960\0"),
        None
    );
    assert!(Game::Poe1
        .exe_names()
        .contains(&b"PathOfExile_x64.exe".as_slice()));
}

#[test]
fn automatic_game_selection_is_unambiguous_and_defaults_to_poe2() {
    assert_eq!(select_game(None, false, false).unwrap(), Game::Poe2);
    assert_eq!(select_game(None, true, false).unwrap(), Game::Poe1);
    assert_eq!(select_game(None, false, true).unwrap(), Game::Poe2);
    assert!(select_game(None, true, true)
        .unwrap_err()
        .contains("--game"));
}

#[test]
fn explicit_override_wins_even_with_both_games_running() {
    assert_eq!(
        select_game(Some(Game::Poe1), true, true).unwrap(),
        Game::Poe1
    );
    assert_eq!(
        select_game(Some(Game::Poe2), true, true).unwrap(),
        Game::Poe2
    );
    assert_eq!(
        select_game(Some(Game::Poe1), false, true).unwrap(),
        Game::Poe1
    );
}

#[test]
fn finds_game_name_inside_process_command_line() {
    assert!(contains_bytes(
        b"python\0proton\0waitforexitandrun\0PathOfExileSteam.exe\0",
        b"PathOfExileSteam.exe"
    ));
    assert!(!contains_bytes(
        b"some-other-game.exe\0",
        b"PathOfExileSteam.exe"
    ));
}

#[test]
fn selects_executable_proton_tool() {
    let root = unique_temp_dir();
    let first = root.join("SteamLinuxRuntime_4");
    let second = root.join("Proton - Experimental");
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();

    let proton = second.join("proton");
    fs::write(&proton, b"#!/bin/sh\n").unwrap();
    let mut permissions = fs::metadata(&proton).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&proton, permissions).unwrap();

    let tool_paths = env::join_paths([first.as_os_str(), second.as_os_str()]).unwrap();
    assert_eq!(find_proton(&tool_paths), Some(proton));

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn converts_host_config_path_to_wine_z_drive() {
    assert_eq!(
        host_path_to_wine_z(Path::new("/home/test/.config/poe2-auto-flask/config.toml"))
            .unwrap()
            .to_string_lossy(),
        r"Z:\home\test\.config\poe2-auto-flask\config.toml"
    );
}

#[test]
fn compares_helper_payload_contents() {
    let root = unique_temp_dir();
    fs::create_dir_all(&root).unwrap();

    let left = root.join("left.exe");
    let right = root.join("right.exe");
    fs::write(&left, b"same helper").unwrap();
    fs::write(&right, b"same helper").unwrap();
    assert!(files_match(&left, &right).unwrap());

    fs::write(&right, b"different").unwrap();
    assert!(!files_match(&left, &right).unwrap());

    fs::remove_dir_all(root).unwrap();
}

fn unique_temp_dir() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!(
        "poe2-auto-flask-launcher-test-{}-{nanos}",
        std::process::id()
    ))
}
