use super::*;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    thread,
};

const PAYLOAD: &[u8] = b"sample installer fixture";
fn asset() -> Value {
    json!({"name":"TM-Setup.exe","state":"uploaded","id":42,"size":PAYLOAD.len(),
           "digest":format!("sha256:{:x}",Sha256::digest(PAYLOAD))})
}
fn metadata(tag: &str) -> Value {
    json!({"tag_name":tag,"prerelease":false,"draft":false,"assets":[asset()]})
}
fn selection(v: Value) -> Result<Latest, String> {
    select(
        serde_json::from_value(v).unwrap(),
        &Version::parse("1.9.2").unwrap(),
    )
}
#[test]
fn only_new_stable_versions_with_the_expected_asset_are_eligible() {
    for tag in ["v1.9.2", "1.8.10", "1.9.2+rebuilt"] {
        assert!(matches!(selection(metadata(tag)), Ok(Latest::Current)));
    }
    for flag in ["prerelease", "draft"] {
        let mut meta = metadata("2.0.0");
        meta[flag] = true.into();
        assert!(matches!(selection(meta), Ok(Latest::NoRelease)));
    }
    assert!(matches!(
        selection(metadata("2.0.0-beta.1")),
        Ok(Latest::NoRelease)
    ));
    assert!(matches!(selection(metadata("v1.10.0")), Ok(Latest::New(_))));
    for (field, value) in [
        ("name", json!("task-manager.exe")),
        ("size", json!(0)),
        ("size", json!(MAX_INSTALLER + 1)),
        ("digest", Value::Null),
        ("digest", json!("sha256:123")),
        ("state", json!("open")),
    ] {
        let mut meta = metadata("2.0.0");
        meta["assets"][0][field] = value;
        assert!(selection(meta).is_err(), "{field}");
    }
    let mut meta = metadata("2.0.0");
    meta["assets"] = json!([asset(), asset()]);
    assert!(selection(meta).is_err());
    assert!(selection(metadata("main")).is_err());
}
#[test]
fn only_exact_https_asset_hosts_without_credentials_or_alternative_ports() {
    assert!(asset_url("https://release-assets.githubusercontent.com/github-production-release-asset/a?signature=test").is_some());
    for url in [
        "https://release-assets.githubusercontent.com.example/a",
        "http://github.com/a",
        "https://api.github.com/a",
        "https://u@github.com/a",
        "https://github.com:8443/a",
        "file:///C:/example",
    ] {
        assert!(asset_url(url).is_none(), "{url}");
    }
}
#[test]
fn interrupted_oversized_or_corrupt_download_is_rejected() {
    let Latest::New(i) = selection(metadata("2.0.0")).unwrap() else {
        panic!()
    };
    let mut corrupt = PAYLOAD.to_vec();
    corrupt[0] ^= 1;
    assert!(i.verify(&PAYLOAD[..PAYLOAD.len() - 1]).is_err());
    assert!(i.verify([PAYLOAD, b"!"].concat().as_slice()).is_err());
    assert!(i.verify(corrupt.as_slice()).is_err());
    assert!(i.verify(PAYLOAD).is_ok());
}

// Only test clients are pointed at a loopback server; production uses the
// fixed GitHub HTTPS endpoint. Inspect the wire requests, not just parsed JSON.
fn fixture(responses: Vec<(u16, Vec<u8>)>) -> (Github, thread::JoinHandle<Vec<String>>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let repo = format!(
        "http://{}/repos/TeriaGroup/TM",
        server.local_addr().unwrap()
    );
    let task = thread::spawn(move || {
        let mut requests = Vec::new();
        for (code, body) in responses {
            let (mut stream, _) = server.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut headers = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                headers.push_str(&line);
            }
            requests.push(headers);
            write!(
                stream,
                "HTTP/1.1 {code} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        }
        requests
    });
    (
        Github {
            repo,
            access: Access::new(Ok(None), Some("fixture-only")).unwrap(),
            client: Client::builder()
                .no_proxy()
                .redirect(redirect::Policy::none())
                .build()
                .unwrap(),
        },
        task,
    )
}
#[test]
fn optional_personal_credentials_do_not_block_bundled_access() {
    let denied = || Err(io::Error::from(io::ErrorKind::PermissionDenied));
    let access = Access::new(denied(), Some("build")).unwrap();
    assert_eq!(access.primary.as_deref(), Some("build"));
    assert!(access.fallback.is_none());
    assert!(Access::new(denied(), None).is_err());
    assert!(Access::new(Ok(None), None).unwrap().primary.is_none());
    let access = Access::new(Ok(Some("same".into())), Some("same")).unwrap();
    assert!(access.fallback.is_none());
}
#[test]
fn denied_personal_credentials_retry_the_release_and_asset_with_bundled_access() {
    let (mut api, server) = fixture(vec![
        (401, vec![]),
        (200, metadata("v9.0.0").to_string().into_bytes()),
        (404, vec![]),
        (200, PAYLOAD.to_vec()),
    ]);
    api.access = Access::new(Ok(Some("personal".into())), Some("build")).unwrap();
    let Latest::New(asset) = api.latest().unwrap() else {
        panic!()
    };
    let mut bytes = Vec::new();
    api.download(&asset, &mut bytes).unwrap();
    assert_eq!(bytes, PAYLOAD);
    let requests = server.join().unwrap();
    for (request, token) in requests
        .iter()
        .zip(["personal", "build", "personal", "build"])
    {
        assert!(
            request
                .to_lowercase()
                .contains(&format!("authorization: bearer {token}\r\n"))
        );
    }
}
#[test]
fn private_release_download_uses_the_asset_api_and_verifies_its_response() {
    let (api, server) = fixture(vec![
        (200, metadata("v9.0.0").to_string().into_bytes()),
        (200, PAYLOAD.to_vec()),
    ]);
    let Latest::New(i) = api.latest().unwrap() else {
        panic!()
    };
    let mut bytes = Vec::new();
    api.download(&i, &mut bytes).unwrap();
    assert_eq!(bytes, PAYLOAD);
    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("GET /repos/TeriaGroup/TM/releases/latest "));
    assert!(requests[1].starts_with("GET /repos/TeriaGroup/TM/releases/assets/42 "));
    assert!(
        requests[1]
            .to_lowercase()
            .contains("accept: application/octet-stream")
    );
    assert!(requests.iter().all(|r| {
        r.to_lowercase()
            .contains("authorization: bearer fixture-only")
    }));
}
#[test]
fn no_releases_is_distinct_from_denied_access() {
    for (status, empty) in [(200, true), (404, false), (403, false)] {
        let (api, server) = fixture(vec![(404, vec![]), (status, b"[]".to_vec())]);
        let result = api.latest();
        if empty {
            assert!(matches!(result, Ok(Latest::NoRelease)))
        } else {
            assert!(result.is_err());
        }
        assert!(server.join().unwrap()[1].contains("/releases?per_page=1 "));
    }
}
