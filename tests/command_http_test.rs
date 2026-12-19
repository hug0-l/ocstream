use ocstream::http::{route, AppState};

#[test]
fn command_route_maps_protocol_replies() {
    let mut state = AppState::default();
    let (st, body) = route(
        &mut state,
        "POST",
        "/api/command",
        r#"{"command":"GetLiveStreamVersion","identifier":"x1"}"#,
    );
    assert_eq!(st, 200);
    assert_eq!(body["command"], "GetLiveStreamVersion");
    assert_eq!(body["identifier"], "x1");
    assert_eq!(body["data"]["value"], env!("CARGO_PKG_VERSION"));

    let (st, body) = route(
        &mut state,
        "POST",
        "/api/command",
        r#"{"command":"AddChannel","identifier":"a","data":{"Name":"Cam 1","Source":"SDI 1"}}"#,
    );
    assert_eq!(st, 200);
    assert!(body["data"]["value"].is_string());
    assert_eq!(
        route(&mut state, "GET", "/api/channels", "").1["channels"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    assert_eq!(route(&mut state, "GET", "/api/command", "").0, 405);
    assert_eq!(route(&mut state, "POST", "/api/command", "").0, 400);
}
