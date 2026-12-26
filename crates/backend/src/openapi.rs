//! The public description of this API, built from the types it really uses.
//!
//! `docs/openapi.json` is a copy for the website and for readers of the repository.
//! A test keeps the copy, the router and this description the same.

use std::sync::LazyLock;

use chrono::{DateTime, TimeDelta, TimeZone as _, Utc};
use schemars::JsonSchema;
use schemars::generate::{SchemaGenerator, SchemaSettings};
use serde_json::{Map, Value, json};
use silicon_browser_shared::endpoints::{BROWSER_BACKEND_URL, BROWSER_URL};
use silicon_browser_shared::*;

const PROFILE: &str = "01a2ab33-7c26-7fe3-826c-5df812a60a0c";
const SESSION: &str = "01a2ab44-059a-7620-9d6a-ca93830eec87";
const OWNER: &str = "550e8400-e29b-41d4-a716-446655440000";
const OTHER: &str = "550e8400-e29b-41d4-a716-446655440001";

static DOCUMENT: LazyLock<String> =
    LazyLock::new(|| serde_json::to_string(&document()).expect("the document is plain JSON"));

/// The document as it is served, with the addresses of this website and this backend.
pub fn served(website: &str, backend: &str) -> String {
    DOCUMENT.replace(BROWSER_BACKEND_URL, backend).replace(BROWSER_URL, website)
}

/// Reads and writes differ in what is required, so each has its own generator.
struct Schemas {
    requests: SchemaGenerator,
    responses: SchemaGenerator,
}

impl Schemas {
    fn new() -> Self {
        let settings = || SchemaSettings::draft2020_12().with(|to| to.definitions_path = "/components/schemas".into());
        Self {
            requests: settings().for_deserialize().into_generator(),
            responses: settings().for_serialize().into_generator(),
        }
    }
    fn reads<T: JsonSchema>(&mut self) -> Value {
        self.requests.subschema_for::<T>().to_value()
    }
    fn returns<T: JsonSchema>(&mut self) -> Value {
        self.responses.subschema_for::<T>().to_value()
    }
    fn all(mut self) -> Map<String, Value> {
        let mut all = self.requests.take_definitions(true);
        all.extend(self.responses.take_definitions(true));
        all
    }
}

struct Operation {
    method: &'static str,
    path: &'static str,
    id: &'static str,
    tag: &'static str,
    summary: &'static str,
    description: &'static str,
    body: Option<(Value, Value)>,
    data: Value,
    example: Value,
    errors: &'static [Failure],
    kind: Kind,
}

type Failure = (u16, &'static str, &'static str);

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Needs no access token.
    Public,
    Plain,
    /// Takes `limit` and `cursor`, and `filter` where the grammar is given.
    List(Option<&'static str>),
    /// Takes `Idempotency-Key`.
    Create,
}

const SESSION_FILTER: &str = "`is:active|ended|expired|incognito|mine`, `for:<account>`, `name:<pattern>`, \
    `description:<pattern>`. Join steps with `->`, for example `is:active -> name:invoice*`.";
const RECORDING_FILTER: &str = "`contains:<text>`, `profile:<profile id>`, `for:<account>`, `name:<pattern>`, \
    `description:<pattern>`, `is:incognito|mine|shared`. Join steps with `->`.";
const USAGE_FILTER: &str = "`between:DD-MM-YYYY=DD-MM-YYYY`, `for:<account>`. Join steps with `->`.";

const NOT_FOUND: Failure = (404, "not_found", "It does not exist, or this account may not see it.");
const INVALID: Failure = (400, "invalid_request", "A field is missing or not allowed. `fields` may name it.");
const JSON: Failure =
    (400, "invalid_json", "The body is not the JSON this operation takes. Unknown fields are refused.");
const PROVIDER: Failure = (502, "provider_failure", "The browser provider answered with something unusable.");
const PROVIDER_LIMIT: Failure = (429, "provider_rate_limited", "The browser provider asked to slow down.");
const PROVIDER_DOWN: Failure = (503, "provider_unavailable", "The browser provider could not be reached.");
const RUNNING: Failure =
    (409, "request_in_progress", "The first request with this `Idempotency-Key` is still running.");
const REUSED: Failure = (409, "idempotency_key_reused", "This `Idempotency-Key` belongs to a different request.");
const NOT_ACTIVE: Failure = (409, "session_not_active", "The session has ended.");
const STATE: Failure = (409, "invalid_state", "Not possible in its present state, which `details.status` names.");
const ARCHIVE: Failure =
    (503, "archive_unavailable", "The archive did not take the request. Try again in a few minutes.");
const STOPPING: Failure = (
    503,
    "session_stopping",
    "Another request is stopping it already, and the browser provider has not answered yet. Try again after \
     `Retry-After`.",
);
const NO_DISCOVERY: Failure = (503, "search_unavailable", "Search and fetch are switched off on this server.");
const UNSUPPORTED: Failure = (501, "provider_unsupported", "An option which is not supported yet. Leave it out.");
const BAD_SEARCH: Failure = (400, "invalid_provider_request", "The search provider cannot take this request.");
const QUEUE: Failure = (503, "provider_queue_full", "Too many requests are waiting. Try again after `Retry-After`.");
const REJECTED: Failure = (401, "accounts_rejected", "Silicon Accounts refused the token. Sign in again.");

fn at(hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 25, hour, minute, 0).single().expect("a real date")
}

fn wire(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).expect("examples are plain JSON")
}

fn location() -> ProxyLocation {
    ProxyLocation { code: "de".into(), name: "Germany".into(), country: Some("DE".into()) }
}

fn profile() -> Profile {
    let grant =
        |id: &str, name: &str| AccessGrant { selector: format!("@{id}"), id: Some(name.into()), pending: false };
    Profile {
        id: PROFILE.into(),
        name: "Finance inbox".into(),
        fingerprint: "sbf_5d1f0c9ab2e84c77a1e3b60d92f4c815".into(),
        location: location(),
        access: AccessList::new([format!("@{OWNER}"), format!("@{OTHER}")]).expect("valid IDs"),
        access_grants: vec![grant(OWNER, "c:alice"), grant(OTHER, "si:scout")],
        owner_id: OWNER.into(),
        sessions_run: 12,
        status: ProfileStatus::Active,
        created_at: at(8, 0),
        ended_at: None,
        end_note: None,
    }
}

fn usage_cost() -> UsageCost {
    let usd = |micros| Money { currency: "USD".into(), micros };
    UsageCost {
        browser: usd(6_000),
        proxy_in: usd(0),
        proxy_out: usd(0),
        proxy_unclassified: usd(21_000),
        total: usd(27_000),
    }
}

fn session() -> Session {
    Session {
        id: SESSION.into(),
        profile_id: Some(PROFILE.into()),
        incognito: false,
        location: Some(location()),
        language: Some(PageLanguage::default()),
        name: "Download invoices".into(),
        description: "Collect the December invoices from the supplier portal".into(),
        status: SessionStatus::Active,
        initiator_id: OWNER.into(),
        participant_ids: vec![OWNER.into()],
        ttl: SessionTtl::Minutes30,
        started_at: at(9, 0),
        expires_at: at(9, 30),
        ended_at: None,
        end_note: None,
        usage: UsageTotal { sessions: 1, ..UsageTotal::default() },
    }
}

fn ended_session() -> Session {
    let usage = UsageTotal {
        sessions: 1,
        browser_seconds: 360,
        proxy_bytes_unclassified: 4_200_000,
        cost: usage_cost(),
        ..UsageTotal::default()
    };
    Session {
        status: SessionStatus::Ended,
        ended_at: Some(at(9, 6)),
        end_note: Some("Saved 14 invoices".into()),
        usage,
        ..session()
    }
}

fn recording() -> Recording {
    Recording {
        session_id: SESSION.into(),
        profile_id: Some(PROFILE.into()),
        incognito: false,
        session_name: "Download invoices".into(),
        session_description: "Collect the December invoices from the supplier portal".into(),
        owner_id: OWNER.into(),
        participant_ids: vec![OWNER.into()],
        briefcase_path: String::new(),
        briefcase_link: Some("https://recordings.example/video.mp4?signature=…".into()),
        delivery_error: None,
        duration_seconds: 360,
        size_bytes: 0,
        status: RecordingStatus::Available,
        created_at: at(9, 0),
        trashed_at: None,
        purge_at: Some(at(9, 0) + TimeDelta::days(180)),
        storage: Some(RecordingStorage::Ready),
        ready_until: Some(at(9, 0) + TimeDelta::days(1)),
        requested_at: None,
    }
}

fn usage() -> Usage {
    Usage {
        session_id: SESSION.into(),
        started_at: at(9, 0),
        principal_ids: vec![OWNER.into()],
        browser_seconds: 360,
        proxy_bytes_in: 0,
        proxy_bytes_out: 0,
        proxy_bytes_unclassified: 4_200_000,
        cost: usage_cost(),
    }
}

fn auth_session() -> AuthSession {
    AuthSession {
        access_token: "eyJhbGciOi….eyJzdWIiOi….c2lnbmF0dXJl".into(),
        refresh_token: "sar_…".into(),
        expires_at: at(9, 30),
        identity: identity(),
        services: services(),
    }
}

fn identity() -> Identity {
    Identity {
        id: OWNER.into(),
        name: "c:alice".into(),
        kind: IdentityKind::Carbon,
        tags: vec![],
        verified_aliases: vec![],
    }
}

fn services() -> Vec<String> {
    ["profile", "proxy", "session", "recording", "usage", "search", "fetch"].map(String::from).to_vec()
}

fn live(url: &str) -> Value {
    wire(LiveLink { session_id: SESSION.into(), url: url.into(), expires_at: at(9, 30) })
}

fn token_body(field: &str, prefix: &str, description: &str) -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": [field, "contract_version"],
        "properties": {
            field: { "type": "string", "pattern": format!("^{prefix}"), "description": description },
            "contract_version": { "const": 2, "description": "Always 2." }
        }
    })
}

fn operations(schemas: &mut Schemas) -> Vec<Operation> {
    macro_rules! operation {
        ($method:literal $path:literal $id:literal $tag:literal $kind:expr,
         $summary:literal, $description:expr,
         $(body $body:ty => $sent:expr,)? $(raw $raw:expr => $raw_sent:expr,)?
         returns $data:ty => $example:expr, errors $errors:expr) => {{
            #[allow(unused_mut, unused_assignments)]
            let mut body = None;
            $(body = Some((schemas.reads::<$body>(), $sent));)?
            $(body = Some(($raw, $raw_sent));)?
            Operation {
                method: $method, path: $path, id: $id, tag: $tag, summary: $summary, description: $description,
                body, data: schemas.returns::<$data>(), example: wire($example), errors: $errors, kind: $kind,
            }
        }};
    }
    vec![
        // Sign-in -----------------------------------------------------------------------------
        operation!("get" "/api/v1/accounts" "getAccountsApp" "Account" Kind::Public,
            "Find the Accounts app", "The Silicon Accounts app whose tokens this API accepts.",
            returns AccountsInfo => AccountsInfo { app_id: "browser".into() }, errors &[]),
        operation!("post" "/api/v1/auth/exchange" "exchangeToken" "Account" Kind::Public,
            "Sign in with a short-lived token",
            "For programs that run with their own account. `silicon-accounts login --app browser` prints the token. \
             It works once: after an uncertain answer ask for a new one. An interface does not need this, because \
             Silicon Accounts already gave it an access token for `browser`.",
            raw token_body("short_lived_token", "slt_", "Printed by Silicon Accounts. Works once.") =>
                json!({ "short_lived_token": "slt_…", "contract_version": 2 }),
            returns AuthSession => auth_session(), errors &[INVALID, JSON, REJECTED]),
        operation!("post" "/api/v1/auth/refresh" "refreshToken" "Account" Kind::Public,
            "Renew an access token",
            "Each refresh token works once and the answer holds the next one. Save it before using it, and never \
             send the same one twice: Silicon Accounts may then end the whole sign-in. An interface renews through \
             Silicon Accounts instead.",
            raw token_body("refresh_token", "sar_", "The newest one you have. Works once.") =>
                json!({ "refresh_token": "sar_…", "contract_version": 2 }),
            returns AuthSession => auth_session(), errors &[INVALID, JSON, REJECTED]),
        operation!("get" "/api/v1/me" "getMe" "Account" Kind::Plain,
            "Who am I?", "The account this token belongs to.",
            returns Identity => identity(), errors &[]),
        operation!("get" "/api/v1/services" "listServices" "Account" Kind::Plain,
            "What is available?", "Hide what a server does not offer. `search` and `fetch` can be switched off.",
            returns Vec<String> => services(), errors &[]),
        // Profiles ----------------------------------------------------------------------------
        operation!("get" "/api/v1/proxy-locations" "listLocations" "Profiles" Kind::Plain,
            "List locations", "Where a new profile's traffic can come from.",
            returns Vec<ProxyLocation> => vec![location()], errors &[]),
        operation!("get" "/api/v1/profiles" "listProfiles" "Profiles" Kind::List(None),
            "List profiles", "Profiles this account owns or was given, newest first. Retired ones are included.",
            returns Vec<Profile> => vec![profile()], errors &[]),
        operation!("post" "/api/v1/profiles" "createProfile" "Profiles" Kind::Create,
            "Create a profile",
            "Share it by naming accounts in `access`. An ID nobody has used Browser with yet waits as a pending \
             grant, and gives access once that account signs in.",
            body ProfileCreate => json!({ "name": "Finance inbox", "location": "de", "access": ["si:scout"] }),
            returns Profile => profile(),
            errors &[INVALID, JSON, RUNNING, REUSED, PROVIDER_LIMIT, PROVIDER, PROVIDER_DOWN]),
        operation!("get" "/api/v1/profiles/{profile_id}" "getProfile" "Profiles" Kind::Plain,
            "Read a profile", "",
            returns Profile => profile(), errors &[NOT_FOUND]),
        operation!("patch" "/api/v1/profiles/{profile_id}" "updateProfile" "Profiles" Kind::Plain,
            "Rename or share a profile",
            "Only the owner can. `access` replaces the whole list. Send back the `@` selectors you read for the \
             grants you want to keep, because a public ID may belong to someone else by now.",
            body ProfileUpdate => json!({ "access": [format!("@{OTHER}"), "c:bob"] }),
            returns Profile => profile(),
            errors &[INVALID, JSON, NOT_FOUND, (409, "profile_retired", "The profile is retired."), PROVIDER,
                     PROVIDER_DOWN]),
        operation!("post" "/api/v1/profiles/{profile_id}/end" "endProfile" "Profiles" Kind::Plain,
            "Retire a profile",
            "Only the owner can, and not while a session uses it. It stays readable but never starts again.",
            body ProfileEnd => json!({ "note": "Replaced by the shared inbox" }),
            returns Profile => Profile {
                status: ProfileStatus::Retired, ended_at: Some(at(10, 0)),
                end_note: Some("Replaced by the shared inbox".into()), ..profile() },
            errors &[INVALID, JSON, NOT_FOUND, (409, "profile_busy", "A session is using it.")]),
        // Sessions ----------------------------------------------------------------------------
        operation!("get" "/api/v1/sessions" "listSessions" "Sessions" Kind::List(Some(SESSION_FILTER)),
            "List sessions", "Sessions this account took part in, or whose profile it may use. Newest first.",
            returns Vec<Session> => vec![session()], errors &[]),
        operation!("post" "/api/v1/sessions" "createSession" "Sessions" Kind::Create,
            "Start a browser",
            "Answers when the browser is running, usually after a second or two. Pages are asked for in English \
             wherever the browser is, unless you set `language`.",
            body SessionCreate => json!({
                "profile_id": PROFILE, "name": "Download invoices",
                "description": "Collect the December invoices from the supplier portal", "ttl": "30m" }),
            returns Session => session(),
            errors &[INVALID, JSON, NOT_FOUND, RUNNING, REUSED, (409, "profile_retired", "The profile is retired."),
                     (409, "profile_busy", "Another session uses the profile. `details` holds `session_id`, \
                      `actor_id` and `expires_at`."), PROVIDER_LIMIT, PROVIDER, PROVIDER_DOWN]),
        operation!("get" "/api/v1/sessions/{session_id}" "getSession" "Sessions" Kind::Plain,
            "Read a session", "Also brings its usage up to date. Poll this to notice when a session ends.",
            returns Session => session(), errors &[NOT_FOUND]),
        operation!("post" "/api/v1/sessions/{session_id}/end" "endSession" "Sessions" Kind::Plain,
            "End a session",
            "Stops the browser and its cost, and frees the profile. Then the recording is prepared.",
            body SessionEnd => json!({ "note": "Saved 14 invoices" }),
            returns Session => ended_session(),
            errors &[INVALID, JSON, NOT_FOUND, STATE, PROVIDER, PROVIDER_DOWN, STOPPING]),
        operation!("get" "/api/v1/sessions/{session_id}/connection" "getConnection" "Sessions" Kind::Plain,
            "Connect to the browser",
            "For Playwright, Puppeteer or any Chrome DevTools Protocol client. Commands go straight to the \
             browser and never through this API. The address is a password: keep it on your server.",
            returns SessionConnection => SessionConnection {
                session_id: SESSION.into(), principal_id: OWNER.into(),
                cdp_url: "https://browser.example/…".into(), expires_at: at(9, 30) },
            errors &[NOT_FOUND, NOT_ACTIVE]),
        operation!("post" "/api/v1/sessions/{session_id}/live" "createLiveLink" "Sessions" Kind::Plain,
            "Make a link to watch",
            "A link to the Browser website for other people. It opens only for someone signed in, and stops with \
             the session. What follows `#grant=` can be redeemed for the view itself.",
            returns LiveLink => live(&format!("{BROWSER_URL}/sessions/{SESSION}/live#grant=…")),
            errors &[NOT_FOUND, NOT_ACTIVE]),
        operation!("post" "/api/v1/sessions/{session_id}/live/redeem" "redeemLiveLink" "Sessions" Kind::Plain,
            "Show the browser in your page",
            "Turns the grant into an address for an iframe, in which a person can watch and take over. The \
             account becomes a participant of the session. The address gives control: never log or store it.",
            body LiveRedeemRequest => json!({ "grant": "…" }),
            returns LiveLink => live("https://live.example/…"),
            errors &[JSON, (400, "invalid_live_grant", "The grant is wrong or its session is over."), NOT_FOUND,
                     NOT_ACTIVE]),
        // Recordings --------------------------------------------------------------------------
        operation!("get" "/api/v1/recordings" "listRecordings" "Recordings" Kind::List(Some(RECORDING_FILTER)),
            "List recordings", "The videos of the sessions this account may see, newest first.",
            returns Vec<Recording> => vec![recording()], errors &[]),
        operation!("get" "/api/v1/recordings/{session_id}" "getRecording" "Recordings" Kind::Plain,
            "Read a recording", "Poll this after a session ends, until `status` is no longer `pending`.",
            returns Recording => recording(), errors &[NOT_FOUND]),
        operation!("post" "/api/v1/recordings/{session_id}/request" "requestRecording" "Recordings" Kind::Plain,
            "Request an archived recording",
            "A day after its session, a video moves to an archive. This asks for it back, which takes up to 48 \
             hours. Read the recording until `storage` is `ready`: it can then be watched for a week. Asking \
             again changes nothing.",
            returns Recording => Recording {
                briefcase_link: None, storage: Some(RecordingStorage::Requested), ready_until: None,
                requested_at: Some(at(11, 0)), ..recording() },
            errors &[NOT_FOUND, STATE, ARCHIVE]),
        operation!("post" "/api/v1/recordings/{session_id}/trash" "trashRecording" "Recordings" Kind::Plain,
            "Trash a recording", "Only the person who started the session can. It disappears for everyone.",
            returns Recording => Recording {
                status: RecordingStatus::Trashed, briefcase_link: None, trashed_at: Some(at(11, 0)), ..recording() },
            errors &[NOT_FOUND, STATE]),
        // Usage -------------------------------------------------------------------------------
        operation!("get" "/api/v1/usage" "listUsage" "Usage" Kind::List(Some(USAGE_FILTER)),
            "List usage", "One entry for each session this account may see, newest first.",
            returns Vec<Usage> => vec![usage()], errors &[]),
        operation!("get" "/api/v1/usage/{session_id}" "getUsage" "Usage" Kind::Plain,
            "Read the usage of one session", "Brought up to date first while the session runs.",
            returns Usage => usage(), errors &[NOT_FOUND]),
        operation!("get" "/api/v1/usage/limits" "getLimits" "Usage" Kind::Plain,
            "Read the shared limits", "How many browsers the service can run at once, checked at most once a minute.",
            returns UsageLimits => UsageLimits { concurrent_browser_limit: 250, rate_limit: None, checked_at: at(9, 0) },
            errors &[PROVIDER, PROVIDER_DOWN]),
        // Search and fetch --------------------------------------------------------------------
        operation!("post" "/api/v1/search" "search" "Search and fetch" Kind::Plain,
            "Search the web", "Reading does not need a browser session. This is faster and costs less.",
            body SearchRequest => json!({ "query": "browser automation benchmarks", "language": "en" }),
            returns SearchResponse => SearchResponse {
                results: vec![SearchResult {
                    rank: 1, title: "A comparison of browser tools".into(), url: "https://example.com/tools".into(),
                    snippet: Some("We measured how long each one takes to…".into()), published_at: None }],
                page: 0, queued_ms: 0 },
            errors &[INVALID, JSON, BAD_SEARCH, PROVIDER_LIMIT, UNSUPPORTED, PROVIDER, NO_DISCOVERY, QUEUE]),
        operation!("post" "/api/v1/fetch" "fetch" "Search and fetch" Kind::Plain,
            "Read web pages",
            "Opens each page and returns its text, in the order you asked. Pages are read in groups of ten, so a \
             long list can take minutes: set your own timeout to match. An answer which takes longer than 15 seconds \
             begins with status 200 and then a space from time to time, which JSON ignores. From then on a failure \
             is the `error` of the pages it concerns, so check `status` on each page.",
            body FetchRequest => json!({
                "urls": ["https://example.com", "https://example.org"], "format": "markdown", "links": true }),
            returns FetchResponse => FetchResponse {
                items: vec![FetchItem {
                    url: "https://example.com".into(), status: FetchStatus::Ok,
                    content: Some("# Example Domain\n\nThis domain is for use in examples…".into()),
                    links: vec!["https://www.iana.org/domains/example".into()], image_links: vec![], error: None,
                    cached: false },
                FetchItem {
                    url: "https://example.org".into(), status: FetchStatus::Error, content: None, links: vec![],
                    image_links: vec![], cached: false,
                    error: Some(ApiError {
                        code: "not_loaded".into(),
                        message: "the server is restarting, so this page was not loaded; try again".into(),
                        fields: vec![], details: Default::default(), request_id: None, retry_after_ms: Some(1_000) }) }],
                queued_ms: 0 },
            errors &[INVALID, JSON, BAD_SEARCH, PROVIDER_LIMIT, UNSUPPORTED, PROVIDER, NO_DISCOVERY, QUEUE]),
    ]
}

fn parameter(name: &str, location: &str, schema: Value, description: &str) -> Value {
    json!({ "name": name, "in": location, "required": location == "path", "schema": schema, "description": description })
}

fn describe(operation: Operation) -> Value {
    let mut parameters = Vec::new();
    if let Some((_, rest)) = operation.path.split_once('{') {
        let name = rest.split_once('}').expect("closed parameter").0;
        parameters.push(parameter(name, "path", json!({ "type": "string" }), ""));
    }
    let mut data = json!({
        "type": "object", "required": ["data"], "properties": { "data": operation.data }
    });
    let mut example = json!({ "data": operation.example });
    let mut errors = operation.errors.to_vec();
    match operation.kind {
        Kind::Public => {}
        Kind::Plain => {}
        Kind::List(filter) => {
            if let Some(filter) = filter {
                parameters.push(parameter("filter", "query", json!({ "type": "string", "maxLength": 16384 }), filter));
                errors.push((400, "invalid_filter", "The filter cannot be read. The message says where."));
            }
            let limit = json!({ "type": "integer", "minimum": 1, "maximum": 200 });
            parameters.push(parameter(
                "limit",
                "query",
                limit,
                "Entries on one page. Without it the list is complete.",
            ));
            let cursor = "`next_cursor` from the page before. Send the same `filter` and `limit` with it.";
            parameters.push(parameter("cursor", "query", json!({ "type": "string" }), cursor));
            errors.push(INVALID);
            data["properties"]["next_cursor"] =
                json!({ "type": "string", "description": "Where the next page starts. Absent on the last page." });
            example["next_cursor"] = "MTc2NjY1NDAwMDAwMH4…".into();
        }
        Kind::Create => parameters.push(parameter(
            "Idempotency-Key",
            "header",
            json!({ "type": "string", "minLength": 1, "maxLength": 200, "pattern": "^[!-~]+$" }),
            "A new random value, such as a UUID, for each thing you want to create. Repeating a request with the \
             same key and body returns the first result. Keys are remembered for 24 hours.",
        )),
    }
    if operation.kind != Kind::Public {
        errors.extend([
            (401, "unauthenticated", "The access token is missing, wrong, expired or revoked. Renew it and try again."),
            (403, "forbidden", "The account may not do this."),
        ]);
    }
    errors.push((503, "accounts_unavailable", "Silicon Accounts could not be reached. Try again after `Retry-After`."));
    if operation.kind != Kind::Public {
        errors.push((503, "busy", "The records could not be reached in time. Try again after `Retry-After`."));
    }
    errors.sort_by_key(|(status, ..)| *status);

    let mut responses = Map::new();
    let ok =
        json!({ "description": "Success", "content": { "application/json": { "schema": data, "example": example } } });
    responses.insert("200".into(), ok);
    for group in errors.chunk_by(|left, right| left.0 == right.0) {
        let lines: Vec<_> = group.iter().map(|(_, code, when)| format!("- `{code}`: {when}")).collect();
        let (status, code, when) = group[0];
        let error = json!({ "error": {
            "code": code, "message": when, "request_id": "01a2ab55-8472-79d3-b5e2-2ada7e29ade2" } });
        responses.insert(
            status.to_string(),
            json!({
                "description": lines.join("\n"),
                "content": { "application/json": {
                    "schema": { "$ref": "#/components/schemas/ApiErrorEnvelope" }, "example": error } }
            }),
        );
    }
    let mut described = json!({
        "operationId": operation.id, "tags": [operation.tag], "summary": operation.summary, "responses": responses,
    });
    if !operation.description.is_empty() {
        described["description"] = operation.description.into();
    }
    if !parameters.is_empty() {
        described["parameters"] = parameters.into();
    }
    if let Some((schema, example)) = operation.body {
        described["requestBody"] = json!({
            "required": true, "content": { "application/json": { "schema": schema, "example": example } }
        });
    }
    if operation.kind == Kind::Public {
        described["security"] = json!([]);
    }
    described
}

fn document() -> Value {
    let mut schemas = Schemas::new();
    let operations = operations(&mut schemas);
    schemas.returns::<ApiErrorEnvelope>();
    let mut paths = Map::new();
    for operation in operations {
        let (method, path) = (operation.method, operation.path);
        let methods = paths.entry(path).or_insert_with(|| json!({}));
        methods[method] = describe(operation);
    }
    let tags = ["Account", "Profiles", "Sessions", "Recordings", "Usage", "Search and fetch"];
    let tags = tags.map(|name| json!({ "name": name }));
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Silicon Browser API",
            "version": env!("CARGO_PKG_VERSION"),
            "summary": "Start real browsers, watch them live, and read the web.",
            "description": format!("Read the guide at {BROWSER_URL}/docs/api first: it explains \
                sign-in, errors, retries and how to drive a browser."),
            "contact": { "name": "Report a problem", "url": "https://github.com/unlikefraction/silicon-browser/issues" }
        },
        "servers": [{ "url": BROWSER_BACKEND_URL }],
        "security": [{ "accessToken": [] }],
        "tags": tags,
        "paths": paths,
        "components": {
            "securitySchemes": { "accessToken": {
                "type": "http", "scheme": "bearer", "bearerFormat": "JWT",
                "description": "A Silicon Accounts access token for the app `browser`."
            } },
            "schemas": schemas.all()
        }
    })
}

#[cfg(test)]
#[path = "openapi_tests.rs"]
mod tests;
