//! One synthetic regression case per gap of docs/server/od253/T-S2.md §3 and §7 (L1-L14, G1-G5),
//! against `fi_peerdata` (reading the tree's FI_GAME_DATA_DIR for the shape ids and the catalog), plus robustness over truncated and noisy input. Gaps still open
//! (VALIDATORS.md) are pinned as passing, so closing one has to change its case here.

use fi_peerdata::{
    DesignWalk, LIVERY_ANGLE_MAX, LIVERY_DEPTH_MAX, LIVERY_NODES_MAX, LIVERY_PARAMS_MAX,
    LIVERY_PART_STRING_MAX, LIVERY_STRING_MAX, MAX_LIVERY, livery_upload,
};
use fi_peerdata_tests::{Design, Group, Layer, Node, Part, container, design};
use serde_json::json;

/// The design walk of a bare design, sent as the game sends it: its one-chunk container (the
/// container's own cases call `fi_peerdata::livery_design` directly, tests/container.rs).
fn livery_design(bare: &[u8]) -> Result<DesignWalk, fi_peerdata::Refusal> {
    fi_peerdata::livery_design(&container(bare))
}

fn walked(layers: i16) -> DesignWalk {
    DesignWalk {
        number_of_layers: Some(layers),
        complete: true,
    }
}

fn refused(d: &Design) -> &'static str {
    livery_design(&d.bytes()).unwrap_err().reason
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A design whose first side's group holds `nodes`.
fn with_nodes(nodes: Vec<Node>) -> Design {
    let mut d = Design::default();
    d.sides[0].children = vec![Node::Group(Group {
        children: nodes,
        ..Group::default()
    })];
    d
}

// ---- baselines ----

#[test]
fn designs_in_the_real_shape_walk_to_the_end() {
    let d = Design::default();
    assert_eq!(livery_design(&d.bytes()), Ok(walked(2)));
    for v in 0..=5 {
        let d = Design {
            body_version: v,
            ..Design::default()
        };
        assert_eq!(livery_design(&d.bytes()), Ok(walked(2)), "body version {v}");
    }
    // 26 layers over 8 groups, 2 deep, every part present: the real design's shape.
    let mut d = Design::default();
    for side in 0..6 {
        d.sides[side].children = vec![Node::Layer(Layer::default()); 3];
    }
    d.sides[1].children.push(Node::Group(Group {
        children: vec![Node::Layer(Layer::default()); 4],
        ..Group::default()
    }));
    d.sides[2].children.push(Node::Group(Group::default()));
    assert_eq!(d.layers(), 22);
    assert_eq!(livery_design(&d.bytes()), Ok(walked(22)));
    assert_eq!(livery_design(&design(500)), Ok(walked(500)));
    // Absent parts are a single 0 flag.
    let d = Design {
        parts: vec![None; 20],
        ..Design::default()
    };
    assert_eq!(livery_design(&d.bytes()), Ok(walked(2)));
}

// ---- livery gaps ----

/// L1: a header string count up to 2^32-1 (the game resizes the string before reading).
#[test]
fn l1_string_count_is_capped_and_must_fit() {
    for n in [u32::MAX, 0x1000_0000, LIVERY_STRING_MAX + 1] {
        let d = Design {
            string: Vec::new(),
            string_count: Some(n),
            ..Design::default()
        };
        assert_eq!(refused(&d), "livery string", "{n:#x}");
    }
    let d = Design {
        string: vec![b'a'; LIVERY_STRING_MAX as usize],
        ..Design::default()
    };
    assert!(livery_design(&d.bytes()).is_ok());
}

/// L2: a parameter count up to 2^32-1 (resized to count x 16 B before reading); entries are 7 B
/// with a finite value and the last of kind 0x13.
#[test]
fn l2_parameter_entries_are_capped_and_walked() {
    for n in [u32::MAX, 0x1000_0000, LIVERY_PARAMS_MAX + 1, 19] {
        let d = Design {
            params_count: Some(n),
            ..Design::default()
        };
        assert!(refused(&d).starts_with("livery"), "{n:#x}");
    }
    let mut d = Design::default();
    d.params.last_mut().unwrap().0 = 0x12;
    assert_eq!(refused(&d), "livery parameters end");
    let mut d = Design::default();
    d.params[3].2 = f32::NAN;
    assert_eq!(refused(&d), "livery parameter value");
    let d = Design {
        params: vec![(0x13, 0, 0.0); LIVERY_PARAMS_MAX as usize],
        ..Design::default()
    };
    assert!(livery_design(&d.bytes()).is_ok());
    let d = Design {
        params: Vec::new(),
        ..Design::default()
    };
    assert!(livery_design(&d.bytes()).is_ok(), "an empty vector");
}

/// L3: a layer blob length up to 2^32-1 (allocated before the copy), or 0; the tree must end
/// exactly at the blob's end.
#[test]
fn l3_layer_blob_length_must_fit_and_be_walked_whole() {
    for n in [u32::MAX, 0xffff_fff0, 0x0100_0000, 0] {
        let d = Design {
            blob_len: Some(n),
            ..Design::default()
        };
        assert_eq!(refused(&d), "livery layers", "{n:#x}");
    }
    let d = Design {
        blob_trailing: vec![0],
        ..Design::default()
    };
    assert_eq!(refused(&d), "livery layers trailing bytes");
}

/// L4: an id-set count up to 2^32-1 (a loop of that many reads).
#[test]
fn l4_id_set_must_fit() {
    for n in [u32::MAX, 0x2000_0000, 1000] {
        let d = Design {
            id_count: Some(n),
            ..Design::default()
        };
        assert_eq!(refused(&d), "livery ids", "{n:#x}");
    }
    let d = Design {
        ids: (0..500).collect(),
        ..Design::default()
    };
    assert!(livery_design(&d.bytes()).is_ok());
}

/// L5: nesting and node count (the game's traversal grows a heap stack per open group); the walk
/// itself is iterative, so 20,000 levels cannot overflow ours.
#[test]
fn l5_depth_and_nodes_are_capped() {
    let nest = |depth: usize| {
        let mut g = Group {
            children: vec![Node::Layer(Layer::default())],
            ..Group::default()
        };
        for _ in 1..depth {
            g = Group {
                children: vec![Node::Group(g)],
                ..Group::default()
            };
        }
        let mut d = Design::default();
        d.sides[0] = g;
        d
    };
    assert!(livery_design(&nest(LIVERY_DEPTH_MAX).bytes()).is_ok());
    assert_eq!(
        refused(&nest(LIVERY_DEPTH_MAX + 1)),
        "livery layers too many"
    );
    // A deep raw tree past the cap is refused without recursion (built as bytes).
    let mut blob = b"gyvl".to_vec();
    let group = |children: u16, bit: u8| {
        let mut v = [0.0f32, 0.0, 1.0, 0.0]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<u8>>();
        v.push(0);
        v.extend(children.to_le_bytes());
        v.extend(1u32.to_le_bytes());
        v.push(bit);
        v
    };
    // 20,000 levels: as deep as fits under the container's 0x80000 inflated bytes.
    for _ in 0..20_000 {
        blob.extend(group(1, 1));
    }
    let mut bytes = Design::default().bytes();
    let d = Design::default();
    let old = d.blob();
    let at = bytes.windows(old.len()).position(|w| w == old).unwrap();
    bytes.splice(at - 4..at + old.len(), {
        let mut v = u32::try_from(blob.len()).unwrap().to_le_bytes().to_vec();
        v.extend(&blob);
        v
    });
    assert_eq!(
        livery_design(&bytes).unwrap_err().reason,
        "livery layers too many"
    );
    // Node count: one group of more layers (1 byte each at version 2) than the cap.
    let wide = with_nodes(vec![
        Node::Layer(Layer {
            version: 2,
            ..Layer::default()
        });
        LIVERY_NODES_MAX
    ]);
    assert_eq!(refused(&wide), "livery layers too many");
}

/// L6: the angle loop runs when the game writes a design back; every float is finite and angles
/// within the bound, so the loop always ends.
#[test]
fn l6_floats_are_finite_and_angles_bounded() {
    for a in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1e30,
        LIVERY_ANGLE_MAX * 2.0,
    ] {
        let d = with_nodes(vec![Node::Layer(Layer {
            angle: a,
            ..Layer::default()
        })]);
        assert_eq!(refused(&d), "livery layer angle", "{a}");
        let mut d = Design::default();
        d.sides[3].angle = a;
        assert_eq!(refused(&d), "livery group angle", "{a}");
    }
    let d = with_nodes(vec![Node::Layer(Layer {
        floats: [0.0, f32::NAN, 1.0, 1.0, 0.0],
        ..Layer::default()
    })]);
    assert_eq!(refused(&d), "livery layer float");
    let mut d = Design::default();
    d.sides[0].floats[2] = f32::INFINITY;
    assert_eq!(refused(&d), "livery group float");
    let mut d = Design::default();
    d.parts[4] = Some(Part {
        floats: [0.0, f32::NAN, 0.0],
        ..Part::default()
    });
    assert_eq!(refused(&d), "livery part float");
    let d = with_nodes(vec![Node::Layer(Layer {
        angle: -LIVERY_ANGLE_MAX,
        ..Layer::default()
    })]);
    assert!(livery_design(&d.bytes()).is_ok());
}

/// L7 (dropped: the game reads the layer blob raw, no inflate): the blob must start `gyvl`; a
/// chunk-shaped blob is refused as a malformed tree.
#[test]
fn l7_the_layer_blob_is_raw() {
    let d = Design {
        blob_magic: *b"XXXX",
        ..Design::default()
    };
    assert_eq!(refused(&d), "livery layers magic");
    let d = Design {
        blob_magic: [4, 0, 0, 0],
        ..Design::default()
    };
    assert!(livery_design(&d.bytes()).is_err());
}

/// L8: the stored count is the design's own side counts; a negative declared count or a sum past
/// i16 is refused.
#[test]
fn l8_layer_count_comes_from_the_design() {
    let up = |d: &Design, declared: i64| {
        let p = json!({"name": "N", "carId": 512, "numberOfLayers": declared, "data": hex(&container(&d.bytes()))});
        livery_upload(&p).map(|u| u.map(|u| (u.number_of_layers, u.car_id, u.name.to_owned())))
    };
    assert_eq!(
        up(&Design::default(), 0),
        Ok(Some((2, 512, "N".to_owned())))
    );
    assert_eq!(up(&Design::default(), 9).unwrap().unwrap().0, 2);
    assert_eq!(
        up(&Design::default(), -1).unwrap_err().reason,
        "livery layer count"
    );
    for counts in [[u32::MAX; 6], [32_767, 1, 0, 0, 0, 0]] {
        let d = Design {
            side_counts: Some(counts),
            ..Design::default()
        };
        assert_eq!(refused(&d), "livery layer counts");
    }
}

/// L9: versions the game does not write or read, a wrong magic, trailing bytes.
#[test]
fn l9_versions_magics_and_trailing_bytes() {
    for (d, why) in [
        (
            Design {
                outer_version: 2,
                ..Design::default()
            },
            "livery version",
        ),
        (
            Design {
                body_version: 6,
                ..Design::default()
            },
            "livery body version",
        ),
        (
            Design {
                trailing: vec![0],
                ..Design::default()
            },
            "livery trailing bytes",
        ),
    ] {
        assert_eq!(refused(&d), why);
    }
    let mut bad = Design::default().bytes();
    bad[0] = b'X';
    assert_eq!(livery_design(&bad).unwrap_err().reason, "livery magic");
    let mut bad = Design::default().bytes();
    let last = bad.len() - 1;
    bad[last] = b'X';
    assert_eq!(livery_design(&bad).unwrap_err().reason, "livery body magic");
}

/// L10: every optional part is walked (`CLiveryColor`, 35 B and its string); flags other than 0/1
/// are refused.
#[test]
fn l10_optional_parts_are_walked() {
    let d = Design {
        part_flag: Some((7, 2)),
        ..Design::default()
    };
    assert_eq!(refused(&d), "livery parts");
    let d = Design {
        flag: 9,
        ..Design::default()
    };
    assert_eq!(refused(&d), "livery flags");
    // A part cut short.
    let mut bytes = Design {
        body_version: 1,
        ..Design::default()
    }
    .bytes();
    bytes.truncate(bytes.len() - 3);
    assert_eq!(
        livery_design(&bytes).unwrap_err().reason,
        "livery part string"
    );
}

/// The shape ids of the game data (the tests run with the tree's FI_GAME_DATA_DIR).
fn shapes() -> Vec<u16> {
    let dir = std::env::var("FI_GAME_DATA_DIR").expect("FI_GAME_DATA_DIR (.cargo/config.toml)");
    let text =
        std::fs::read_to_string(std::path::Path::new(&dir).join("fh2/livery-shapes.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_u64().unwrap() as u16)
        .collect()
}

/// L11: a layer's shape id must be one of the game's vinyls or decals (fh2/livery-shapes.json).
#[test]
fn l11_shape_ids_come_from_the_game_tables() {
    let ids = shapes();
    assert_eq!(
        ids.len(),
        1733,
        "the union of Livery_VinylsDecals and Livery_Decals"
    );
    let gap = (1..u16::MAX)
        .find(|i| !ids.contains(i) && *i > ids[0])
        .unwrap();
    for bad in [0, 1, gap, ids[ids.len() - 1] + 1, u16::MAX] {
        let d = with_nodes(vec![Node::Layer(Layer {
            shape: bad,
            ..Layer::default()
        })]);
        assert_eq!(refused(&d), "livery layer shape", "{bad}");
    }
    for good in [ids[0], 101, ids[ids.len() - 1]] {
        let d = with_nodes(vec![Node::Layer(Layer {
            shape: good,
            ..Layer::default()
        })]);
        assert!(livery_design(&d.bytes()).is_ok(), "{good}");
    }
    // A layer of version 2 names no shape.
    let d = with_nodes(vec![Node::Layer(Layer {
        version: 2,
        shape: u16::MAX,
        ..Layer::default()
    })]);
    assert!(livery_design(&d.bytes()).is_ok());
}

/// L12: the design's own car (header `+0x94`, loaded when the requester names no car) must be a
/// catalog car; it is never compared with `carId`.
#[test]
fn l12_design_car_is_a_catalog_car() {
    for car in [0, 1, 99_999, u32::MAX] {
        let d = Design {
            car,
            ..Design::default()
        };
        assert_eq!(refused(&d), "livery car", "{car}");
    }
    let p = json!({"carId": 289, "data": hex(&container(&Design::default().bytes()))});
    assert_eq!(livery_upload(&p).unwrap().unwrap().car_id, 289);
}

/// The group's id: a `u64` read when `flags & 1`, before the `flags & 0x10` float.
#[test]
fn group_id_is_read_under_flag_1() {
    for flags in [0x01, 0x10, 0x11] {
        let mut d = Design::default();
        d.sides[0].flags = flags;
        d.sides[4].flags = flags;
        assert!(livery_design(&d.bytes()).is_ok(), "{flags:#x}");
    }
    // The same bytes without the u64 do not walk.
    let mut d = Design::default();
    d.sides[0].flags = 0x01;
    let mut bytes = d.bytes();
    let at = bytes
        .windows(8)
        .position(|w| w == 0x0d25_3000_0000_0001u64.to_le_bytes())
        .unwrap();
    bytes.drain(at..at + 8);
    assert!(livery_design(&bytes).is_err());
}

/// L13: a group's child bitmap is a container the game resizes to its u32 count before reading;
/// it must be exactly `(children + 7) / 8` bytes.
#[test]
fn l13_child_bitmap_count_is_exact() {
    for n in [u32::MAX, 0x1000_0000, 2, 0] {
        let mut d = Design::default();
        d.sides[0].bitmap_count = Some(n);
        assert_eq!(refused(&d), "livery group bitmap", "{n:#x}");
    }
    let d = with_nodes(vec![Node::Layer(Layer::default()); 9]);
    assert!(livery_design(&d.bytes()).is_ok(), "9 children: 2 bytes");
}

/// L14: a part's shader string, resized to its u32 count before reading: at most 256 printable
/// ASCII bytes.
#[test]
fn l14_part_string_is_capped_and_printable() {
    for (string, count) in [
        (Vec::new(), Some(u32::MAX)),
        (Vec::new(), Some(LIVERY_PART_STRING_MAX + 1)),
        (b"ok\0".to_vec(), None),
        (vec![0xc3, 0xa9], None),
    ] {
        let mut d = Design::default();
        d.parts[19] = Some(Part {
            string,
            string_count: count,
            ..Part::default()
        });
        assert_eq!(refused(&d), "livery part string");
    }
    let mut d = Design::default();
    d.parts[0] = Some(Part {
        string: vec![b'x'; LIVERY_PART_STRING_MAX as usize],
        ..Part::default()
    });
    assert!(livery_design(&d.bytes()).is_ok());
}

#[test]
fn livery_upload_keeps_the_route_rules() {
    assert_eq!(livery_upload(&json!({})), Ok(None));
    assert_eq!(livery_upload(&json!({"data": ""})), Ok(None));
    assert_eq!(livery_upload(&json!({"data": "zz"})), Ok(None));
    let over = vec![0u8; MAX_LIVERY + 1];
    assert_eq!(
        livery_upload(&json!({"data": hex(&over)}))
            .unwrap_err()
            .reason,
        "a livery holds 1 to 524288 bytes"
    );
    assert!(livery_upload(&json!({"data": "00ff10"})).is_err());
    let p = json!({"data": hex(&container(&Design::default().bytes()))});
    let kept = livery_upload(&p).unwrap().unwrap();
    assert_eq!((kept.car_id, kept.name, kept.complete), (-1, "", true));
}

// ---- robustness ----

/// Every prefix of a valid design is refused (a walk that stops short is a refusal).
#[test]
fn truncations_are_refused() {
    for v in [1, 2, 3, 4, 5] {
        let d = Design {
            body_version: v,
            ids: vec![1, 2, 3],
            ..Design::default()
        }
        .bytes();
        assert!(livery_design(&d).is_ok());
        for n in 0..d.len() {
            assert!(livery_design(&d[..n]).is_err(), "v{v} prefix {n}");
        }
    }
}

/// Noise over valid shapes never panics (a cheap stand-in for the 24 h fuzz runs).
#[test]
fn noise_never_panics() {
    let mut x = 0x0d25_3000_u64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let base = Design {
        ids: vec![5; 4],
        ..Design::default()
    }
    .bytes();
    for _ in 0..10_000 {
        let mut b = base.clone();
        for _ in 0..(next() % 6 + 1) {
            let i = (next() as usize) % b.len();
            b[i] = next() as u8;
        }
        let _ = livery_design(&b);
    }
}

/// The golden check's own path, over a synthetic directory in the real files' names.
#[test]
fn the_golden_check_runs_on_a_synthetic_directory() {
    let dir = std::env::temp_dir().join(format!("fi-peerdata-golden-{}", std::process::id()));
    let sub = dir.join("Livery_1/revisions/1/data");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(
        sub.join("C_livery"),
        fi_peerdata_tests::container(&design(26)),
    )
    .unwrap();
    let got = fi_peerdata_tests::golden::check_real_dir(&dir, Some(26));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(got, 1);
}

/// The replay corpus check's own path, over a synthetic directory: containers pass and inflate to
/// their bare designs; a bare design is refused.
#[test]
fn the_replay_check_runs_on_a_synthetic_directory() {
    let base = std::env::temp_dir().join(format!("fi-peerdata-replay-{}", std::process::id()));
    let (wrapped, bare) = (base.join("v2"), base.join("bare"));
    std::fs::create_dir_all(&wrapped).unwrap();
    std::fs::create_dir_all(&bare).unwrap();
    for (name, d) in [
        ("design-own.bin", design(26)),
        ("design-real-shape.bin", design(2)),
    ] {
        std::fs::write(wrapped.join(name), container(&d)).unwrap();
        std::fs::write(bare.join(name), &d).unwrap();
    }
    let got = fi_peerdata_tests::golden::check_replay_dir(&wrapped, Some(&bare));
    let refused =
        std::panic::catch_unwind(|| fi_peerdata_tests::golden::check_replay_dir(&bare, None));
    std::fs::remove_dir_all(&base).unwrap();
    assert_eq!(got, 2);
    assert!(refused.is_err(), "a bare design must be refused");
}

/// The kept friends' rows store this as their `validator_version` (LOCAL_SERVER.md §3a.1). A
/// bump is a conscious edit of this test, made together with the rule change that needs it: 2 was
/// OD-253 B3b's review (1 MiB ghost sections, peer score ceilings, no livery thumbnails), 3 is
/// B3c's thumbnail re-encode (CR-S138), 4 is B3d's 409,600 B thumbnail cap (CR-S140), 5 is B3f's
/// livery car rule (catalog, i16, not 1215; CR-S144), 6 is OD-254 M2 S4's vinyl group and tune
/// checks (`fi_peerdata::content`).
#[test]
fn rules_version_is_six() {
    assert_eq!(fi_peerdata::RULES_VERSION, 6);
}
