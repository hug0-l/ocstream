//! Integration tests for the output package REST routes, materialization of
//! real manifest files, state persistence and protocol commands.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use ocstream::http::{route, AppState};
use ocstream::packages::{PackageType, PACKAGE_DIR, PACKAGE_DIR_ENV};
use ocstream::protocol::handle_command;
use serde_json::{json, Value};

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ocstream-packages-{tag}-{}-{stamp}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn packages_routes_crud_and_materialize_every_package_type() {
    let base = temp_dir("routes");
    std::env::set_var(PACKAGE_DIR_ENV, &base);
    assert_eq!(PACKAGE_DIR, "data/packages");

    let mut state = AppState::new();

    // Empty store.
    let (status, value) = route(&mut state, "GET", "/api/packages", "");
    assert_eq!(status, 200);
    assert_eq!(value["packages"].as_array().unwrap().len(), 0);

    // Create one package per PackageType through POST /api/packages and
    // materialize each with POST /api/packages/{id}/materialize.
    let expected_types = [
        (PackageType::Hls, "hls"),
        (PackageType::Dash, "dash"),
        (PackageType::Rtmp, "rtmp"),
        (PackageType::Mp4, "mp4"),
        (PackageType::YouTubeLive, "youtubelive"),
        (PackageType::FacebookLive, "facebooklive"),
        (PackageType::TransportStream, "transportstream"),
        (PackageType::Cmaf, "cmaf"),
        (PackageType::Periscope, "periscope"),
        (PackageType::RtmpAzure, "rtmpazure"),
        (PackageType::Mp3, "mp3"),
    ];
    let mut ids = Vec::new();
    for (index, (kind, text)) in expected_types.iter().enumerate() {
        assert_eq!(kind.as_str(), *text);
        assert_eq!(PackageType::parse(text), Some(*kind));

        let body = json!({
            "name": format!("{} output", text),
            "package_type": text,
            "channel_id": if index % 2 == 0 { json!(index as u32 + 1) } else { Value::Null },
            "config": {"index": index},
        });
        let (status, created) = route(&mut state, "POST", "/api/packages", &body.to_string());
        assert_eq!(status, 201, "create {text}: {created}");
        let id = created["id"].as_u64().unwrap();
        assert_eq!(id, index as u64 + 1);
        assert_eq!(created["ok"], true);
        assert_eq!(created["package"]["id"], id);
        assert_eq!(created["package"]["name"], format!("{} output", text));
        assert_eq!(created["package"]["package_type"], *text);
        assert_eq!(created["package"]["config"]["index"], index);
        if index % 2 == 0 {
            assert_eq!(created["package"]["channel_id"], index as u64 + 1);
        } else {
            assert!(created["package"]["channel_id"].is_null());
        }
        ids.push(id);

        // GET /api/packages/{id}
        let (status, fetched) = route(&mut state, "GET", &format!("/api/packages/{id}"), "");
        assert_eq!(status, 200);
        assert_eq!(fetched["package"], created["package"]);

        // POST /api/packages/{id}/materialize -> real files under <base>/<id>/
        let (status, materialized) = route(
            &mut state,
            "POST",
            &format!("/api/packages/{id}/materialize"),
            "",
        );
        assert_eq!(status, 200, "materialize {text}: {materialized}");
        assert_eq!(materialized["ok"], true);
        assert_eq!(materialized["id"], id);
        assert_eq!(materialized["package_type"], *text);
        let files: Vec<String> = materialized["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_string())
            .collect();
        assert_eq!(materialized["written"], materialized["files"]);
        let pkg_dir = base.join(id.to_string());
        for file in &files {
            let written = PathBuf::from(file);
            assert!(written.is_file(), "materialized file missing: {file}");
            assert_eq!(
                written.parent().unwrap().canonicalize().unwrap(),
                pkg_dir.canonicalize().unwrap()
            );
        }

        match kind {
            PackageType::Hls => {
                assert_eq!(files.len(), 2, "{files:?}");
                let playlist = fs::read_to_string(pkg_dir.join("index.m3u8")).unwrap();
                assert_eq!(
                    playlist,
                    "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\nseg000000.ts\n#EXT-X-ENDLIST\n"
                );
                assert!(playlist.starts_with("#EXTM3U\n"));
                assert!(playlist.contains("#EXT-X-VERSION:3\n"));
                assert!(playlist.contains("#EXT-X-TARGETDURATION:2\n"));
                assert!(playlist.contains("#EXTINF:2.0,\nseg000000.ts\n"));
                assert!(playlist.ends_with("#EXT-X-ENDLIST\n"));
                let segment = fs::read(pkg_dir.join("seg000000.ts")).unwrap();
                assert_eq!(segment.len(), 188);
                assert_eq!(segment[0], 0x47);
            }
            PackageType::Dash => {
                assert_eq!(files.len(), 1, "{files:?}");
                let manifest = fs::read_to_string(pkg_dir.join("manifest.mpd")).unwrap();
                assert!(manifest.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
                assert!(manifest.contains("<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\""));
                assert!(manifest.contains("type=\"static\""));
                assert!(manifest.contains("<Period"));
                assert!(manifest.trim_end().ends_with("</MPD>"));
                assert_eq!(manifest.matches("<MPD").count(), 1);
                assert_eq!(manifest.matches("</MPD>").count(), 1);
            }
            other => {
                assert_eq!(files.len(), 1, "{files:?}");
                assert!(files[0].ends_with("/descriptor.json"), "{files:?}");
                let text = fs::read_to_string(pkg_dir.join("descriptor.json")).unwrap();
                let descriptor: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(descriptor["id"], id);
                assert_eq!(descriptor["package_type"], other.as_str());
                assert_eq!(descriptor["name"], format!("{} output", other.as_str()));
                assert!(descriptor["descriptor"].as_str().unwrap().contains(other.as_str()));
            }
        }
    }

    // GET /api/packages lists all packages in creation order.
    let (status, listed) = route(&mut state, "GET", "/api/packages", "");
    assert_eq!(status, 200);
    let packages = listed["packages"].as_array().unwrap();
    assert_eq!(packages.len(), expected_types.len());
    assert_eq!(packages[0]["package_type"], "hls");
    assert_eq!(packages[1]["package_type"], "dash");
    assert_eq!(packages[10]["package_type"], "mp3");

    // PUT /api/packages/{id} partial update (type, name, channel_id, config).
    let (status, updated) = route(
        &mut state,
        "PUT",
        "/api/packages/1",
        r#"{"name":"HLS 720p","package_type":"cmaf","channel_id":7,"config":{"dvr":true}}"#,
    );
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["package"]["name"], "HLS 720p");
    assert_eq!(updated["package"]["package_type"], "cmaf");
    assert_eq!(updated["package"]["channel_id"], 7);
    assert_eq!(updated["package"]["config"]["dvr"], true);

    // PUT with null channel_id clears it; omitted fields stay unchanged.
    let (status, updated) = route(
        &mut state,
        "PUT",
        "/api/packages/1",
        r#"{"channel_id":null}"#,
    );
    assert_eq!(status, 200);
    assert!(updated["package"]["channel_id"].is_null());
    assert_eq!(updated["package"]["name"], "HLS 720p");
    assert_eq!(updated["package"]["package_type"], "cmaf");

    // Materializing the updated (CMAFF) package now writes descriptor.json.
    let (status, materialized) =
        route(&mut state, "POST", "/api/packages/1/materialize", "");
    assert_eq!(status, 200);
    assert_eq!(materialized["package_type"], "cmaf");
    assert!(materialized["files"][0].as_str().unwrap().ends_with("/1/descriptor.json"));

    // Validation failures never mutate the store.
    let before = route(&mut state, "GET", "/api/packages", "").1;
    for bad in [
        "",
        "[]",
        r#"{"package_type":"hls"}"#,
        r#"{"name":"X"}"#,
        r#"{"name":"  ","package_type":"hls"}"#,
        r#"{"name":"X","package_type":"bogus"}"#,
        r#"{"name":"X","package_type":"hls","channel_id":0}"#,
        r#"{"name":"X","package_type":"hls","channel_id":"one"}"#,
        r#"{"name":"X","package_type":"hls","config":[1,2]}"#,
    ] {
        let (status, value) = route(&mut state, "POST", "/api/packages", bad);
        assert_eq!(status, 400, "bad create {bad:?}: {value}");
        assert!(value["error"].is_string());
    }
    for bad in [
        r#"{"name":" "}"#,
        r#"{"package_type":"bogus"}"#,
        r#"{"channel_id":0}"#,
        r#"{"config":"nope"}"#,
    ] {
        let (status, _) = route(&mut state, "PUT", "/api/packages/1", bad);
        assert_eq!(status, 400, "bad update {bad:?}");
    }
    assert_eq!(before, route(&mut state, "GET", "/api/packages", "").1);

    // Unknown / malformed ids and wrong methods.
    assert_eq!(route(&mut state, "GET", "/api/packages/abc", "").0, 400);
    assert_eq!(route(&mut state, "GET", "/api/packages/999", "").0, 404);
    assert_eq!(route(&mut state, "PUT", "/api/packages/999", r#"{"name":"x"}"#).0, 404);
    assert_eq!(route(&mut state, "DELETE", "/api/packages/999", "").0, 404);
    assert_eq!(route(&mut state, "POST", "/api/packages/999/materialize", "").0, 404);
    assert_eq!(route(&mut state, "GET", "/api/packages/1/materialize", "").0, 405);
    assert_eq!(route(&mut state, "DELETE", "/api/packages", "").0, 405);

    // DELETE /api/packages/{id} removes one package and leaves the rest.
    let (status, deleted) = route(&mut state, "DELETE", "/api/packages/2", "");
    assert_eq!(status, 200);
    assert_eq!(deleted["ok"], true);
    assert_eq!(deleted["removed"]["package_type"], "dash");
    assert_eq!(route(&mut state, "GET", "/api/packages/2", "").0, 404);
    let (_, listed) = route(&mut state, "GET", "/api/packages", "");
    assert_eq!(listed["packages"].as_array().unwrap().len(), expected_types.len() - 1);

    let _ = fs::remove_dir_all(&base);
    std::env::remove_var(PACKAGE_DIR_ENV);
}

#[test]
fn packages_persist_in_state_snapshot_and_load_back() {
    let dir = temp_dir("persist");
    let state_path = dir.join("state.json");
    let mut state = AppState::load_or_new(&state_path).unwrap();
    assert!(state.packages.is_empty());

    let (status, _) = route(
        &mut state,
        "POST",
        "/api/packages",
        r#"{"name":"Persisted HLS","package_type":"hls","channel_id":3,"config":{"variants":["1080p"]}}"#,
    );
    assert_eq!(status, 201);
    let (status, _) = route(
        &mut state,
        "POST",
        "/api/packages",
        r#"{"name":"Persisted MP3","package_type":"mp3"}"#,
    );
    assert_eq!(status, 201);
    let (status, _) = route(
        &mut state,
        "PUT",
        "/api/packages/1",
        r#"{"name":"Persisted HLS v2"}"#,
    );
    assert_eq!(status, 200);

    // The state file on disk carries the packages snapshot.
    let on_disk: Value = serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
    assert_eq!(on_disk["packages"]["next_id"], 2);
    assert_eq!(on_disk["packages"]["items"].as_array().unwrap().len(), 2);
    assert_eq!(on_disk["packages"]["items"][0]["name"], "Persisted HLS v2");
    assert_eq!(on_disk["packages"]["items"][1]["package_type"], "mp3");

    // Reloading yields an identical JSON snapshot and identical REST views.
    let mut loaded = AppState::load_or_new(&state_path).unwrap();
    assert_eq!(loaded.to_persist_json(), state.to_persist_json());
    let (status_a, body_a) = route(&mut state, "GET", "/api/packages", "");
    let (status_b, body_b) = route(&mut loaded, "GET", "/api/packages", "");
    assert_eq!(status_a, 200);
    assert_eq!(status_b, 200);
    assert_eq!(body_a, body_b);
    assert_eq!(body_a["packages"].as_array().unwrap().len(), 2);
    assert_eq!(body_a["packages"][0]["config"]["variants"][0], "1080p");

    // Deleting through the loaded state persists the removal (id 3 continues).
    let (status, _) = route(&mut loaded, "DELETE", "/api/packages/2", "");
    assert_eq!(status, 200);
    let (status, created) = route(
        &mut loaded,
        "POST",
        "/api/packages",
        r#"{"name":"Persisted RTMP","package_type":"rtmp"}"#,
    );
    assert_eq!(status, 201);
    assert_eq!(created["id"], 3);
    let reloaded = AppState::load_or_new(&state_path).unwrap();
    assert_eq!(reloaded.packages.list().len(), 2);
    assert_eq!(reloaded.packages.get(3).unwrap().package_type, PackageType::Rtmp);
    assert!(reloaded.packages.get(2).is_none());

    // A legacy state document without a `packages` section still loads.
    let mut legacy = on_disk;
    legacy.as_object_mut().unwrap().remove("packages");
    let legacy_state = AppState::from_persist_json(&legacy).unwrap();
    assert!(legacy_state.packages.is_empty());

    // A corrupt packages section is rejected on load.
    let mut corrupt = legacy;
    corrupt["packages"] = json!({"items": [{"id": 1, "name": "X", "package_type": "nope"}]});
    assert!(AppState::from_persist_json(&corrupt).is_err());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn protocol_package_commands_cover_crud_and_validation() {
    let mut state = AppState::default();

    let empty = handle_command(&mut state, r#"{"command":"GetPackages","identifier":"g0"}"#);
    assert_eq!(empty[0]["command"], "GetPackages");
    assert_eq!(empty[0]["identifier"], "g0");
    assert_eq!(empty[0]["data"]["Packages"].as_array().unwrap().len(), 0);

    let bad = handle_command(
        &mut state,
        r#"{"command":"AddPackage","data":{"Name":"X","PackageType":"bogus"}}"#,
    );
    assert!(bad[0]["data"]["Description"]
        .as_str()
        .unwrap()
        .contains("package_type"));
    let bad = handle_command(
        &mut state,
        r#"{"command":"AddPackage","data":{"Name":"","PackageType":"hls"}}"#,
    );
    assert!(bad[0]["data"]["Description"].is_string());
    assert!(state.packages.is_empty());

    let added = handle_command(
        &mut state,
        r#"{"command":"AddPackage","identifier":"a","data":{"Name":"News HLS","PackageType":"hls","ChannelId":2,"Config":{"dvr":true}}}"#,
    );
    assert_eq!(added[0]["identifier"], "a");
    assert_eq!(added[0]["data"]["value"], "1");
    assert_eq!(added[0]["data"]["package"]["package_type"], "hls");
    assert_eq!(added[0]["data"]["package"]["channel_id"], 2);
    assert_eq!(added[0]["data"]["package"]["config"]["dvr"], true);

    // Alternate key spellings (Type / package_type / ChannelId as string).
    let added2 = handle_command(
        &mut state,
        r#"{"command":"AddPackage","data":{"name":"Backup DASH","Type":"dash","ChannelId":"5"}}"#,
    );
    assert_eq!(added2[0]["data"]["value"], "2");
    assert_eq!(added2[0]["data"]["package"]["package_type"], "dash");
    assert_eq!(added2[0]["data"]["package"]["channel_id"], 5);

    let listed = handle_command(&mut state, r#"{"command":"GetPackages"}"#);
    assert_eq!(listed[0]["data"]["Packages"].as_array().unwrap().len(), 2);
    assert_eq!(listed[0]["data"]["Packages"][0]["name"], "News HLS");

    // UpdatePackage: "value" is the package id; ChannelId is a field, not the id.
    let updated = handle_command(
        &mut state,
        r#"{"command":"UpdatePackage","data":{"value":1,"Name":"News CMAF","PackageType":"cmaf","ChannelId":4,"Config":{"dvr":false}}}"#,
    );
    assert_eq!(updated[0]["data"]["value"], "1");
    assert_eq!(updated[0]["data"]["package"]["name"], "News CMAF");
    assert_eq!(updated[0]["data"]["package"]["package_type"], "cmaf");
    assert_eq!(updated[0]["data"]["package"]["channel_id"], 4);
    assert_eq!(updated[0]["data"]["package"]["config"]["dvr"], false);

    let cleared = handle_command(
        &mut state,
        r#"{"command":"UpdatePackage","data":{"Id":1,"ChannelId":null}}"#,
    );
    assert!(cleared[0]["data"]["package"]["channel_id"].is_null());
    assert_eq!(cleared[0]["data"]["package"]["package_type"], "cmaf");

    let bad_update = handle_command(
        &mut state,
        r#"{"command":"UpdatePackage","data":{"value":1,"PackageType":"nope"}}"#,
    );
    assert!(bad_update[0]["data"]["Description"].is_string());
    assert_eq!(state.packages.get(1).unwrap().package_type, PackageType::Cmaf);

    let missing = handle_command(
        &mut state,
        r#"{"command":"UpdatePackage","data":{"value":99,"Name":"x"}}"#,
    );
    assert!(missing[0]["data"]["Description"]
        .as_str()
        .unwrap()
        .contains("not found"));

    let removed = handle_command(
        &mut state,
        r#"{"command":"RemovePackage","data":{"value":2}}"#,
    );
    assert_eq!(removed[0]["data"]["value"], "2");
    assert_eq!(state.packages.list().len(), 1);
    assert!(state.packages.get(2).is_none());
}
