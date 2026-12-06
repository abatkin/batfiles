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

    let body = Client::new(&forge, REPOSITORY)
        .metadata("/repos/owner/tool")
        .expect("the repository");

    assert_eq!(body, b"{}");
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
    ] {
        assert_eq!(
            resolve(base, location).as_deref(),
            Some(expected),
            "{location}"
        );
    }
    assert_eq!(resolve(base, "ftp://cdn.example.com/x"), None);
}
