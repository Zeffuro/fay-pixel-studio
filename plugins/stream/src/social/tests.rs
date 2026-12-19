use super::*;
use serde_json::json;

#[test]
#[ignore = "reads public brand profiles from external providers"]
fn public_brand_profiles() {
    let mut failures = Vec::new();
    for platform in Platform::ALL {
        let mut p = Profile::new(platform);
        p.username = platform.name().to_ascii_lowercase();
        let result = p.fetch_metrics(&Credentials::default(), || false);
        println!("{} {result:?}", platform.name());
        if result.is_err() {
            failures.push(platform);
        }
    }
    assert!(
        failures.is_empty(),
        "Unavailable public counts {failures:?}"
    );
}

fn profile(platform: Platform) -> Profile {
    let mut profile = Profile::new(platform);
    profile.username = " @DemO ".into();
    profile.normalized()
}

#[test]
fn public_requests_cannot_change_host_or_accept_unsupported_sources() {
    for platform in Platform::ALL {
        let mut p = profile(platform);
        for name in [
            "",
            "a?",
            "..",
            "a#b",
            "someone/x",
            "a@bad",
            "ab\ncd",
            "https://url",
            ".first",
        ] {
            p.username = name.into();
            assert_eq!(p.validate(&Credentials::default()), Err(Error::Handle));
        }
        p.username = "a-b".into();
        assert_eq!(
            p.validate(&Credentials::default()).is_ok(),
            platform == Platform::YouTube
        );
    }
    let mut p = profile(Platform::Twitch);
    p.source = Source::Official;
    assert_eq!(p.validate(&Credentials::default()), Err(Error::Unavailable));
    let p = profile(Platform::Instagram);
    assert_eq!(p.pages()[0], "https://www.instagram.com/demo/embed/");
    assert_eq!(
        p.fetch(&Credentials::default(), || true),
        Err(Error::Unavailable)
    );
}

#[test]
fn youtube_requires_matching_canonical_and_marks_only_large_subscriber_counts_approximate() {
    let mut p = profile(Platform::YouTube);
    let html = r#"<link rel="canonical" href="https://vidiq.com/youtube-stats/channel/@demo/">
    <i data-channel-evidence="{&quot;subscribers&quot;:1250,&quot;views&quot;:4500}">"#;
    assert_eq!(
        page::parse(&p, html),
        Ok(Count {
            value: 1250,
            approximate: true
        })
    );
    assert!(page::parse(&p, &html.replace("@demo", "@other")).is_err());
    let direct = r#"<link rel="canonical" href="https://www.youtube.com/@demo">
    <script>{"@type":"ProfilePage","url":"https://www.youtube.com/@demo","interactionStatistic":[
        {"interactionType":{"@type":"FollowAction"},"userInteractionCount":"999"}]}</script>"#;
    assert_eq!(
        page::parse(&p, direct),
        Ok(Count {
            value: 999,
            approximate: false
        })
    );
    p.metric = Metric::Views;
    assert_eq!(
        page::parse(&p, html),
        Ok(Count {
            value: 4500,
            approximate: false
        })
    );
    assert!(page::parse(&p, direct).is_err());
}

#[test]
fn youtube_channel_id_requires_matching_profile_owner_and_nested_follow_count() {
    let mut p = profile(Platform::YouTube);
    let html = r#"<link rel="canonical" href="https://www.youtube.com/channel/UCabcdefghijklmnopqrstuv">
    <script type="application/ld+json">{"@type":"ProfilePage",
      "url":"https://www.youtube.com/channel/UCabcdefghijklmnopqrstuv",
      "interactionStatistic":[{"interactionType":{"@type":"FollowAction"},"userInteractionCount":"914000"}],
      "mainEntity":{"@type":"Person","url":"https://www.youtube.com/channel/UCabcdefghijklmnopqrstuv",
        "alternateName":"@Demo","interactionStatistic":[{"@type":"InteractionCounter",
          "interactionType":{"@type":"FollowAction"},"userInteractionCount":"323"}]}}</script>"#;
    assert_eq!(
        page::parse(&p, html),
        Ok(Count {
            value: 323,
            approximate: false
        })
    );
    for wrong in [
        html.replace("@Demo", "@other"),
        html.replace("alternateName", "name"),
        html.replacen("UCa", "UCA", 2),
        html.replacen("UCa", "UCA", 1),
        html.replace("323", "hidden"),
        html.replace("channel/", "watch/"),
    ] {
        assert!(page::parse(&p, &wrong).is_err());
    }
    p.metric = Metric::Videos;
    assert!(page::parse(&p, html).is_err());
}

#[test]
fn twitch_escaped_state_keeps_count_bound_to_its_login() {
    let users = json!([
        {"login": "another", "followers": {"totalCount": 523}},
        {"login": "DEMO", "followers": {"totalCount": 0}}
    ]);
    let html = format!(
        "<script>push([1,{}]);</script>",
        json!(format!("x:{users}"))
    );
    let p = profile(Platform::Twitch);
    assert_eq!(page::parse(&p, &html).unwrap().value, 0);
    assert!(page::parse(&p, &html.replace("DEMO", "demo2")).is_err());
    assert!(page::parse(&p, &html.replace(":0", ":-1")).is_err());
}

#[test]
fn instagram_prefers_exact_matching_link_then_embed_and_rejects_rounded_metadata() {
    let mut p = profile(Platform::Instagram);
    let meta = r#"<meta property="og:description" content="45.1K Followers, 1,419 Following, 412 Posts - Name (@demo)">"#;
    assert_eq!(p.saved_instagram(meta.as_bytes()), Err(Error::Rounded));
    assert_eq!(
        page::parse(&p, meta),
        Ok(Count {
            value: 45_100,
            approximate: true
        })
    );
    assert!(page::parse(&p, &meta.replace("demo", "other")).is_err());
    for (number, value) in [
        ("1,23M", 1_230_000),
        ("4.56789K", 4567),
        ("2B", 2_000_000_000),
    ] {
        assert_eq!(
            page::parse(&p, &meta.replace("45.1K", number)),
            Ok(Count {
                value,
                approximate: true
            })
        );
    }
    for invalid in ["4.2.3K", "invalidM", "-2K", "18446744073709551615B"] {
        assert_eq!(
            page::parse(&p, &meta.replace("45.1K", invalid)),
            Err(Error::Unavailable)
        );
    }
    let exact = meta.replace("45.1K", "23");
    assert_eq!(page::parse(&p, &exact).unwrap().value, 23);
    assert!(
        page::parse(
            &p,
            &exact.replace("Name", "Alice (@alice) on Instagram: Partner")
        )
        .is_err()
    );
    assert!(
        page::parse(
            &p,
            &format!(r#"<link rel="canonical" href="https://www.instagram.com/alice/">{exact}"#)
        )
        .is_err()
    );
    let links = r#"<a href="/other/followers/"><span title="800.000"></span></a>
        <a href="/demo/following/"><span title="1.025"></span></a>
        <a href="https://www.instagram.com/demo/followers/"><span title="45.123"></span></a>
        <a href="https://evil.example/demo/followers/"><span title="23"></span></a>"#;
    assert_eq!(
        page::parse(&p, &format!("{meta}{links}")).unwrap().value,
        45123
    );
    let data = json!({
        "context": {"username": "demo", "followers_count": 44529, "posts_count": 412}
    });
    let embed = format!(
        "<script>var publicProfile = {};</script>",
        json!(data.to_string())
    );
    assert_eq!(page::parse(&p, &embed).unwrap().value, 44529);
    assert!(page::parse(&p, &embed.replace("demo", "other")).is_err());
    p.metric = Metric::Following;
    assert_eq!(page::parse(&p, meta).unwrap().value, 1419);
    p.metric = Metric::Posts;
    assert_eq!(page::parse(&p, meta).unwrap().value, 412);
}

#[test]
fn instagram_refresh_tries_the_embed_before_rejecting_rounded_profile_metrics() {
    use std::sync::{Arc, Mutex};
    use ureq::{
        Body, SendBody,
        http::{Request, Response},
        middleware::MiddlewareNext,
    };

    let paths = Arc::new(Mutex::new(Vec::new()));
    let requests = paths.clone();
    let agent = ureq::Agent::config_builder()
        .middleware(move |request: Request<SendBody>, _: MiddlewareNext| {
            let uri = request.uri();
            assert_eq!(uri.host(), Some("www.instagram.com"));
            assert!(!request.headers().contains_key("authorization"));
            requests.lock().unwrap().push(uri.path().to_owned());
            let profile = r#"<meta property="og:description" content="45K Followers, 1,419 Following, 412 Posts - Name (@demo)">"#;
            let status = if uri.path() == "/demo/embed/" { 404 } else { 200 };
            Ok(Response::builder().status(status).body(Body::builder().data(profile)).unwrap())
        })
        .build()
        .new_agent();
    let mut p = profile(Platform::Instagram);
    assert_eq!(
        p.public_metrics(true, || false, &agent),
        Err(Error::Rounded)
    );
    assert_eq!(*paths.lock().unwrap(), ["/demo/embed/", "/demo/"]);
    p.metric = Metric::Following;
    let metrics = p.public_metrics(true, || false, &agent).unwrap();
    assert_eq!(
        metrics,
        [
            (
                Metric::Following,
                Count {
                    value: 1419,
                    approximate: false
                }
            ),
            (
                Metric::Posts,
                Count {
                    value: 412,
                    approximate: false
                }
            ),
        ]
    );
}

#[test]
fn tiktok_checks_path_user_and_metric_before_accepting_data() {
    let mut p = profile(Platform::TikTok);
    let html = r#"<script id="__FRONTITY_CONNECT_STATE__">{"source":{"data":{"/embed/@demo/":
        {"userInfo":{"uniqueId":"demo","followerCount":44805,"heartCount":1000}}}}}</script>"#;
    assert_eq!(page::parse(&p, html).unwrap().value, 44805);
    let metrics = p
        .collect_metrics(true, |profile| page::parse(profile, html))
        .unwrap();
    assert_eq!(
        metrics
            .iter()
            .map(|(m, c)| (*m, c.value))
            .collect::<Vec<_>>(),
        [(Metric::Followers, 44805), (Metric::Likes, 1000)]
    );
    assert!(page::parse(&p, &html.replace("@demo", "@another")).is_err());
    assert!(page::parse(&p, &html.replace("\"demo\"", "\"other\"")).is_err());
    let meta = r#"<meta name="description" content="Person (@demo) has 12,345 TikTok followers">"#;
    assert_eq!(page::parse(&p, meta).unwrap().value, 12345);
    p.metric = Metric::Likes;
    assert_eq!(p.pages().len(), 1);
    assert_eq!(page::parse(&p, html).unwrap().value, 1000);
    p.metric = Metric::Videos;
    assert!(page::parse(&p, html).is_err());
}

#[test]
fn official_and_blade_require_credentials_account_and_unsigned_values() {
    let header = private_header("secret").unwrap();
    assert!(header.is_sensitive() && !format!("{header:?}").contains("secret"));
    assert_eq!(private_header("secret\r\nheader"), Err(Error::Credentials));
    let credentials = Credentials {
        client: "client".into(),
        token: "secret".into(),
    };
    let mut p = profile(Platform::TikTok);
    p.source = Source::Official;
    assert_eq!(p.validate(&Credentials::default()), Err(Error::Credentials));
    p.validate(&credentials).unwrap();
    assert!(
        p.api_url()
            .unwrap()
            .ends_with("fields=username%2Cfollower_count")
    );
    let mut data = json!({
        "data": {"user": {"follower_count": 44805, "username": "demo"}},
        "error": {"code": "ok"}
    });
    assert_eq!(p.api_count(&data).unwrap().value, 44805);
    data["error"]["code"] = "denied".into();
    assert!(p.api_count(&data).is_err());
    data["error"]["code"] = "ok".into();
    data["data"]["user"]["username"] = "wrong".into();
    assert!(p.api_count(&data).is_err());
    p.platform = Platform::Instagram;
    assert_eq!(p.validate(&credentials), Err(Error::Account));
    p.account = "123456789".into();
    p.validate(&credentials).unwrap();
    assert!(p.api_url().unwrap().contains("business_discovery.username"));
    let minimal = json!({"business_discovery": {"followers_count": 44805}});
    assert_eq!(
        p.api_count(&minimal),
        Ok(Count {
            value: 44805,
            approximate: false
        })
    );
    for wrong in [
        json!({"id": "99999", "business_discovery": {"followers_count": 44805}}),
        json!({"business_discovery": {"username": "other", "followers_count": 44805}}),
        json!({"business_discovery": {"username": null, "followers_count": 44805}}),
    ] {
        assert_eq!(p.api_count(&wrong), Err(Error::Unavailable));
    }
    let data = json!({"business_discovery": {"username": "demo", "followers_count": 15}});
    assert_eq!(p.api_count(&data).unwrap().value, 15);
    p.metric = Metric::Following;
    assert_eq!(p.validate(&credentials), Err(Error::Account));
    p.username.clear();
    assert_eq!(
        p.api_count(&json!({"id": "123456789", "follows_count": 14}))
            .unwrap()
            .value,
        14
    );
    assert!(
        p.api_count(&json!({"id": "123456789", "follows_count": -14}))
            .is_err()
    );
    p.source = Source::Blade;
    p.username = "demo".into();
    assert!(!p.api_url().unwrap().contains("secret"));
    let mut data = json!({
        "status": {"success": true},
        "data": {"id": {"username": "demo"}, "statistics": {"total": {"following": 5}}}
    });
    assert_eq!(p.api_count(&data).unwrap().value, 5);
    data["data"]["id"]["username"] = "else".into();
    assert!(p.api_count(&data).is_err());
}

#[test]
fn redirects_and_oversized_responses_are_rejected_without_exposing_body() {
    for (status, limit) in [(302, 20), (200, 2)] {
        let response = ureq::http::Response::builder()
            .status(status)
            .body(ureq::Body::builder().data("private"))
            .unwrap();
        assert_eq!(read(Ok(response), limit), Err(Error::Network));
    }
}
