use super::*;

#[test]
fn domains_accept_bare_hosts_and_deduplicate_https_origins() {
    let domains = normalize_domains(&[
        " OLFS.gitiecgad.cc ".into(),
        "https://olfs.gitiecgad.cc/".into(),
        "https://y6wb.gitiecgad.cc:443".into(),
    ])
    .unwrap();
    assert_eq!(
        domains,
        vec!["https://olfs.gitiecgad.cc", "https://y6wb.gitiecgad.cc"]
    );
    assert_eq!(defaults().domains.len(), DEFAULT_MIRRORS.len() + 1);
    assert!(normalize_domains(&[]).is_err());
}

#[test]
fn domains_accept_and_deduplicate_https_site_prefixes() {
    assert_eq!(
        normalize_domain(" https://EXAMPLE.com/site/mobile/ ").unwrap(),
        "https://example.com/site/mobile"
    );
    assert_eq!(
        normalize_domains(&[
            "https://example.com/site/mobile/".into(),
            "https://EXAMPLE.com:443/site/mobile".into(),
            "https://example.com/site/desktop/".into(),
        ])
        .unwrap(),
        vec![
            "https://example.com/site/mobile",
            "https://example.com/site/desktop",
        ]
    );
}

#[test]
fn domains_reject_non_https_credentials_parameters_and_local_addresses() {
    for value in [
        "http://example.com",
        "http://example.com/site/mobile",
        "ftp://example.com/site/mobile",
        "https://example.com?q=1",
        "https://example.com/site/mobile?q=1",
        "https://user:password@example.com",
        "https://user:password@example.com/site/mobile",
        "https://example.com:8443",
        "https://example.com:8443/site/mobile",
        "https://example.com#fragment",
        "https://example.com/site/mobile#fragment",
        "https://127.0.0.1",
        "https://[::1]",
        "localhost",
        "api.localhost",
        "printer.local",
        "example.com.",
        "invalid",
    ] {
        assert!(normalize_domain(value).is_err(), "accepted {value}");
    }
}

#[test]
fn successful_read_domain_is_reused_without_changing_account_domain() {
    let domains = defaults().domains;
    let mirror = &domains[2];
    let reads = ordered_domains(&domains, Some(mirror), true);
    assert_eq!(&reads[0], mirror);
    assert_eq!(reads.len(), domains.len());
    assert_eq!(
        ordered_domains(&domains, Some(mirror), false),
        vec![domains[0].clone()]
    );
    assert_eq!(
        ordered_domains(&domains, Some("https://removed.example.com"), true),
        domains
    );
}

#[test]
fn rank_probes_puts_fast_working_domains_first_and_keeps_configured_ties() {
    let configured = vec![
        "https://slow.example.com".to_string(),
        "https://failed.example.com".to_string(),
        "https://fast.example.com".to_string(),
        "https://tie.example.com".to_string(),
    ];
    let ranked = rank_probes(
        &configured,
        vec![
            DomainProbe {
                domain: configured[0].clone(),
                ok: true,
                status: Some(200),
                elapsed_ms: 180,
                error: None,
            },
            DomainProbe {
                domain: configured[1].clone(),
                ok: false,
                status: None,
                elapsed_ms: 5,
                error: Some("连接失败".into()),
            },
            DomainProbe {
                domain: configured[2].clone(),
                ok: true,
                status: Some(200),
                elapsed_ms: 30,
                error: None,
            },
            DomainProbe {
                domain: configured[3].clone(),
                ok: true,
                status: Some(200),
                elapsed_ms: 30,
                error: None,
            },
        ],
    );
    assert_eq!(
        ranked
            .iter()
            .map(|probe| probe.domain.as_str())
            .collect::<Vec<_>>(),
        vec![
            "https://fast.example.com",
            "https://tie.example.com",
            "https://slow.example.com",
            "https://failed.example.com",
        ]
    );
}

#[test]
fn damaged_network_settings_are_preserved_and_future_schema_is_not_overwritten() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.local/tests")
        .join(format!("network-{}", crate::downloads::unique_stamp()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("network.json");
    std::fs::write(&path, b"{broken").unwrap();
    let loaded = load_settings_file(&path);
    assert!(loaded.warning.is_some());
    assert_eq!(loaded.settings, defaults());
    let backup = std::fs::read_dir(&dir)
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| entry.file_name().to_string_lossy().contains("corrupt-"))
        .unwrap();
    assert_eq!(std::fs::read(backup.path()).unwrap(), b"{broken");
    let future =
        br#"{"schema_version":99,"domains":["https://future.example.com"],"new_field":true}"#;
    std::fs::write(&path, future).unwrap();
    let loaded = load_settings_file(&path);
    assert!(loaded.warning.is_some());
    assert_eq!(std::fs::read(&path).unwrap(), future);
    let future_shape =
        br#"{"schema_version":99,"domains":{"primary":"https://future.example.com"}}"#;
    std::fs::write(&path, future_shape).unwrap();
    let loaded = load_settings_file(&path);
    assert!(loaded.warning.is_some());
    assert_eq!(std::fs::read(&path).unwrap(), future_shape);
    let custom = NetworkSettings {
        schema_version: 1,
        domains: vec!["https://y6wb.gitiecgad.cc".into()],
    };
    assert!(write_settings_file(&path, &custom).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), future_shape);
    std::fs::remove_file(&path).unwrap();
    write_settings_file(&path, &custom).unwrap();
    assert_eq!(load_settings_file(&path).settings, custom);
}

#[test]
fn mirrors_are_used_only_on_macos() {
    let custom = vec![
        "https://user.example.com".into(),
        "https://backup.example.com".into(),
    ];
    assert_eq!(
        platform_domains(false, &custom, Some(&custom[1]), true),
        vec![PRIMARY_DOMAIN.to_string()]
    );
    assert_eq!(
        platform_domains(true, &custom, Some(&custom[1]), true)[0],
        custom[1]
    );
}

#[test]
fn site_origin_rewrite_preserves_signed_path_and_query_but_leaves_cdn_alone() {
    let source = "https://huangguoai.com/video/117/play?auth_key=abc%2F123&host=huangguoai.com";
    assert!(is_site_origin(source));
    let rewritten = replace_site_origin(source, "https://olfs.gitiecgad.cc").unwrap();
    assert_eq!(
        rewritten,
        "https://olfs.gitiecgad.cc/video/117/play?auth_key=abc%2F123&host=huangguoai.com"
    );
    let cdn = "https://yd-lphu-hls.hzjvlo.cn/videos/a.m3u8?auth_key=abc";
    assert!(!is_site_origin(cdn));
    assert_eq!(
        routed_urls(cdn, true),
        vec![(current_domain(), cdn.to_string())]
    );
}

#[test]
fn site_origin_rewrite_keeps_target_prefix_and_signed_query() {
    let source =
        "https://huangguoai.com/video/117/play?auth_key=abc%2F123&host=huangguoai.com#part";
    assert_eq!(
        replace_site_origin(source, "https://mirror.example.com/site/mobile/").unwrap(),
        "https://mirror.example.com/site/mobile/video/117/play?auth_key=abc%2F123&host=huangguoai.com#part"
    );
    let cdn = "https://cdn.example.com/site/mobile/video.m3u8?auth_key=abc%2F123";
    assert_eq!(
        replace_site_origin(cdn, "https://mirror.example.com/site/mobile"),
        None
    );
    assert_eq!(
        routed_urls(cdn, true),
        vec![(current_domain(), cdn.to_string())]
    );
}

#[test]
fn same_origin_site_url_does_not_duplicate_an_existing_prefix() {
    let source = "https://huangguoai.com/site/mobile/video/117/play?auth_key=abc%2F123";
    assert_eq!(
        replace_site_origin(source, "https://huangguoai.com/site/mobile/").unwrap(),
        source
    );
    let rewritten = replace_site_origin(
        "https://huangguoai.com/video/117/play?auth_key=abc%2F123",
        "https://huangguoai.com/site/mobile",
    )
    .unwrap();
    assert_eq!(rewritten, source);
    assert_eq!(
        replace_site_origin(&rewritten, "https://huangguoai.com/site/mobile").unwrap(),
        source
    );
}

#[test]
fn cross_site_resource_rewrite_strips_longest_configured_prefix() {
    let target = "https://target.example.com/apps/hg/";
    let source = "https://source.example.com/site/mobile/video/117/play?auth_key=abc%2F123&next=%2Fsite%2Fmobile#part";
    let mut configured = vec![
        "https://source.example.com/site".into(),
        "https://source.example.com/site/mobile".into(),
    ];
    let expected = "https://target.example.com/apps/hg/video/117/play?auth_key=abc%2F123&next=%2Fsite%2Fmobile#part";
    assert_eq!(
        rewrite_site_resource(source, target, &configured).as_deref(),
        Some(expected)
    );
    configured.reverse();
    assert_eq!(
        rewrite_site_resource(source, target, &configured).as_deref(),
        Some(expected)
    );
}

#[test]
fn site_resource_prefix_matching_respects_path_segment_boundaries() {
    let target = "https://target.example.com/apps/hg";
    let configured = vec!["https://source.example.com/site/mobile".into()];
    assert_eq!(
        rewrite_site_resource(
            "https://source.example.com/site/mobile",
            target,
            &configured
        )
        .as_deref(),
        Some("https://target.example.com/apps/hg")
    );
    assert_eq!(
        rewrite_site_resource(
            "https://source.example.com/site/mobile-extra/video/117",
            target,
            &configured,
        ),
        None
    );
    let configured_with_parent = vec![
        "https://source.example.com/site".into(),
        "https://source.example.com/site/mobile".into(),
    ];
    assert_eq!(
        rewrite_site_resource(
            "https://source.example.com/site/mobile-extra/video/117",
            target,
            &configured_with_parent,
        )
        .as_deref(),
        Some("https://target.example.com/apps/hg/mobile-extra/video/117")
    );
}

#[test]
fn sibling_site_paths_require_an_explicit_root_on_noncanonical_hosts() {
    let target = "https://target.example.com/apps/hg";
    let sibling = "https://source.example.com/site/desktop/video/117?auth_key=abc%2F123";
    let mut configured = vec!["https://source.example.com/site/mobile".into()];
    assert_eq!(rewrite_site_resource(sibling, target, &configured), None);
    configured.push("https://source.example.com".into());
    assert_eq!(
        rewrite_site_resource(sibling, target, &configured).as_deref(),
        Some("https://target.example.com/apps/hg/site/desktop/video/117?auth_key=abc%2F123")
    );
    assert_eq!(
        rewrite_site_resource(
            "https://cdn.example.com/site/mobile/video/117?auth_key=abc%2F123",
            target,
            &configured,
        ),
        None
    );
}

#[test]
fn primary_and_target_site_bases_are_implicit_and_rewriting_is_idempotent() {
    let target = "https://target.example.com/apps/hg";
    let canonical = "https://huangguoai.com/video/117?auth_key=abc%2F123";
    let rewritten = "https://target.example.com/apps/hg/video/117?auth_key=abc%2F123";
    assert_eq!(
        rewrite_site_resource(canonical, target, &[]).as_deref(),
        Some(rewritten)
    );
    assert_eq!(
        rewrite_site_resource(rewritten, target, &[]).as_deref(),
        Some(rewritten)
    );
    assert_eq!(
        rewrite_site_resource("https://target.example.com/other/video/117", target, &[]),
        None
    );
}

#[tokio::test]
#[ignore = "live read-only mirror probes; requires external network"]
async fn live_default_domains_return_video_lists() {
    let result = probe_domains(&defaults().domains).await;
    assert_eq!(result.probes.len(), defaults().domains.len());
    assert!(result.probes[0].ok, "no default mirror returned a list");
    assert_eq!(
        result.first_working.as_ref(),
        Some(&result.probes[0].domain)
    );
    let feed = crate::net::edge("GET", "/api/videos?page=1&size=1", None, None)
        .await
        .unwrap();
    assert!(feed["items"]
        .as_array()
        .is_some_and(|items| !items.is_empty()));
    println!("active_read_domain={}", current_domain());
}

#[test]
fn playlist_references_respect_mounted_site_and_independent_cdn_roots() {
    let site = "https://mirror.example.com/apps/hg";
    let parent = Url::parse(&format!("{site}/hls/main.m3u8")).unwrap();
    let configured = vec![site.to_owned()];
    for (reference, expected) in [
        ("001.ts", format!("{site}/hls/001.ts")),
        (
            "/media/001.ts?part=a%2Fb",
            format!("{site}/media/001.ts?part=a%2Fb"),
        ),
        ("/apps/hg/media/map.mp4", format!("{site}/media/map.mp4")),
        (
            "//cdn.example.com/a.ts",
            "https://cdn.example.com/a.ts".into(),
        ),
    ] {
        assert_eq!(
            resolve_media_at(&parent, reference, &configured)
                .unwrap()
                .as_str(),
            expected
        );
    }
    let cdn = Url::parse("https://cdn.example.com/sub/stream.m3u8").unwrap();
    assert_eq!(
        resolve_media_at(&cdn, "/a.ts", &configured)
            .unwrap()
            .as_str(),
        "https://cdn.example.com/a.ts"
    );
}
