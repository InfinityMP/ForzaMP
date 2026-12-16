//! `forzamp-server config` (SERVER.md §10): values of the right type, a change checked whole before
//! it is written, a setting back to its default, what the owner wrote by hand kept.

use fi_node::config::{apply, cli, parse};
use fi_node::settings::{ServerToml, Value};
use std::path::Path;

fn args(dir: &Path, list: &[&str]) -> Vec<String> {
    let mut all = vec!["--data".to_owned(), dir.to_str().unwrap().to_owned()];
    all.extend(list.iter().map(|s| (*s).to_owned()));
    all
}

fn set(dir: &Path, list: &[&str]) -> Result<ServerToml, i32> {
    apply(&parse(&args(dir, list)).unwrap()).map_err(|f| f.exit)
}

fn file(dir: &Path) -> ServerToml {
    ServerToml::read(&dir.join("server.toml")).unwrap().unwrap()
}

#[test]
fn a_new_folder_takes_settings_before_its_first_start() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("server");
    set(
        &dir,
        &[
            "name=Friday = club",
            "capacity=24",
            "upnp=false",
            "beholder_url=https://beholder.example.net",
            "public_endpoint=https://play.example.net",
        ],
    )
    .unwrap();
    let toml = file(&dir);
    assert_eq!(toml.text("name"), Some("Friday = club"));
    assert_eq!(toml.int("capacity"), Some(24));
    assert_eq!(toml.bool("upnp"), Some(false));
    assert_eq!(
        toml.text("public_endpoint"),
        Some("https://play.example.net")
    );
}

#[test]
fn an_empty_value_is_the_default_and_the_rest_stays() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("server.toml"),
        "name = \"Club\"\nport = 9000\nregion = \"eu-west\"\n[games]\nfh2 = \"/games/fh2\"\n",
    )
    .unwrap();
    set(dir.path(), &["region=", "identity_url="]).unwrap();
    let toml = file(dir.path());
    assert_eq!(toml.text("region"), None);
    assert_eq!(toml.text("name"), Some("Club"));
    assert_eq!(toml.values.get("port"), Some(&Value::Int(9000)));
    assert_eq!(toml.games["fh2"], "/games/fh2");
}

#[test]
fn a_change_the_server_would_refuse_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    set(dir.path(), &["name=Club"]).unwrap();
    let before = file(dir.path());
    for bad in [
        // Listed, but nowhere to reach it.
        &["beholder_url=https://beholder.example.net"][..],
        &["capacity=5000"],
        &["name=Other", "public_endpoint=play.example.net"],
        &["client_address=trust-me"],
    ] {
        assert_eq!(set(dir.path(), bad), Err(2), "{bad:?}");
        assert_eq!(file(dir.path()), before, "{bad:?}");
    }
}

#[test]
fn bad_arguments_are_exit_2_and_a_missing_folder_is_not_made_to_read_it() {
    let tmp = tempfile::tempdir().unwrap();
    for bad in [
        "colour=red",
        "capacity=many",
        "upnp=yes",
        "name",
        "--bogus",
        "region=a\nport = 1",
    ] {
        assert_eq!(cli(&args(tmp.path(), &[bad])), 2, "{bad}");
    }
    assert!(parse(&args(tmp.path(), &["port=1", "port=2"])).is_err());
    let missing = tmp.path().join("missing");
    assert_eq!(cli(&args(&missing, &["--json"])), 4);
    assert!(!missing.exists());
}
