//! Tests of the slides: feed, cheat sheets, Markdown, deck, markets.

use super::*;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "homepod-slides-{tag}-{}-{}",
        std::process::id(),
        Local::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn feed_is_newest_first_capped_and_persisted() {
    let dir = tmp("feed");
    let path = dir.join("state/notifications.json");
    let mut feed = NotificationFeed::load(path.clone());
    let t0 = Local::now();
    for i in 0..(FEED_MAX + 5) {
        feed.push(
            "Reminder",
            &format!("n{i}"),
            "",
            t0 + chrono::Duration::seconds(i as i64),
        );
    }
    assert_eq!(feed.items().len(), FEED_MAX);
    assert_eq!(
        feed.items()[0].title,
        format!("n{}", FEED_MAX + 4),
        "newest on top"
    );
    assert_eq!(
        feed.items()[FEED_MAX - 1].title,
        "n5",
        "the oldest fell off"
    );
    assert_eq!(feed.items()[0].kind, "reminder");
    assert!(
        feed.push("x", "  ", "", t0).is_none(),
        "empty entries are refused"
    );

    let again = NotificationFeed::load(path.clone());
    assert_eq!(again.items(), feed.items(), "survives a restart");
    let top = again.items()[0].id;
    let mut again = again;
    let n = again
        .push("alert", "after restart", "", Local::now())
        .unwrap();
    assert!(n.id > top, "ids keep counting up");
    assert!(again.remove(n.id));
    assert!(!again.remove(n.id));
    again.clear();
    assert!(NotificationFeed::load(path).items().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn package_changes_only_notify_real_moves() {
    let mut item = PackageItem {
        id: 1,
        carrier: "DHL".into(),
        tracking: "JD0001".into(),
        label: "Raspberry Pi 5".into(),
        status: PackageStatus::OutForDelivery,
        source: "manual".into(),
        updated: Local::now(),
        note: String::new(),
    };
    assert_eq!(
        package_change(None, &item),
        None,
        "first sight is not a change"
    );
    assert_eq!(
        package_change(Some(PackageStatus::OutForDelivery), &item),
        None
    );
    assert_eq!(
        package_change(Some(PackageStatus::InTransit), &item),
        Some((
            "Raspberry Pi 5".into(),
            "Out for Delivery Today · DHL".into()
        ))
    );
    item.status = PackageStatus::Unknown;
    assert_eq!(package_change(Some(PackageStatus::InTransit), &item), None);
}

#[test]
fn cheat_names_are_sanitised() {
    assert_eq!(
        sanitize_cheat_name("GPIO pinout.md").as_deref(),
        Some("GPIO-pinout.md")
    );
    assert_eq!(
        sanitize_cheat_name("../../etc/passwd.md").as_deref(),
        Some("passwd.md")
    );
    assert_eq!(
        sanitize_cheat_name("C:\\Users\\x\\keys.TXT").as_deref(),
        Some("keys.txt")
    );
    assert_eq!(
        sanitize_cheat_name("photo.JPEG").as_deref(),
        Some("photo.jpeg")
    );
    assert_eq!(
        sanitize_cheat_name(".hidden.md").as_deref(),
        Some("hidden.md")
    );
    assert_eq!(
        sanitize_cheat_name("naïve résumé.md").as_deref(),
        Some("nave-rsum.md")
    );
    for bad in [
        "",
        "notes",
        "evil.sh",
        "x.md.exe",
        ".md",
        "...md",
        "../",
        "a..b.md",
        &format!("{}.md", "a".repeat(90)),
    ] {
        assert_eq!(sanitize_cheat_name(bad), None, "{bad:?}");
    }
}

#[test]
fn cheat_sheets_seed_list_save_read_and_remove() {
    let data = tmp("cheats");
    let dir = cheat_dir(&data);
    assert!(seed_starter_sheets(&dir).unwrap());
    assert!(!seed_starter_sheets(&dir).unwrap(), "only the first time");
    let list = list_cheatsheets(&dir);
    assert_eq!(
        list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["desktop-mode-keys.md", "pi5-gpio-pinout.md"]
    );
    assert_eq!(list[1].title, "Pi 5 GPIO pinout");
    let v = read_cheatsheet(&dir, "pi5-gpio-pinout.md");
    assert!(v.error.is_empty());
    let table = v.blocks.iter().find(|b| b.kind == MdKind::Table).unwrap();
    let row = table
        .text
        .lines()
        .find(|l| l.starts_with("17 "))
        .unwrap_or_default();
    assert!(
        row.contains(" 11 ") && row.contains("POWER button") && row.ends_with("[buttons] power"),
        "{}",
        table.text
    );

    assert!(save_cheatsheet(&dir, "x.png", b"not a png").is_err());
    assert!(save_cheatsheet(&dir, "x.md", &[0xff, 0xfe]).is_err());
    assert!(save_cheatsheet(&dir, "x.md", &vec![b'a'; CHEAT_MAX_BYTES + 1]).is_err());
    assert!(save_cheatsheet(&dir, "x.exe", b"hi").is_err());
    let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    assert_eq!(
        save_cheatsheet(&dir, "My Board.PNG", &png).unwrap(),
        "My-Board.png"
    );
    let img = read_cheatsheet(&dir, "My-Board.png");
    assert_eq!(img.kind, "image");
    assert!(img.image_path.ends_with("cheatsheets/My-Board.png"));
    assert_eq!(
        read_cheatsheet(&dir, "../state/deck.json").error,
        "Unknown cheat sheet"
    );
    assert_eq!(
        read_cheatsheet(&dir, "gone.md").error,
        "This cheat sheet is gone"
    );

    assert!(remove_cheatsheet(&dir, "My-Board.png").unwrap());
    assert!(!remove_cheatsheet(&dir, "My-Board.png").unwrap());
    assert!(
        dir.join(".removed/My-Board.png").is_file(),
        "kept aside, not destroyed"
    );
    assert_eq!(list_cheatsheets(&dir).len(), 2, "the bin is not listed");
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn markdown_blocks_parse() {
    let md = "# Title\n\nSome **bold** and `code` with [a link](http://x).\nSecond line.\n\n## Lists\n- one\n- two\n  continued\n  - nested\n1. first\n2) second\n\n```sh\nls -la\n  indented\n```\n\n| Key | Action |\n|-----|:------:|\n| SUPER + Q | Close |\n| F | Full \\| screen |\n\n---\n> quoted\n> more\n#### Deep\n";
    let b = parse_markdown(md);
    let kinds: Vec<MdKind> = b.iter().map(|b| b.kind).collect();
    use MdKind::*;
    assert_eq!(
        kinds,
        [
            Heading, Paragraph, Heading, Bullet, Bullet, Bullet, Numbered, Numbered, Code, Table,
            Rule, Quote, Heading
        ]
    );
    assert_eq!((b[0].text.as_str(), b[0].level), ("Title", 1));
    assert_eq!(b[1].text, "Some bold and code with a link. Second line.");
    assert_eq!(b[4].text, "two continued");
    assert_eq!((b[5].level, b[5].marker.as_str()), (1, "•"));
    assert_eq!((b[7].marker.as_str(), b[7].text.as_str()), ("2.", "second"));
    assert_eq!(b[8].text, "ls -la\n  indented");
    assert_eq!(
        b[9].text,
        "Key        Action\n------------------------\nSUPER + Q  Close\nF          Full | screen"
    );
    assert_eq!(b[11].text, "quoted more");
    assert_eq!(b[12].level, 3, "levels above 3 count as 3");
    assert!(parse_markdown("").is_empty());
    assert_eq!(parse_markdown("```\nunclosed").len(), 1);
}

#[test]
fn deck_defaults_validate_and_wol_packet() {
    let d = default_deck();
    let actions: Vec<&TileAction> = d.iter().map(|t| &t.action).collect();
    for want in [
        TileAction::ScreenshotQr,
        TileAction::Wol,
        TileAction::RestartPc,
        TileAction::AudioSwitch,
        TileAction::LockPc,
    ] {
        assert!(actions.contains(&&want), "{want:?}");
    }
    assert_eq!(
        actions
            .iter()
            .filter(|a| matches!(a, TileAction::Macro { .. }))
            .count(),
        3
    );
    assert_eq!(d.len(), 8, "the default deck fills the 4x2 grid");
    assert_eq!(
        validate_deck(d.clone()).unwrap(),
        d,
        "defaults are valid as they are"
    );
    let json = serde_json::to_value(&d[5]).unwrap();
    assert_eq!(
        json["action"],
        serde_json::json!({"kind": "macro", "id": "media_pause"})
    );

    let mut two = vec![d[0].clone(), d[0].clone()];
    two[1].id = String::new();
    two[1].color = "red".into();
    let v = validate_deck(two).unwrap();
    assert_eq!(v[1].id, "screenshot-qr");
    assert_eq!(v[1].color, "#d99b5e");
    let mut bad = d[5].clone();
    bad.action = TileAction::Macro {
        id: "rm -rf /".into(),
    };
    assert!(validate_deck(vec![bad]).is_err());
    assert!(validate_deck(vec![d[0].clone(); DECK_MAX_TILES + 1]).is_err());

    assert_eq!(
        parse_mac("AA:bb:cc:dd:ee:0f"),
        Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x0f])
    );
    assert_eq!(parse_mac("aa-bb-cc-dd-ee-0f"), parse_mac("aabbccddee0f"));
    assert_eq!(parse_mac("aa:bb:cc"), None);
    assert_eq!(parse_mac("zz:bb:cc:dd:ee:ff"), None);
    let p = magic_packet([1, 2, 3, 4, 5, 6]);
    assert_eq!(&p[..6], &[0xff; 6]);
    for rep in 0..16 {
        assert_eq!(&p[6 + rep * 6..12 + rep * 6], &[1, 2, 3, 4, 5, 6]);
    }
    assert!(
        send_wol(&DesktopConfig::default()).is_err(),
        "no MAC configured"
    );
}

#[test]
fn tickers_validate() {
    assert_eq!(normalize_ticker(" nvda ").as_deref(), Some("NVDA"));
    for ok in ["BTC-USD", "BRK.B", "^GSPC", "EURUSD=X", "7203.T"] {
        assert!(normalize_ticker(ok).is_some(), "{ok}");
    }
    for bad in [
        "",
        "-NVDA",
        "NVDA-",
        "AB CD",
        "TOOLONGTICKER1",
        "A/B",
        "<script>",
    ] {
        assert_eq!(normalize_ticker(bad), None, "{bad:?}");
    }
    assert_eq!(parse_pair("eur/usd"), Some(("EUR".into(), "USD".into())));
    assert_eq!(parse_pair("EUR/EUR"), None);
    assert_eq!(parse_pair("EURO/USD"), None);
}

#[test]
fn yahoo_chart_parses_defensively() {
    let ok = r#"{"chart":{"result":[{"meta":{"currency":"USD","symbol":"NVDA","regularMarketPrice":181.5,
        "chartPreviousClose":175.0,"previousClose":176.0,"regularMarketTime":1765300000,"shortName":"NVIDIA Corporation"},
        "timestamp":[1,2,3,4],"indicators":{"quote":[{"close":[176.5,null,180.25,181.5]}]}}],"error":null}}"#;
    let q = parse_yahoo_chart(ok).unwrap();
    assert_eq!(
        (q.symbol.as_str(), q.name.as_str(), q.currency.as_str()),
        ("NVDA", "NVIDIA Corporation", "USD")
    );
    assert_eq!(q.price, 181.5);
    assert!(
        (q.change_pct - (181.5 - 176.0) / 176.0 * 100.0).abs() < 1e-9,
        "previousClose wins"
    );
    assert_eq!(q.spark, vec![176.5, 180.25, 181.5], "nulls are skipped");
    assert_eq!(q.at, 1_765_300_000);

    let no_prev = r#"{"chart":{"result":[{"meta":{"symbol":"X","regularMarketPrice":2.0},"indicators":{"quote":[{}]}}]}}"#;
    let q = parse_yahoo_chart(no_prev).unwrap();
    assert_eq!((q.change_pct, q.spark.clone()), (0.0, vec![2.0]));
    let long: Vec<String> = (1..=100).map(|i| i.to_string()).collect();
    let many = format!(
        r#"{{"chart":{{"result":[{{"meta":{{"symbol":"X","regularMarketPrice":100}},"indicators":{{"quote":[{{"close":[{}]}}]}}}}]}}}}"#,
        long.join(",")
    );
    let q = parse_yahoo_chart(&many).unwrap();
    assert_eq!(q.spark.len(), SPARK_POINTS);
    assert_eq!((q.spark[0], *q.spark.last().unwrap()), (1.0, 100.0));

    let err = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found, symbol may be delisted"}}}"#;
    assert!(parse_yahoo_chart(err)
        .unwrap_err()
        .to_string()
        .contains("delisted"));
    assert!(parse_yahoo_chart("<html>429</html>").is_err());
    assert!(
        parse_yahoo_chart(r#"{"chart":{"result":[{"meta":{"regularMarketPrice":0}}]}}"#).is_err()
    );
}

#[test]
fn frankfurter_series_parses() {
    let json = r#"{"amount":1.0,"base":"EUR","start_date":"2026-12-01","end_date":"2026-12-08",
        "rates":{"2026-12-08":{"CZK":25.0,"USD":1.06},"2026-12-01":{"CZK":25.4,"USD":1.04},"2026-12-05":{"CZK":25.2,"USD":1.05}}}"#;
    let rows = parse_frankfurter_series(json).unwrap();
    assert_eq!(rows.len(), 2);
    let czk = &rows[0];
    assert_eq!(
        (czk.symbol.as_str(), czk.currency.as_str(), czk.price),
        ("EUR/CZK", "CZK", 25.0)
    );
    assert_eq!(
        czk.spark,
        vec![25.4, 25.2, 25.0],
        "dates sorted oldest first"
    );
    assert!((czk.change_pct - (25.0 - 25.2) / 25.2 * 100.0).abs() < 1e-9);
    assert_eq!(rows[1].symbol, "EUR/USD");
    assert!(rows[1].at > 0);
    assert!(parse_frankfurter_series(r#"{"base":"EUR","rates":{}}"#).is_err());
    assert!(parse_frankfurter_series(r#"{"message":"not found"}"#).is_err());
}

#[test]
fn watchlist_add_remove_persist() {
    let data = tmp("watch");
    let bus = Bus::new();
    let svc = SlidesService::new_in(bus.clone(), &Config::default(), &data);
    assert_eq!(
        svc.watchlist(),
        DEFAULT_WATCHLIST.map(String::from).to_vec()
    );
    assert!(svc.watch_add("bad ticker").is_err());
    let l = svc.watch_add("tsla").unwrap();
    assert_eq!(l.last().map(String::as_str), Some("TSLA"));
    assert_eq!(svc.watch_add("TSLA").unwrap().len(), 7, "no duplicates");
    assert!(svc.watch_remove("nvda").unwrap());
    assert!(!svc.watch_remove("nvda").unwrap());
    let again = SlidesService::new_in(bus, &Config::default(), &data);
    assert_eq!(
        again.watchlist(),
        ["AAPL", "GOOGL", "MSFT", "AMZN", "BTC-USD", "TSLA"]
    );
    for t in ["A", "B", "C", "D", "E", "F"] {
        let _ = again.watch_add(t);
    }
    assert!(again.watch_add("G").is_err(), "capped at {WATCHLIST_MAX}");
    let snap = again.market_snapshot();
    assert_eq!(
        snap.fx
            .iter()
            .map(|q| q.symbol.as_str())
            .collect::<Vec<_>>(),
        ["EUR/USD", "EUR/CZK"]
    );
    assert_eq!(snap.stocks.len(), WATCHLIST_MAX);
    assert_eq!(snap.stocks[0].at, 0, "never fetched");
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn default_deck_has_eight_tiles_but_a_saved_deck_is_kept_as_it_is() {
    let bus = crate::bus::Bus::new();
    let empty = tmp("deck-default");
    let svc = SlidesService::new_in(bus.clone(), &Config::default(), &empty);
    assert_eq!(svc.deck().len(), 8);
    assert_eq!(svc.deck(), default_deck());

    // A deck saved by the owner (three tiles) loads unchanged: no eighth tile is added to it.
    let custom = tmp("deck-custom");
    std::fs::create_dir_all(custom.join("state")).unwrap();
    let mine = vec![
        tile("wake", "Wake PC", "power", "#6aa86a", TileAction::Wol),
        tile("lock", "Lock", "lock", "#8f8fa8", TileAction::LockPc),
        tile(
            "notes",
            "Notes",
            "star",
            "#d99b5e",
            TileAction::Macro { id: "notes".into() },
        ),
    ];
    std::fs::write(
        custom.join("state").join("deck.json"),
        serde_json::to_string(&mine).unwrap(),
    )
    .unwrap();
    let svc = SlidesService::new_in(bus, &Config::default(), &custom);
    assert_eq!(svc.deck(), mine);
    let _ = std::fs::remove_dir_all(empty);
    let _ = std::fs::remove_dir_all(custom);
}
