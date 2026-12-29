use super::*;

fn ask(url: &str, extra: &str) -> (String, String) {
    let url = url::Url::parse(url).unwrap();
    let port = url.port().unwrap();
    raw(
        port,
        &format!(
            "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}\r\n",
            url.path()
        ),
    )
}

fn raw(port: u16, request: &str) -> (String, String) {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut all = String::new();
    stream.read_to_string(&mut all).unwrap();
    let (head, body) = all.split_once("\r\n\r\n").unwrap();
    (head.to_string(), body.to_string())
}

fn site() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| {
        let file = folder.path().join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    write("my site/index.html", "<h1>Hello</h1>");
    write("my site/look.css", "h1 { color: teal }");
    write("my site/data.json", "[1]");
    write("my site/credentials.json", "{}");
    write(".env", "KEY=1");
    write(".git/config.txt", "x");
    write("main.rs", "fn main() {}");
    folder
}

#[test]
fn a_page_comes_with_its_own_files() {
    let folder = site();
    let page = address(folder.path(), Path::new("my site/index.html")).unwrap();
    assert!(is_ours(page.as_str()));
    let (head, body) = ask(page.as_str(), "");
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(head.contains("Content-Type: text/html"), "{head}");
    assert!(head.contains("Content-Security-Policy: sandbox"), "{head}");
    assert!(
        !head.contains("allow-same-origin"),
        "a page has no origin: {head}"
    );
    assert_eq!(body, "<h1>Hello</h1>");

    let beside = |name: &str| page.as_str().replace("index.html", name);
    assert_eq!(ask(&beside("look.css"), "").1, "h1 { color: teal }");
    assert_eq!(
        ask(&beside(""), "").1,
        "<h1>Hello</h1>",
        "a folder is its index"
    );
    let (head, body) = ask(&beside("look.css"), "Range: bytes=0-1\r\n");
    assert!(head.contains("Content-Range: bytes 0-1/18"), "{head}");
    assert_eq!(body, "h1");
}

#[test]
fn what_is_not_a_page_stays_in_the_project() {
    let folder = site();
    let page = address(folder.path(), Path::new("my site/index.html")).unwrap();
    let up = |path: &str| page.as_str().replace("my%20site/index.html", path);
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("a.txt"), "private").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path().join("a.txt"), folder.path().join("a.txt")).unwrap();
    for path in [
        ".env",
        ".git/config.txt",
        "main.rs",
        "a.txt",
        "my%20site/credentials.json",
    ] {
        assert!(ask(&up(path), "").0.starts_with("HTTP/1.1 404"), "{path}");
    }
    let port = url::Url::parse(page.as_str()).unwrap().port().unwrap();
    let secret = page.as_str().split('/').nth(3).unwrap().to_string();
    let told = |path: &str, host: &str| {
        raw(
            port,
            &format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n"),
        )
        .0
    };
    let here = format!("127.0.0.1:{port}");
    for path in [
        format!("/{secret}/../a.txt"),
        format!("/{secret}/%2e%2e/a.txt"),
        format!("/{secret}//etc/hosts"),
        "/guess/my%20site/index.html".to_string(),
    ] {
        assert!(told(&path, &here).starts_with("HTTP/1.1 404"), "{path}");
    }
    let right = format!("/{secret}/my%20site/index.html");
    assert!(told(&right, &here).starts_with("HTTP/1.1 200"));
    assert!(
        told(&right, "evil.example").starts_with("HTTP/1.1 404"),
        "another site's name"
    );
}

#[test]
fn a_page_uses_its_files_without_reading_them() {
    let folder = site();
    let page = address(folder.path(), Path::new("my site/index.html")).unwrap();
    let shared = |name: &str, extra: &str| {
        let url = page.as_str().replace("index.html", name);
        ask(&url, extra).0.contains("Access-Control-Allow-Origin")
    };
    assert!(shared("look.css", "Sec-Fetch-Dest: style\r\n"));
    assert!(!shared("look.css", "Sec-Fetch-Dest: empty\r\n"));
    assert!(!shared("data.json", ""));
    assert!(!shared("index.html", ""));
}

#[test]
fn unsaved_edits_show_until_they_are_saved() {
    let folder = site();
    let name = Path::new("my site/index.html");
    let page = address(folder.path(), name).unwrap();
    set_draft(&folder.path().join(name), Some("<h1>Draft</h1>".into()));
    assert_eq!(ask(page.as_str(), "").1, "<h1>Draft</h1>");
    set_draft(&folder.path().join(name), None);
    assert_eq!(ask(page.as_str(), "").1, "<h1>Hello</h1>");
}

#[test]
fn a_part_of_a_file_is_counted_from_either_end() {
    assert_eq!(span("bytes=2-4", 10), Some(2..5));
    assert_eq!(span("bytes=7-", 10), Some(7..10));
    assert_eq!(span("bytes=-3", 10), Some(7..10));
    assert_eq!(span("bytes=2-99", 10), Some(2..10));
    assert_eq!(span("bytes=10-", 10), None);
    assert_eq!(span("lines=1-2", 10), None);
}
