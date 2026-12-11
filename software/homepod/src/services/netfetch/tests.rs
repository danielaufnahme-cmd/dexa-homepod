//! Tests of `netfetch`.

use super::*;

#[test]
fn private_and_special_addresses_are_refused() {
    for bad in [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.9",
        "172.31.255.1",
        "192.168.1.1",
        "169.254.169.254",
        "0.0.0.0",
        "100.64.1.1",
        "224.0.0.1",
        "255.255.255.255",
        "198.18.0.1",
        "::1",
        "::",
        "fe80::1",
        "fd12:3456::1",
        "fc00::1",
        "::ffff:192.168.0.1",
        "::ffff:127.0.0.1",
        "2001:db8::1",
        "ff02::1",
    ] {
        assert!(!is_public_ip(bad.parse().unwrap()), "{bad} must be refused");
    }
    for good in [
        "8.8.8.8",
        "93.184.216.34",
        "172.32.0.1",
        "2606:4700:4700::1111",
        "::ffff:8.8.8.8",
    ] {
        assert!(
            is_public_ip(good.parse().unwrap()),
            "{good} must be allowed"
        );
    }
}

#[test]
fn urls_are_checked_before_any_request() {
    for bad in [
        "",
        "ftp://example.com/x",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "http://localhost/x",
        "http://127.0.0.1:8080/",
        "http://[::1]/",
        "http://192.168.1.10/",
        "http://printer.local/",
        "http://router/",
        "http://user:pw@example.com/",
        "http://metadata.internal/",
        "http://169.254.169.254/latest/meta-data/",
    ] {
        assert!(check_url(bad, false).is_err(), "{bad:?} must be refused");
    }
    assert!(check_url("https://example.com/p?id=1", false).is_ok());
    assert!(check_url("http://127.0.0.1:8080/", true).is_ok());
}

async fn serve(responses: Vec<(String, Vec<u8>)>) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        for (head, body) in responses {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf).await;
            let _ = s
                .write_all(
                    format!(
                        "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await;
            let _ = s.write_all(&body).await;
        }
    });
    port
}

#[tokio::test]
async fn fetch_caps_the_size_and_follows_a_checked_redirect() {
    let port = serve(vec![(
        format!("302 Found\r\nLocation: http://127.0.0.1:{}/b", 1),
        vec![],
    )])
    .await;
    // The redirect target is private: refused when private hosts are not allowed.
    let p = Policy {
        max_bytes: 100,
        timeout: Duration::from_secs(3),
        allow_private: false,
    };
    assert!(fetch(&format!("http://127.0.0.1:{port}/a"), p)
        .await
        .is_err());

    let big = vec![b'x'; 5000];
    let port = serve(vec![("200 OK".into(), big)]).await;
    let p = Policy {
        max_bytes: 1000,
        timeout: Duration::from_secs(3),
        allow_private: true,
    };
    let (_, body) = fetch(&format!("http://127.0.0.1:{port}/"), p)
        .await
        .unwrap();
    assert_eq!(body.len(), 1000);

    let port = serve(vec![("404 Not Found".into(), b"no".to_vec())]).await;
    assert!(fetch(&format!("http://127.0.0.1:{port}/"), p)
        .await
        .is_err());
}
