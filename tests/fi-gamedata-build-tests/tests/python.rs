//! Byte-for-byte parity with tools/gamedata's Python on the synthetic install. Needs
//! `FI_GAMEDATA_PYTHON`: a Python 3.11+ with pefile (skipped when unset).

use fi_gamedata_build::{Game, Options, build};
use fi_gamedata_build_tests as fx;

fn python() -> Option<String> {
    std::env::var("FI_GAMEDATA_PYTHON")
        .ok()
        .filter(|p| !p.is_empty())
}

use fx::packs;

#[test]
fn the_synthetic_install_builds_the_same_bytes_as_python() {
    let Some(py) = python() else {
        eprintln!("FI_GAMEDATA_PYTHON unset: skipped");
        return;
    };
    // The install always holds br.zip: without the flag neither side reads it.
    for (pt_br, with_packs) in [(false, false), (true, true), (true, false)] {
        let tmp = tempfile::tempdir().unwrap();
        let mount = fx::install(&tmp.path().join("game"), 2500, true);
        // The built-in drivatars' cache: a malformed record, a segment and a curve, 125 in all.
        let mut records = fx::shipped(125);
        records[3].segments = vec![(7, 31), (8, 31)];
        records[4].curves = vec![4];
        records[5].nan = true;
        fx::put_default_cache(&mount, &records);
        let pk = tmp.path().join("packs");
        packs(&pk);
        let packs = with_packs.then_some(pk.as_path());
        let (py_out, rs_out) = (tmp.path().join("py"), tmp.path().join("rs"));
        let br = fx::br_zip(&mount);
        fx::run_python(&py, &mount, &py_out, pt_br.then_some(br.as_path()), packs);
        build(&Options {
            game: Game::Fh2,
            game_dir: mount.clone(),
            out: rs_out.clone(),
            packs: packs.map(Into::into),
            pt_br: pt_br.then_some(fi_gamedata_build::PtBr::Install),
        })
        .unwrap();
        assert_eq!(
            fx::assert_same_tree(&py_out, &rs_out),
            23,
            "21 files (FH3's game settings and keywords tables included), the built-in drivatars and the manifest"
        );
    }
}

#[test]
fn the_built_in_drivatars_are_the_same_bytes_as_python_and_none_without_the_cache() {
    let Some(py) = python() else {
        eprintln!("FI_GAMEDATA_PYTHON unset: skipped");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let mount = fx::install(&tmp.path().join("game"), 40, false);
    let (py_out, rs_out) = (tmp.path().join("py"), tmp.path().join("rs"));
    let opts = |out: &std::path::Path| Options {
        game: Game::Fh2,
        game_dir: mount.clone(),
        out: out.into(),
        packs: None,
        pt_br: None,
    };
    // Without the cache neither side writes the table (22 = 21 files and the manifest).
    fx::run_python(&py, &mount, &py_out, None, None);
    build(&opts(&rs_out)).unwrap();
    assert_eq!(fx::assert_same_tree(&py_out, &rs_out), 22);
    // With it both do, and the stale table of the earlier build is the new one.
    fx::put_default_cache(&mount, &fx::shipped(7));
    fx::run_python(&py, &mount, &py_out, None, None);
    build(&opts(&rs_out)).unwrap();
    assert_eq!(fx::assert_same_tree(&py_out, &rs_out), 23);
    // And removed again by both when the cache goes.
    std::fs::remove_file(mount.join(fi_gamedata_build::drivatars::SOURCE)).unwrap();
    fx::run_python(&py, &mount, &py_out, None, None);
    build(&opts(&rs_out)).unwrap();
    assert_eq!(fx::assert_same_tree(&py_out, &rs_out), 22);
}

#[test]
fn the_fm5_schema_is_the_same_bytes_as_python() {
    let Some(py) = python() else {
        eprintln!("FI_GAMEDATA_PYTHON unset: skipped");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let mount = tmp.path().join("Mount");
    std::fs::create_dir_all(&mount).unwrap();
    std::fs::write(mount.join(fi_gamedata_build::EXECUTABLE), fx::exe()).unwrap();
    std::fs::write(
        mount.join("AppxManifest.xml"),
        r#"<Package><mx:TitleId="7B35D917"/></Package>"#,
    )
    .unwrap();
    let py_json = tmp.path().join("py.json");
    let script = fx::build_py().with_file_name("extract_schema.py");
    let ok = std::process::Command::new(&py)
        .arg("-I")
        .arg(script)
        .arg(mount.join(fi_gamedata_build::EXECUTABLE))
        .arg(&py_json)
        .status()
        .unwrap();
    assert!(ok.success());
    let out = tmp.path().join("rs");
    build(&Options {
        game: Game::Fm5,
        game_dir: mount,
        out: out.clone(),
        packs: None,
        pt_br: None,
    })
    .unwrap();
    assert!(
        std::fs::read(py_json).unwrap() == std::fs::read(out.join("fm5/xtsw-schema.json")).unwrap()
    );
}

/// The mapped image of every `.exe`/`.dll` under `FI_PE_SAMPLES` (any PE files, e.g. a launcher
/// release) equals pefile's `get_memory_mapped_image()`, and extract_schema.py and the port agree
/// on each (both refuse a file that is not a game's).
#[test]
fn pe_images_match_pefile() {
    let (Some(py), Ok(dir)) = (python(), std::env::var("FI_PE_SAMPLES")) else {
        eprintln!("FI_GAMEDATA_PYTHON or FI_PE_SAMPLES unset: skipped");
        return;
    };
    let mut files = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "exe" || x == "dll") {
                files.push(p);
            }
        }
    }
    assert!(!files.is_empty());
    let script = "import sys, hashlib, pefile\nfor p in sys.argv[1:]:\n    img = pefile.PE(p, fast_load=True).get_memory_mapped_image()\n    print(hashlib.sha256(img).hexdigest(), len(img))\n";
    let out = std::process::Command::new(&py)
        .arg("-I")
        .arg("-c")
        .arg(script)
        .args(&files)
        .output()
        .unwrap();
    assert!(out.status.success(), "pefile failed");
    let lines: Vec<String> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines.len(), files.len());
    for (f, want) in files.iter().zip(&lines) {
        let pe = fi_gamedata_build::pe::Pe::parse(&std::fs::read(f).unwrap()).unwrap();
        let got = format!("{} {}", sha256_hex(&pe.image), pe.image.len());
        assert_eq!(&got, want, "{}", f.display());
    }
    eprintln!("{} PE images equal pefile's", files.len());
}

fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// A Python for the scripts that need no pefile: FI_GAMEDATA_PYTHON, else `python3` on PATH.
fn any_python() -> Option<String> {
    python().or_else(|| {
        let ok = std::process::Command::new("python3")
            .arg("-c")
            .arg("pass")
            .status();
        ok.is_ok_and(|s| s.success()).then(|| "python3".to_string())
    })
}

/// Windows' text-mode stdout (the locale's code page, CRLF) must not reach the files:
/// extract_fh2.py and extract_fh2_packs.py write UTF-8 with \n whatever stdout was. The harness
/// gives each script a cp1252/CRLF stdout, as Windows does, and the output must equal Rust's.
#[test]
fn the_python_tools_write_utf8_and_lf_on_a_windows_like_stdout() {
    let Some(py) = any_python() else {
        eprintln!("no Python: skipped");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let mount = fx::install(&tmp.path().join("game"), 50, true);
    let pk = tmp.path().join("packs");
    packs(&pk);
    let rs = tmp.path().join("rs");
    build(&Options {
        game: Game::Fh2,
        game_dir: mount.clone(),
        out: rs.clone(),
        packs: Some(pk.clone()),
        pt_br: Some(fi_gamedata_build::PtBr::Install),
    })
    .unwrap();
    let dir = fx::build_py().parent().unwrap().to_path_buf();
    let harness = "import io, runpy, sys\n\
        sys.stdout = io.TextIOWrapper(open(sys.argv[1], 'wb'), encoding='cp1252', newline='\\r\\n')\n\
        script = sys.argv[2]\n\
        sys.argv = sys.argv[2:]\n\
        try:\n    runpy.run_path(script, run_name='__main__')\n\
        finally:\n    sys.stdout.flush()\n";
    let slt = mount.join("media/stripped/gamedbRC.slt");
    let en = mount.join("media/stripped/stringtables/EN.zip");
    let run = |out: &str, args: &[&std::ffi::OsStr]| {
        let path = tmp.path().join(out);
        let ok = std::process::Command::new(&py)
            .arg("-I")
            .arg("-c")
            .arg(harness)
            .arg(&path)
            .args(args)
            .status()
            .unwrap();
        assert!(ok.success(), "{out}");
        std::fs::read(path).unwrap()
    };
    let script = |name: &str| dir.join(name).into_os_string();
    let catalog = run(
        "catalog.json",
        &[
            script("extract_fh2.py").as_os_str(),
            slt.as_os_str(),
            en.as_os_str(),
            fx::br_zip(&mount).as_os_str(),
        ],
    );
    let parts = run(
        "parts.json",
        &[
            script("extract_fh2.py").as_os_str(),
            "--parts".as_ref(),
            slt.as_os_str(),
        ],
    );
    let packs_json = run(
        "packs.json",
        &[
            script("extract_fh2_packs.py").as_os_str(),
            pk.as_os_str(),
            rs.join("fh2/catalog.json").as_os_str(),
        ],
    );
    for (name, bytes) in [
        ("fh2/catalog.json", catalog),
        ("fh2/parts.json", parts),
        ("fh2/packs.json", packs_json),
    ] {
        assert!(!bytes.contains(&b'\r'), "{name} has CR");
        assert!(std::str::from_utf8(&bytes).is_ok(), "{name} is not UTF-8");
        assert!(
            bytes == std::fs::read(rs.join(name)).unwrap(),
            "{name} differs from Rust"
        );
    }
}
