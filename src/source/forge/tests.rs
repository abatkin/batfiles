use super::*;
use crate::manifest::item::ItemId;

#[cfg(unix)]
mod credentialed;

/// The repository every test asks about.
const REPOSITORY: &str = "owner/tool";

#[test]
fn a_forge_without_credentials_never_sends_one() {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("a local HTTP server");
    let address = format!("http://{}", server.server_addr());
    let forge = Forge {
        name: ItemId::try_from("plain".to_owned()).expect("an ID"),
        origin: address.clone(),
        api: address,
        credentials: Credentials::None,
    };
    let answering = std::thread::spawn(move || {
        let request = server.recv().expect("a request");
        let authorized = request
            .headers()
            .iter()
            .any(|header| header.field.equiv("Authorization"));
        let _ = request.respond(tiny_http::Response::from_string("{}"));
        authorized
    });

    let page = Client::new(&forge, REPOSITORY)
        .metadata("/repos/owner/tool")
        .expect("the repository");

    assert_eq!(page.body, b"{}");
    assert_eq!(page.next, None);
    assert!(!answering.join().expect("the server"), "no Authorization");
}

#[test]
fn a_location_resolves_against_the_url_it_answered() {
    let base = "https://api.example.com/api/v3/repos/a/b?page=2";
    for (location, expected) in [
        (
            "https://cdn.example.com/x?sig=1",
            "https://cdn.example.com/x?sig=1",
        ),
        ("//cdn.example.com/x", "https://cdn.example.com/x"),
        (
            "/api/v3/repositories/1",
            "https://api.example.com/api/v3/repositories/1",
        ),
        ("b2", "https://api.example.com/api/v3/repos/a/b2"),
        (
            "?download=1",
            "https://api.example.com/api/v3/repos/a/b?download=1",
        ),
        ("", "https://api.example.com/api/v3/repos/a/b?page=2"),
        ("#top", "https://api.example.com/api/v3/repos/a/b?page=2"),
    ] {
        assert_eq!(
            resolve(base, location).as_deref(),
            Some(expected),
            "{location}"
        );
    }
    assert_eq!(resolve(base, "ftp://cdn.example.com/x"), None);
    // A scheme names an absolute URL, which takes no host from the base.
    for hostless in ["https:/assets/42", "https:assets/42", "HTTPS:/assets/42"] {
        assert_eq!(resolve(base, hostless), None, "{hostless}");
    }
    assert_eq!(
        resolve(base, "/assets/42").as_deref(),
        Some("https://api.example.com/assets/42")
    );

    // RFC 3986's examples, section 5.4.
    let base = "http://a/b/c/d;p?q";
    for (location, expected) in [
        ("g", "http://a/b/c/g"),
        ("./g", "http://a/b/c/g"),
        ("g/", "http://a/b/c/g/"),
        ("/g", "http://a/g"),
        ("//g", "http://g"),
        ("?y", "http://a/b/c/d;p?y"),
        ("g?y", "http://a/b/c/g?y"),
        ("g#s", "http://a/b/c/g"),
        (";x", "http://a/b/c/;x"),
        ("", "http://a/b/c/d;p?q"),
        (".", "http://a/b/c/"),
        ("./", "http://a/b/c/"),
        ("..", "http://a/b/"),
        ("../g", "http://a/b/g"),
        ("../..", "http://a/"),
        ("../../g", "http://a/g"),
        ("../../../g", "http://a/g"),
        ("/./g", "http://a/g"),
        ("/../g", "http://a/g"),
        ("g.", "http://a/b/c/g."),
        ("..g", "http://a/b/c/..g"),
        ("./../g", "http://a/b/g"),
        ("g/./h", "http://a/b/c/g/h"),
        ("g/../h", "http://a/b/c/h"),
        ("g;x=1/../y", "http://a/b/c/y"),
        ("http://a/b/../g", "http://a/g"),
    ] {
        assert_eq!(
            resolve(base, location).as_deref(),
            Some(expected),
            "{location}"
        );
    }
}

/// What a fixture answers: a status, headers, and a body.
type Reply = (u16, Vec<(&'static str, String)>, &'static str);

/// A forge whose API is a loopback HTTP server under `/api/v3`, answering each request
/// target with what `answer` gives for the API base and the target, until the test process
/// exits.
fn plain_forge(answer: impl Fn(&str, &str) -> Reply + Send + 'static) -> Forge {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("a local HTTP server");
    let address = format!("http://{}/api/v3", server.server_addr());
    let base = address.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let (status, headers, body) = answer(&base, request.url());
            let mut response = tiny_http::Response::from_string(body).with_status_code(status);
            for (name, value) in headers {
                response.add_header(
                    tiny_http::Header::from_bytes(name, value).expect("a valid header"),
                );
            }
            let _ = request.respond(response);
        }
    });
    Forge {
        name: ItemId::try_from("plain".to_owned()).expect("an ID"),
        origin: address.clone(),
        api: address,
        credentials: Credentials::None,
    }
}

#[test]
fn a_page_names_the_next_one_under_the_api_base() {
    let forge = plain_forge(|base, target| match target {
        "/api/v3/repositories/1/releases/2/assets?per_page=100" => (
            200,
            vec![(
                "Link",
                format!(
                    "<{base}/x?page=1>; rel=\"prev\", \
                     <{base}/repositories/1/releases/2/assets?per_page=100&page=2>; rel=\"next\""
                ),
            )],
            "[1]",
        ),
        "/api/v3/relative" => (
            200,
            vec![("Link", "<relative?page=2>; rel=\"next\"".to_owned())],
            "[]",
        ),
        "/api/v3/elsewhere" => (
            200,
            vec![(
                "Link",
                "<http://e.example/p?page=2>; rel=\"next\"".to_owned(),
            )],
            "[]",
        ),
        _ => (200, Vec::new(), "[2]"),
    });
    let client = Client::new(&forge, REPOSITORY);
    let first = client
        .metadata("/repositories/1/releases/2/assets?per_page=100")
        .expect("the first page");
    assert_eq!(first.body, b"[1]");
    let next = first.next.expect("a next page");
    assert_eq!(
        next,
        "/repositories/1/releases/2/assets?per_page=100&page=2"
    );
    assert_eq!(
        client.metadata(&next).expect("the second page").body,
        b"[2]"
    );
    assert_eq!(
        client
            .metadata("/relative")
            .expect("a page")
            .next
            .as_deref(),
        Some("/relative?page=2"),
        "a relative link resolves against the page"
    );

    let error = client
        .metadata("/elsewhere")
        .expect_err("a next page elsewhere is refused")
        .to_string();
    assert!(
        error.contains("its next page is on e.example, outside the API"),
        "{error}"
    );
}

#[test]
fn a_next_link_is_found_among_others_whatever_its_spacing() {
    let mut headers = HeaderMap::new();
    headers.append(
        LINK,
        HeaderValue::from_static(
            "<https://api.e.example/r?page=1>; rel=\"first\",<https://api.e.example/r?page=3>;rel=next",
        ),
    );
    assert_eq!(
        next_page(&headers).as_deref(),
        Some("https://api.e.example/r?page=3")
    );
    assert_eq!(next_page(&HeaderMap::new()), None);
}

#[test]
fn an_exhausted_rate_limit_is_told_apart_from_a_refusal() {
    let forge = plain_forge(|_, target| match target {
        "/api/v3/limited" => (
            403,
            vec![
                ("x-ratelimit-remaining", "0".to_owned()),
                ("x-ratelimit-reset", "1798761600".to_owned()),
            ],
            "{}",
        ),
        "/api/v3/secondary" => (429, vec![("retry-after", "60".to_owned())], "{}"),
        "/api/v3/denied" => (403, vec![("x-ratelimit-remaining", "59".to_owned())], "{}"),
        _ => (502, Vec::new(), ""),
    });
    let client = Client::new(&forge, REPOSITORY);
    let failure = |path| match client.metadata(path).expect_err("a refusal") {
        Error::Forge(error) => error,
        other => panic!("{other}"),
    };

    let limited = failure("/limited");
    assert!(limited.unavailable());
    let message = limited.to_string();
    assert!(
        message.contains("answered 403; its rate limit is exhausted until 2027-01-01T00:00:00Z"),
        "{message}"
    );
    let secondary = failure("/secondary");
    assert!(secondary.unavailable());
    assert!(
        secondary.to_string().contains("retry after 60s"),
        "{secondary}"
    );
    for refused in ["/denied", "/broken"] {
        let error = failure(refused);
        assert!(!error.unavailable(), "{error}");
        assert!(!error.to_string().contains("rate limit"), "{error}");
    }
}

#[test]
fn an_unreachable_api_is_unavailable() {
    let refusing = std::net::TcpListener::bind("127.0.0.1:0").expect("a local socket");
    let address = format!("http://{}", refusing.local_addr().expect("its address"));
    drop(refusing);
    let forge = Forge {
        name: ItemId::try_from("plain".to_owned()).expect("an ID"),
        origin: address.clone(),
        api: address,
        credentials: Credentials::None,
    };
    match Client::new(&forge, REPOSITORY).metadata("/repos/owner/tool") {
        Err(Error::Forge(error)) => assert!(error.unavailable(), "{error}"),
        other => panic!("{other:?}"),
    }
}
