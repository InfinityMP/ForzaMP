//! The first-start console names the admin-token file and never prints the token (OD-254 M1
//! follow-up; SERVER.md §6 step 4, ADMIN_API.md §1).

use fi_node::{data, host};

#[test]
fn the_console_notice_names_the_file_and_never_carries_the_token() {
    let dir = tempfile::tempdir().unwrap();
    let folder = data::open(Some(dir.path())).unwrap();
    let made = data::ensure_keys(&folder).unwrap();
    let token = made.token.expect("a first start makes the token");
    assert_eq!(token.len(), 43);
    let file = folder.admin_token();
    assert_eq!(std::fs::read_to_string(&file).unwrap().trim_end(), token);

    let notice = host::token_notice(&file);
    assert!(!notice.contains(&token), "the token reached the console");
    // No window of the token's bytes either (a truncated copy is still a leak).
    assert!(
        token
            .as_bytes()
            .windows(8)
            .all(|w| !notice.contains(std::str::from_utf8(w).unwrap())),
        "a fragment of the token reached the console"
    );
    assert!(notice.contains(&file.display().to_string()));
    assert!(notice.contains("cat") || notice.contains("type"));
}
