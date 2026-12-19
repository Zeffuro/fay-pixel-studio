use super::*;

#[test]
fn no_vault_write_if_registration_fails_or_session_stops() {
    let (feed, worker) = Feed::pair();
    assert!(!vault::save(&worker, "test", "a", "b", |_| false));
    drop(feed);
    assert!(!vault::save(&worker, "test", "a", "b", |_| panic!(
        "cancelled"
    )));
}

#[test]
fn desktop_challenge_matches_rfc7636_and_hides_the_verifier() {
    let v = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    let url = authorize("abc", "csrf", v);
    assert!(url.contains("code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
    assert!(url.contains("code_challenge_method=S256"));
    assert!(!url.contains(v) && !url.contains("secret"));
    assert_eq!(nonce().len(), 43);
    assert_ne!(nonce(), nonce());
    assert!(!valid_client("id&state=bad"));
}

#[test]
fn callback_checks_host_path_state_and_parameter_pollution() {
    let good =
        "GET /twitch/callback?state=rnd&code=a%2Bb HTTP/1.1\r\nHost: localhost:17583\r\n\r\n";
    assert_eq!(parse(good, "rnd"), Some(Ok("a+b".into())));
    for bad in [
        "localhost:17583",
        "/twitch",
        "GET",
        "state=rnd",
        "code=a%2Bb",
    ] {
        assert_eq!(parse(&good.replace(bad, "wrong"), "rnd"), None);
    }
    assert_eq!(parse(&good.replace("code=", "code=x&code="), "rnd"), None);
    assert_eq!(
        parse(&good.replace("code=", "error="), "rnd"),
        Some(Err(Failure::Rejected))
    );
    assert!(Tokens::parse(&serde_json::json!({"access_token": "a"})).is_err());
    assert_eq!(
        form(&[("refresh_token", "a+b/=")]),
        "refresh_token=a%2Bb%2F%3D"
    );
}

#[test]
fn actual_loopback_ignores_invalid_then_accepts_expected_redirect() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let (feed, worker) = Feed::pair();
    let task = thread::spawn(move || callback(listener, &worker, "right"));
    for (state, status) in [("wrong", "400"), ("right", "200")] {
        let mut socket = TcpStream::connect(addr).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        write!(
            socket,
            "GET /twitch/callback?state={state}&code=abc HTTP/1.1\r\n"
        )
        .unwrap();
        thread::sleep(Duration::from_millis(130));
        write!(socket, "Host: {HOST}\r\n\r\n").unwrap();
        let mut page = String::new();
        socket.read_to_string(&mut page).unwrap();
        assert!(page.starts_with(&format!("HTTP/1.1 {status}")));
        assert!(!page.contains("abc"));
    }
    assert_eq!(task.join().unwrap(), Ok("abc".into()));
    drop(feed);
}
