// HTTP の受け口（axum）。入ってきた要求を app の dispatch（Incoming → Outgoing）に渡し、答えを HTTP の形にする。
// 受けるのは拡張機能と 2 つ目の起動が使う 3 本だけ（どれを受けるかは ludifolio_app::server::dispatch が決める。ほかは 404）。
// 待ち受けている間は、app の Watch で終わり方を見張る

mod headers;

use axum::Router;
use axum::body::{Body, HttpBody, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use ludifolio_app::server::{self, App, Incoming, Outgoing};
use ludifolio_app::watch::{self, Watch};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 送られてくる中身の上限。AS の結果は数千行（数 MB）になるので、その 10 倍ほどを見ておく
const BODY_LIMIT: usize = 64 * 1024 * 1024;
/// 断る要求の、残りの中身を読み捨てる時間
const DRAIN_TIME: Duration = Duration::from_secs(2);

/// 待ち受けて、終わるまで動かす（終わる合図のあとも、動いている処理の区切りまで待つ）
pub fn run(app: Arc<App>, listener: std::net::TcpListener) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("動かす準備ができません: {e}"))?;
    let result = rt.block_on(serve(app, listener));
    rt.shutdown_timeout(Duration::from_secs(2));
    result
}

async fn serve(app: Arc<App>, listener: std::net::TcpListener) -> Result<(), String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let listener = tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?;
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let router = Router::new().fallback(handle).with_state(app.clone());
    let server = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = stop_rx.await;
            })
            .await
    });

    let mut w = Watch::default();
    let mut failure = None;
    loop {
        tokio::time::sleep(watch::TICK).await;
        w.tick(&app);
        if server.is_finished() {
            failure = Some("待ち受けが止まりました".to_string());
            break;
        }
        if w.quit_step(&app) {
            break;
        }
    }
    let _ = stop_tx.send(());
    let _ = tokio::time::timeout(Duration::from_secs(3), server).await;
    watch::finish(&app);
    failure.map_or(Ok(()), Err)
}

fn header_text(h: &HeaderMap, name: &str) -> String {
    h.get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_string()
}

/// 断る要求の中身を、ためずに読み捨てる。読まずに答えて切ると、送っている途中の相手には答え（合言葉が違う など）が
/// 届かず、ただ「つながらない」に見えることがある。長くは付き合わない（BODY_LIMIT と DRAIN_TIME まで）
async fn drain(mut body: Body) {
    let read = async {
        let mut left = BODY_LIMIT;
        while let Some(Ok(f)) = std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx)).await {
            let n = f.data_ref().map_or(0, |d| d.len());
            if n > left {
                break;
            }
            left -= n;
        }
    };
    let _ = tokio::time::timeout(DRAIN_TIME, read).await;
}

/// 頭を確かめてから中身を受け取り、app に渡す
async fn answer(app: &Arc<App>, req: Request) -> Outgoing {
    let (parts, body) = req.into_parts();
    let mut incoming = Incoming {
        method: parts.method.as_str().to_string(),
        path: parts.uri.path().to_string(),
        host: header_text(&parts.headers, "host"),
        origin: header_text(&parts.headers, "origin"),
        token: header_text(&parts.headers, "x-owned-token"),
        body: Vec::new(),
    };
    if let Some(no) = server::refuse_by_head(app, &incoming) {
        drain(body).await;
        return no;
    }
    if body.size_hint().lower() > BODY_LIMIT as u64 {
        return Outgoing::error(413, "送られた中身が大きすぎます");
    }
    match to_bytes(body, BODY_LIMIT).await {
        Ok(bytes) => incoming.body = bytes.to_vec(),
        Err(_) => return Outgoing::error(400, "送られた中身を読めません"),
    }
    let a = app.clone();
    match tokio::task::spawn_blocking(move || server::dispatch(&a, incoming)).await {
        Ok(o) => o,
        Err(e) => {
            app.log(&format!("{} {}\n{e}", parts.method, parts.uri.path()));
            Outgoing::error(500, &e.to_string())
        }
    }
}

async fn handle(State(app): State<Arc<App>>, req: Request) -> Response {
    let out = answer(&app, req).await;
    // 要求を受けたら、画面が開いているとみなす（フォルダを選ぶ窓の間は合図を処理できず、待たせていた合図がまとめて届くため）。
    // 受けない道順（404）は数えない
    if out.status != 404 {
        let mut life = app.life();
        if life.ping_seen {
            life.last_ping = Instant::now();
        }
    }
    to_response(out)
}

fn to_response(o: Outgoing) -> Response {
    let mut res = Response::new(Body::from(o.body));
    *res.status_mut() = axum::http::StatusCode::from_u16(o.status).unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(o.content_type));
    for (k, v) in headers::SECURITY_HEADERS {
        h.insert(k, HeaderValue::from_static(v));
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}
