// Fetches which take long, over a real connection.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::time::Instant;

/// Loads each group in the same time. The address of a page says what becomes of it.
struct SlowPages {
    pace: Duration,
    asked: AtomicUsize,
}

#[async_trait]
impl SearchProvider for SlowPages {
    async fn search(&self, _: SearchRequest) -> ProviderResult<SearchResponse> {
        unreachable!("only pages are read here")
    }

    async fn fetch(&self, request: FetchRequest) -> ProviderResult<FetchResponse> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(self.pace).await;
        if request.urls.iter().any(|url| url.contains("broken")) {
            let message = "private detail".into();
            return Err(ProviderError::Http { provider: "fake", status: 500, message, retry_after: None });
        }
        let page = |url: String| FetchItem {
            content: Some(if url.contains("huge") { "x".repeat(7 * 1024 * 1024) } else { format!("text of {url}") }),
            url,
            status: FetchStatus::Ok,
            links: Vec::new(),
            image_links: Vec::new(),
            error: None,
            cached: false,
        };
        Ok(FetchResponse { items: request.urls.into_iter().map(page).collect(), queued_ms: 0 })
    }
}

struct Slow {
    state: AppState,
    pages: Arc<SlowPages>,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
    address: std::net::SocketAddr,
    /// Keeps the test's database.
    _fixture: Fixture,
}

impl Drop for Slow {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn slow(pace: u64, patience: u64) -> Slow {
    let fixture = fixture().await;
    let pages = Arc::new(SlowPages { pace: Duration::from_millis(pace), asked: AtomicUsize::new(0) });
    let mut state = fixture.state.clone();
    state.search = Some(Arc::new(FairSearchPool::new(vec![pages.clone() as Arc<dyn SearchProvider>]).unwrap()));
    state.fetch_patience = Duration::from_millis(patience);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(axum::serve(listener, production_router(state.clone())).into_future());
    Slow { state, pages, server, address, _fixture: fixture }
}

/// Groups of ten pages, one for each word.
fn groups(words: &[&str]) -> Vec<String> {
    words.iter().flat_map(|word| (0..10).map(move |number| format!("https://pages.example/{word}/{number}"))).collect()
}

async fn ask(slow: &Slow, urls: &[String]) -> tokio::net::TcpStream {
    let mut connection = tokio::net::TcpStream::connect(slow.address).await.unwrap();
    let body = json!({ "urls": urls }).to_string();
    let request = format!(
        "POST /api/v1/fetch HTTP/1.1\r\nhost: browser.test\r\nauthorization: Bearer oat_owner\r\n\
         accept-encoding: gzip, br\r\nconnection: close\r\ncontent-type: application/json\r\n\
         content-length: {}\r\n\r\n{body}",
        body.len()
    );
    connection.write_all(request.as_bytes()).await.unwrap();
    connection
}

/// The raw answer, and when each part of it arrived.
async fn listen_to(mut connection: tokio::net::TcpStream) -> (String, Vec<(Duration, String)>) {
    let started = Instant::now();
    let (mut raw, mut arrivals) = (String::new(), Vec::new());
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let read = connection.read(&mut buffer).await.unwrap();
        if read == 0 {
            return (raw, arrivals);
        }
        let part = String::from_utf8(buffer[..read].to_vec()).unwrap();
        raw.push_str(&part);
        arrivals.push((started.elapsed(), part));
    }
}

/// Header and body of an answer which came in pieces.
fn unpack(raw: &str) -> (String, String) {
    let (head, mut rest) = raw.split_once("\r\n\r\n").unwrap();
    let head = head.to_ascii_lowercase();
    if !head.contains("transfer-encoding: chunked") {
        return (head, rest.to_owned());
    }
    let mut body = String::new();
    loop {
        let (size, after) = rest.split_once("\r\n").unwrap();
        let size = usize::from_str_radix(size, 16).unwrap();
        if size == 0 {
            return (head, body);
        }
        body.push_str(&after[..size]);
        rest = &after[size + 2..];
    }
}

fn items(body: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(body).unwrap()["data"]["items"].as_array().unwrap().clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_fetch_sends_a_space_at_once_each_time_and_keeps_what_it_has() {
    let slow = slow(1_000, 400).await;
    let urls = groups(&["one", "broken", "three"]);
    let (raw, arrivals) = listen_to(ask(&slow, &urls).await).await;
    let (head, body) = unpack(&raw);
    assert!(head.starts_with("http/1.1 200 ok"), "{head}");
    for header in ["content-type: application/json", "x-accel-buffering: no", "no-transform"] {
        assert!(head.contains(header), "{header} is missing: {head}");
    }
    assert!(!head.contains("content-encoding"), "{head}");

    // The groups end after 1, 2 and 3 seconds, so nothing else explains what arrives before.
    let spaces: Vec<u128> =
        arrivals.iter().filter(|(_, part)| part.contains("1\r\n \r\n")).map(|(at, _)| at.as_millis()).collect();
    assert!((400..950).contains(&spaces[0]), "the first one comes when patience ends: {spaces:?}");
    assert!(spaces.len() >= 5, "{spaces:?}");
    assert!(spaces.windows(2).all(|pair| pair[1] - pair[0] >= 250), "each leaves by itself: {spaces:?}");
    assert!(body.starts_with("     ") && body.trim_start().starts_with('{'), "{}", &body[..40]);

    let items = items(&body);
    assert_eq!(items.iter().map(|item| item["url"].as_str().unwrap()).collect::<Vec<_>>(), urls);
    for (number, item) in items.iter().enumerate() {
        if (10..20).contains(&number) {
            assert_eq!((&item["status"], &item["error"]["code"]), (&json!("error"), &json!("provider_failure")));
        } else {
            assert_eq!(item["content"], format!("text of {}", urls[number]));
        }
    }
    assert!(!body.contains("private detail"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fetch_which_is_done_soon_answers_as_ever() {
    let slow = slow(10, 5_000).await;
    let (head, body) = unpack(&listen_to(ask(&slow, &groups(&["one", "two"])).await).await.0);
    assert!(head.starts_with("http/1.1 200 ok") && head.contains("content-length:"), "{head}");
    assert!(!head.contains("x-accel-buffering") && body.starts_with('{'), "{head}");
    assert_eq!(items(&body).len(), 20);

    let (head, body) = unpack(&listen_to(ask(&slow, &groups(&["one", "broken"])).await).await.0);
    assert!(head.starts_with("http/1.1 502"), "the whole request fails: {head}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["error"]["code"], "provider_failure");
    let (head, _) = unpack(&listen_to(ask(&slow, &groups(&["huge"])).await).await.0);
    assert!(head.starts_with("http/1.1 502"), "{head}");
    let (head, _) = unpack(&listen_to(ask(&slow, &[]).await).await.0);
    assert!(head.starts_with("http/1.1 400"), "{head}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_answer_keeps_every_page_which_fits() {
    let slow = slow(300, 100).await;
    let mut urls = groups(&["one", "two", "three"]);
    urls[3] = "https://pages.example/huge/3".into();
    urls[14] = "https://pages.example/huge/14".into();
    let items = items(&unpack(&listen_to(ask(&slow, &urls).await).await.0).1);
    let failed: Vec<usize> = (0..30).filter(|number| items[*number]["status"] != "ok").collect();
    assert_eq!(failed, [14]);
    assert_eq!(items[14]["error"]["code"], "answer_full");
}

/// Ask for four groups, and stop the copy while it loads the second one.
async fn stopped_while_loading(slow: &Slow, time_left: Duration) -> (Duration, Vec<Value>) {
    let urls = groups(&["one", "two", "three", "four"]);
    let answer = tokio::spawn(listen_to(ask(slow, &urls).await));
    let started = Instant::now();
    while slow.pages.asked.load(Ordering::SeqCst) < 2 {
        assert!(started.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let told = Instant::now();
    slow.state.stop(told + time_left).await;
    let items = items(&unpack(&answer.await.unwrap().0).1);
    let took = told.elapsed();
    assert_eq!(slow.pages.asked.load(Ordering::SeqCst), 2, "no new group starts");
    assert_eq!(items.iter().map(|item| item["url"].as_str().unwrap()).collect::<Vec<_>>(), urls);
    (took, items)
}

/// The first `loaded` pages are there, and the rest can be asked for again.
fn assert_loaded(items: &[Value], loaded: usize) {
    assert_eq!(items.iter().filter(|item| item["status"] == "ok").count(), loaded);
    assert!(items[..loaded].iter().all(|item| item["status"] == "ok"));
    for item in &items[loaded..] {
        assert_eq!((&item["error"]["code"], &item["error"]["retry_after_ms"]), (&json!("not_loaded"), &json!(1_000)));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopping_copy_finishes_the_group_it_is_loading_when_there_is_time() {
    let slow = slow(800, 200).await;
    let (_, items) = stopped_while_loading(&slow, Duration::from_secs(20)).await;
    assert_loaded(&items, 20);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopping_copy_without_time_answers_with_the_pages_it_has() {
    let slow = slow(4_000, 200).await;
    let (took, items) = stopped_while_loading(&slow, Duration::from_millis(500)).await;
    assert!((500..2_500).contains(&took.as_millis()), "the group would take 4 seconds: {took:?}");
    assert_loaded(&items, 10);
}

/// Also when nothing was sent yet: a clear answer is better than a closed connection.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopping_copy_without_time_answers_a_fetch_which_is_still_silent() {
    let slow = slow(1_000, 30_000).await;
    let (_, items) = stopped_while_loading(&slow, Duration::from_millis(200)).await;
    assert_loaded(&items, 10);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_caller_who_is_gone_gets_no_more_pages_loaded() {
    let slow = slow(500, 100).await;
    let mut connection = ask(&slow, &groups(&["one", "two", "three", "four", "five", "six"])).await;
    assert_ne!(connection.read(&mut [0; 1024]).await.unwrap(), 0, "the answer has begun");
    drop(connection);
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let asked = slow.pages.asked.load(Ordering::SeqCst);
    assert!(asked <= 2, "{asked} groups");
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert_eq!(slow.pages.asked.load(Ordering::SeqCst), asked);
}
