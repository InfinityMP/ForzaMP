//! The UDP proof vectors of the TypeScript mirror (packages/contracts/fixtures/udp-proof-v1.json)
//! match HMAC-SHA256 computed here. Private: the mirror never leaves this repository.

use fi_auth::b64;

#[test]
fn independent_fiup_vectors_match_hmac_sha256() {
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/udp-proof-v1.json")).unwrap();
    assert_eq!(fixture["syntheticOnly"], true);
    let key = b64::std_decode(fixture["keyBase64"].as_str().unwrap()).unwrap();
    let vectors = fixture["vectors"].as_array().unwrap();
    assert_eq!(vectors.len(), 8);
    for v in vectors {
        let hex = v["payloadHex"].as_str().unwrap();
        let payload: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        let mut mac = Hmac::<Sha256>::new_from_slice(&key).unwrap();
        mac.update(v["domain"].as_str().unwrap().as_bytes());
        mac.update(&payload);
        assert_eq!(
            fi_auth::hex(&mac.finalize().into_bytes()),
            v["macHex"].as_str().unwrap()
        );
        assert_eq!(payload.len() + 32, v["bytes"].as_u64().unwrap() as usize);
    }
}

/// OD-253 kind 2 (`launcher`, the pool socket): the kind 1 vectors with byte 6 = 2.
#[test]
fn kind2_launcher_vectors_match_hmac_sha256() {
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/udp-proof-v1-kind2.json")).unwrap();
    assert_eq!(fixture["syntheticOnly"], true);
    let key = b64::std_decode(fixture["keyBase64"].as_str().unwrap()).unwrap();
    let vectors = fixture["vectors"].as_array().unwrap();
    assert_eq!(vectors.len(), 4);
    for (i, v) in vectors.iter().enumerate() {
        let hex = v["payloadHex"].as_str().unwrap();
        let payload: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(&payload[..4], b"FIUP");
        assert_eq!(payload[5] as usize, i + 1, "types 1..4 in order");
        assert_eq!(payload[6], 2, "kind launcher");
        let mut mac = Hmac::<Sha256>::new_from_slice(&key).unwrap();
        mac.update(v["domain"].as_str().unwrap().as_bytes());
        mac.update(&payload);
        assert_eq!(
            fi_auth::hex(&mac.finalize().into_bytes()),
            v["macHex"].as_str().unwrap()
        );
        assert_eq!(payload.len() + 32, v["bytes"].as_u64().unwrap() as usize);
    }
}
