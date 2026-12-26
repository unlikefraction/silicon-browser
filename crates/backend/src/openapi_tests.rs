use std::collections::BTreeSet;
use std::path::Path;

use super::*;

/// Routes which are not for other programs: two health checks, the website's own sign-in,
/// two removed routes which answer 410, and this document.
const UNLISTED: [&str; 7] = [
    "get /healthz",
    "get /readyz",
    "post /api/v1/auth/attempts",
    "post /api/v1/auth/attempts/{attempt_id}/exchange",
    "get /api/v1/sessions/{session_id}/logs",
    "post /api/v1/sessions/{session_id}/commands",
    "get /api/v1/openapi.json",
];

fn routes() -> BTreeSet<String> {
    let source = include_str!("server.rs");
    let router = source.split_once("pub fn router(").unwrap().1.split_once(".fallback(").unwrap().0;
    let mut routes = BTreeSet::new();
    for route in router.split(".route(").skip(1) {
        let path = route.split('"').nth(1).unwrap();
        for method in ["get", "post", "patch", "put", "delete"] {
            if route.contains(&format!("{method}(")) {
                routes.insert(format!("{method} {path}"));
            }
        }
    }
    routes
}

#[test]
fn every_route_is_documented_and_nothing_else_is() {
    let document = document();
    let mut documented: BTreeSet<String> = UNLISTED.map(String::from).into();
    for (path, methods) in document["paths"].as_object().unwrap() {
        documented.extend(methods.as_object().unwrap().keys().map(|method| format!("{method} {path}")));
    }
    assert_eq!(documented, routes());
}

#[test]
fn every_reference_leads_somewhere_and_every_field_is_described() {
    let document = document();
    let schemas = document["components"]["schemas"].as_object().unwrap();
    let text = document.to_string();
    for reference in text.split("\"#/components/schemas/").skip(1) {
        let name = reference.split('"').next().unwrap();
        assert!(schemas.contains_key(name), "{name} is missing");
    }
    // Names which say everything on their own.
    let plain = ["name", "title", "url", "page", "format", "error", "results", "rank", "snippet", "published_at"];
    for (name, schema) in schemas {
        let Some(fields) = schema["properties"].as_object() else { continue };
        for (field, schema) in fields {
            let described = schema.get("description").is_some() || schema.get("$ref").is_some();
            let suffix = ["_at", "_id", "_seconds", "_in", "_out"].iter().any(|suffix| field.ends_with(suffix));
            assert!(described || suffix || plain.contains(&field.as_str()), "{name}.{field}");
        }
    }
}

#[test]
fn request_examples_are_accepted_by_the_real_types() {
    fn accepts<T: serde::de::DeserializeOwned + Validate>(value: &Value) {
        serde_json::from_value::<T>(value.clone()).unwrap().validate().unwrap();
    }
    let document = document();
    let example = |method: &str, path: &str| {
        document["paths"][path][method]["requestBody"]["content"]["application/json"]["example"].clone()
    };
    accepts::<ProfileCreate>(&example("post", "/api/v1/profiles"));
    accepts::<ProfileUpdate>(&example("patch", "/api/v1/profiles/{profile_id}"));
    accepts::<ProfileEnd>(&example("post", "/api/v1/profiles/{profile_id}/end"));
    accepts::<SessionCreate>(&example("post", "/api/v1/sessions"));
    accepts::<SessionEnd>(&example("post", "/api/v1/sessions/{session_id}/end"));
    accepts::<LiveRedeemRequest>(&example("post", "/api/v1/sessions/{session_id}/live/redeem"));
    accepts::<SearchRequest>(&example("post", "/api/v1/search"));
    accepts::<FetchRequest>(&example("post", "/api/v1/fetch"));
}

/// The guide is written by hand, so check what a machine can.
#[test]
fn the_guide_names_only_what_exists() {
    let guide = include_str!("../../../docs/API.md");
    let routes = routes();
    for line in guide.lines().filter(|line| line.starts_with("| `")) {
        let Some((method, path)) = line[3..].split_once('`').and_then(|(name, _)| name.split_once(' ')) else {
            continue;
        };
        if path.starts_with("/api/v1/") {
            let shape = |path: &str| {
                path.split('/')
                    .map(|part| if part.starts_with('{') { "{}" } else { part }.to_owned())
                    .collect::<Vec<_>>()
            };
            let known = routes.iter().any(|route| {
                let (known, route) = route.split_once(' ').unwrap();
                known.eq_ignore_ascii_case(method) && shape(route) == shape(path)
            });
            assert!(known, "{method} {path} does not exist");
        }
    }
    // Every operation has its line in the table.
    for route in routes.iter().filter(|route| !UNLISTED.contains(&route.as_str()) && !route.contains("/auth/")) {
        let (method, path) = route.split_once(' ').unwrap();
        let path = path.replace("{profile_id}", "{id}");
        let session = path.replace("{session_id}", "{id}");
        let line = |path: &str| guide.contains(&format!("| `{} {path}` |", method.to_uppercase()));
        assert!(line(&path) || line(&session) || path == "/api/v1/accounts", "{route} is not in the guide");
    }
    let server = concat!(
        include_str!("server.rs"),
        include_str!("server/long_fetch.rs"),
        include_str!("server/recording_storage.rs"),
        include_str!("server/stopping.rs"),
        include_str!("store.rs")
    );
    let errors = guide.split_once("| Status | Codes |").unwrap().1.split_once("\n\n").unwrap().0;
    for row in errors.lines().skip(2) {
        let codes = row.split('|').nth(2).unwrap();
        for code in codes.split('`').skip(1).step_by(2) {
            assert!(server.contains(&format!("\"{code}\"")), "{code} does not exist");
        }
    }
}

/// After an intended change: `UPDATE_OPENAPI=1 cargo test -p silicon-browser-backend openapi`
#[test]
fn the_published_copy_is_current() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/openapi.json");
    let current = serde_json::to_string_pretty(&document()).unwrap() + "\n";
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        std::fs::write(&path, &current).unwrap();
    }
    let published = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(published == current, "docs/openapi.json is out of date; see the comment above this test");
}
