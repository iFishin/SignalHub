//! 全链路集成测试：真的走 axum Router（oneshot，不绑端口），覆盖
//! 「建链接 → 收信 → 限流 → 配额 → 吊销 → 拉取」这条主路径。
//!
//! 这里断言的是**对外契约**（路径、状态码、`error` 码），不是内部函数 —— 改了
//! `docs/api.md` 却没改这里、或者反过来，都应当让 CI 变红。

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use signalhub_callme::{router, AppState, Limits, Store};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const ADMIN: &str = "test-admin-token-0123456789";

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Harness {
    app: Router,
    dir: PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Harness {
    fn new(tag: &str, limits: Limits) -> Harness {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "signalhub-callme-it-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::open(&dir, limits).expect("打开 store");
        let app = router(AppState {
            store: Arc::new(Mutex::new(store)),
            admin_token: ADMIN.to_string(),
            trust_proxy: false,
        });
        Harness { app, dir }
    }

    fn request(
        &self,
        method: &str,
        uri: &str,
        body: Option<Value>,
        bearer: bool,
        ip: &str,
    ) -> Request<Body> {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json");
        if bearer {
            builder = builder.header("authorization", format!("Bearer {ADMIN}"));
        }
        let mut request = builder
            .body(
                body.map(|value| Body::from(value.to_string()))
                    .unwrap_or_else(Body::empty),
            )
            .unwrap();
        // 线上由 `into_make_service_with_connect_info` 注入；测试手动塞进去。
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new(
            ip.parse::<IpAddr>().unwrap(),
            4444,
        )));
        request
    }

    async fn call(&self, request: Request<Body>) -> (StatusCode, Value) {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    /// 给非 JSON 端点用（`GET /c/<token>` 的用法说明）。
    async fn call_text(&self, request: Request<Body>) -> (StatusCode, String) {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8_lossy(&bytes).to_string())
    }

    /// 建一条链接，返回 (id, token)。
    async fn create_link(&self, label: &str) -> (String, String) {
        let (status, body) = self
            .call(self.request("POST", "/v1/callme/sources", Some(json!({ "label": label })), true, "10.0.0.1"))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        (
            body["id"].as_str().unwrap().to_string(),
            body["token"].as_str().unwrap().to_string(),
        )
    }
}

#[tokio::test]
async fn health_is_public() {
    let harness = Harness::new("health", Limits::default());
    let (status, body) = harness
        .call(harness.request("GET", "/v1/callme/health", None, false, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
    assert!(body["version"].is_string());
}

#[tokio::test]
async fn every_response_is_uncacheable() {
    let harness = Harness::new("cache", Limits::default());
    let (_, token) = harness.create_link("文章").await;

    // 成功、校验失败、鉴权失败、404 都走同一条出口：中间任何一层代理把
    // 留言缓存下来都是泄露，所以头不能只加在部分 handler 上。
    let cases: Vec<(&str, String, Option<Value>, bool, &str)> = vec![
        ("GET", "/v1/callme/health".to_string(), None, false, "10.0.0.1"),
        ("GET", "/v1/callme/messages".to_string(), None, true, "10.0.0.1"),
        ("GET", "/v1/callme/messages".to_string(), None, false, "10.0.0.1"),
        (
            "POST",
            format!("/c/{token}"),
            Some(json!({ "text": "看过了，第三节可以再具体些。" })),
            false,
            "10.0.0.2",
        ),
        (
            "POST",
            "/c/deadbeefdeadbeefdeadbeefdeadbeef".to_string(),
            Some(json!({ "text": "x" })),
            false,
            "10.0.0.3",
        ),
        (
            "POST",
            "/v1/callme/sources".to_string(),
            Some(json!({ "label": "" })),
            true,
            "10.0.0.1",
        ),
    ];

    for (method, uri, body, bearer, ip) in cases {
        let response = harness
            .app
            .clone()
            .oneshot(harness.request(method, &uri, body, bearer, ip))
            .await
            .unwrap();
        let cache = response
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        assert_eq!(
            cache.as_deref(),
            Some("no-store"),
            "{method} {uri} 缺 Cache-Control"
        );
    }
}

#[tokio::test]
async fn admin_endpoints_require_token() {
    let harness = Harness::new("auth", Limits::default());
    for (method, uri) in [
        ("GET", "/v1/callme/sources"),
        ("POST", "/v1/callme/sources"),
        ("GET", "/v1/callme/messages"),
    ] {
        let (status, body) = harness
            .call(harness.request(method, uri, Some(json!({ "label": "x" })), false, "10.0.0.1"))
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        assert_eq!(body["error"], "unauthorized");
    }

    // 错的 token 也一样
    let request = harness.request("GET", "/v1/callme/sources", None, false, "10.0.0.1");
    let mut request = request;
    request.headers_mut().insert(
        "authorization",
        "Bearer wrong-token-0123456789".parse().unwrap(),
    );
    let (status, _) = harness.call(request).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn create_link_then_receive() {
    let harness = Harness::new("flow", Limits::default());
    let (id, token) = harness.create_link("博客：SignalHub").await;
    assert_eq!(token.len(), 32, "令牌应当是 32 位 hex");

    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/c/{token}"),
            Some(json!({
                "text": "开头这段建议换个说法",
                "title": "关于第一段",
                "agent": "claude",
                "context": "https://blog.example.com/signalhub"
            })),
            false,
            "10.9.9.9",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true);

    let (status, body) = harness
        .call(harness.request("GET", "/v1/callme/messages", None, true, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::OK);
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["text"], "开头这段建议换个说法");
    assert_eq!(messages[0]["source_id"], id);
    assert_eq!(messages[0]["context"], "https://blog.example.com/signalhub");
    assert_eq!(body["next_after"], 1);

    // 来源列表里带统计
    let (status, body) = harness
        .call(harness.request("GET", "/v1/callme/sources", None, true, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::OK);
    let sources = body["sources"].as_array().unwrap();
    assert_eq!(sources[0]["total"], 1);
    assert_eq!(sources[0]["today"], 1);
    assert_eq!(sources[0]["link"], format!("/c/{token}"));
}

#[tokio::test]
async fn revoked_and_unknown_tokens_are_indistinguishable() {
    let harness = Harness::new("revoke", Limits::default());
    let (id, token) = harness.create_link("文章").await;

    let (status, body) = harness
        .call(harness.request(
            "POST",
            "/v1/callme/sources/nope/revoke",
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let (status, _) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/callme/sources/{id}/revoke"),
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK);

    let revoked = harness
        .call(harness.request(
            "POST",
            &format!("/c/{token}"),
            Some(json!({ "text": "x" })),
            false,
            "10.0.0.9",
        ))
        .await;
    let unknown = harness
        .call(harness.request(
            "POST",
            "/c/00000000000000000000000000000000",
            Some(json!({ "text": "x" })),
            false,
            "10.0.0.9",
        ))
        .await;
    assert_eq!(revoked.0, StatusCode::NOT_FOUND);
    assert_eq!(revoked.0, unknown.0);
    assert_eq!(revoked.1["error"], unknown.1["error"]);
    assert_eq!(revoked.1["message"], unknown.1["message"]);
}

#[tokio::test]
async fn browser_origin_is_blocked() {
    let harness = Harness::new("origin", Limits::default());
    let (_, token) = harness.create_link("文章").await;
    let mut request = harness.request(
        "POST",
        &format!("/c/{token}"),
        Some(json!({ "text": "x" })),
        false,
        "10.0.0.1",
    );
    request
        .headers_mut()
        .insert("origin", "https://evil.example.com".parse().unwrap());
    let (status, body) = harness.call(request).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "browser_blocked");
}

#[tokio::test]
async fn per_ip_rate_limit() {
    let harness = Harness::new(
        "ip",
        Limits {
            ip_hourly: 2,
            ..Limits::default()
        },
    );
    let (_, token) = harness.create_link("文章").await;

    for _ in 0..2 {
        let (status, _) = harness
            .call(harness.request(
                "POST",
                &format!("/c/{token}"),
                Some(json!({ "text": "hi" })),
                false,
                "10.7.7.7",
            ))
            .await;
        assert_eq!(status, StatusCode::OK);
    }

    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/c/{token}"),
            Some(json!({ "text": "hi" })),
            false,
            "10.7.7.7",
        ))
        .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["error"], "rate_limited");
    assert!(body["retry_after_secs"].as_u64().unwrap() > 0);

    // 换 IP 不受影响
    let (status, _) = harness
        .call(harness.request(
            "POST",
            &format!("/c/{token}"),
            Some(json!({ "text": "hi" })),
            false,
            "10.7.7.8",
        ))
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn per_link_quota() {
    let harness = Harness::new(
        "quota",
        Limits {
            source_daily: 1,
            ip_hourly: 100,
            ..Limits::default()
        },
    );
    let (_, token) = harness.create_link("文章").await;

    let (status, _) = harness
        .call(harness.request(
            "POST",
            &format!("/c/{token}"),
            Some(json!({ "text": "第一条" })),
            false,
            "10.8.8.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/c/{token}"),
            Some(json!({ "text": "第二条" })),
            false,
            "10.8.8.2",
        ))
        .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["error"], "quota_exceeded");
}

#[tokio::test]
async fn text_is_validated() {
    let harness = Harness::new("text", Limits::default());
    let (_, token) = harness.create_link("文章").await;

    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/c/{token}"),
            Some(json!({ "text": "   " })),
            false,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "bad_request");

    let long = "字".repeat(4_001);
    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/c/{token}"),
            Some(json!({ "text": long })),
            false,
            "10.0.0.2",
        ))
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body["error"], "too_long");
}

#[tokio::test]
async fn malformed_json_gets_json_error() {
    let harness = Harness::new("badjson", Limits::default());
    let (_, token) = harness.create_link("文章").await;

    let request = Request::builder()
        .method("POST")
        .uri(format!("/c/{token}"))
        .header("content-type", "application/json")
        .body(Body::from("{ 这不是 JSON"))
        .unwrap();
    let mut request = request;
    request.extensions_mut().insert(ConnectInfo(SocketAddr::new(
        "10.0.0.1".parse::<IpAddr>().unwrap(),
        4444,
    )));
    let (status, body) = harness.call(request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "bad_request");
    assert!(body["message"].is_string());
}

#[tokio::test]
async fn cursor_pagination_and_source_filter() {
    let harness = Harness::new("cursor", Limits::default());
    let (id_a, token_a) = harness.create_link("A").await;
    let (id_b, token_b) = harness.create_link("B").await;

    for i in 0..3 {
        let (status, _) = harness
            .call(harness.request(
                "POST",
                &format!("/c/{token_a}"),
                Some(json!({ "text": format!("a{i}") })),
                false,
                format!("10.6.0.{}", i + 1).as_str(),
            ))
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, _) = harness
        .call(harness.request(
            "POST",
            &format!("/c/{token_b}"),
            Some(json!({ "text": "b0" })),
            false,
            "10.6.0.9",
        ))
        .await;
    assert_eq!(status, StatusCode::OK);

    // 增量：只要 seq > 2 的两条
    let (status, body) = harness
        .call(harness.request("GET", "/v1/callme/messages?after=2", None, true, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["messages"].as_array().unwrap().len(), 2);
    assert_eq!(body["next_after"], 4);

    // 过滤
    let (status, body) = harness
        .call(harness.request(
            "GET",
            &format!("/v1/callme/messages?source={id_b}"),
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK);
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["source_id"], id_b);

    let _ = id_a;
}

#[tokio::test]
async fn a_link_can_be_created_without_a_name() {
    let harness = Harness::new("label", Limits::default());
    let (status, body) = harness
        .call(harness.request(
            "POST",
            "/v1/callme/sources",
            Some(json!({ "label": "   " })),
            true,
            "10.0.0.1",
        ))
        .await;
    // 名字可以不填：用户只点「新建」，名字等第一条留言带过来
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["auto_label"], true);
    assert!(body["label"].as_str().unwrap().starts_with("link-"));

    // 但超长的名字仍然拒绝
    let (status, body) = harness
        .call(harness.request(
            "POST",
            "/v1/callme/sources",
            Some(json!({ "label": "字".repeat(61) })),
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "bad_request");
}

#[tokio::test]
async fn the_same_link_explains_itself_on_get() {
    let harness = Harness::new("describe", Limits::default());
    let (_, token) = harness.create_link("文章").await;
    let link = format!("/c/{token}");

    let (status, text) = harness
        .call_text(harness.request("GET", &link, None, false, "10.0.0.2"))
        .await;
    assert_eq!(status, StatusCode::OK);
    // 纯文本：智能体直接读，人在浏览器里也能看。要包含方法、字段、限额。
    assert!(text.contains("POST"), "{text}");
    assert!(text.contains("\"text\""), "{text}");
    assert!(text.contains("4000"), "{text}");
    assert!(text.contains("curl"), "{text}");

    // 不存在的令牌与吊销后的链接，GET 和 POST 一样是 404
    let (status, _) = harness
        .call_text(harness.request(
            "GET",
            "/c/deadbeefdeadbeefdeadbeefdeadbeef",
            None,
            false,
            "10.0.0.2",
        ))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// 链接管理：改名、彻底删除、误吊销后恢复。三个动作都要求 admin token。
#[tokio::test]
async fn source_management_rename_and_delete() {
    let harness = Harness::new("manage", Limits::default());
    let (id, token) = harness.create_link("").await;
    let link = format!("/c/{token}");

    // 没带 token 的管理动作一律 401
    for action in ["rename", "delete", "restore"] {
        let (status, _) = harness
            .call(harness.request(
                "POST",
                &format!("/v1/callme/sources/{id}/{action}"),
                Some(json!({ "label": "x" })),
                false,
                "10.0.0.1",
            ))
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{action} 不该匿名可调用");
    }

    // 占位名可以改成用户自己的名字
    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/callme/sources/{id}/rename"),
            Some(json!({ "label": "我起的名字" })),
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = harness
        .call(harness.request("GET", "/v1/callme/sources", None, true, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["sources"][0]["label"], "我起的名字");
    assert_eq!(body["sources"][0]["auto_label"], false);

    // 空名 / 超长名被拒，原来的名字不变
    let (status, _) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/callme/sources/{id}/rename"),
            Some(json!({ "label": "  " })),
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 收一条再删：链接失效、位置空出来、留言仍在
    let (status, _) = harness
        .call(harness.request("POST", &link, Some(json!({ "text": "hi" })), false, "10.0.0.2"))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/callme/sources/{id}/delete"),
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = harness
        .call(harness.request("GET", "/v1/callme/sources", None, true, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["sources"].as_array().unwrap().len(), 0);
    let (status, _) = harness
        .call(harness.request("POST", &link, Some(json!({ "text": "hi" })), false, "10.0.0.2"))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "删掉的链接必须立刻 404");
    let (status, body) = harness
        .call(harness.request("GET", "/v1/callme/messages", None, true, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["messages"].as_array().unwrap().len(), 1, "留言要留着");
}

#[tokio::test]
async fn revoked_link_can_be_restored() {
    let harness = Harness::new("restore", Limits::default());
    let (id, token) = harness.create_link("文章").await;
    let link = format!("/c/{token}");

    let (status, _) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/callme/sources/{id}/revoke"),
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = harness
        .call(harness.request("POST", &link, Some(json!({ "text": "hi" })), false, "10.0.0.2"))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/callme/sources/{id}/restore"),
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = harness
        .call(harness.request("POST", &link, Some(json!({ "text": "hi" })), false, "10.0.0.3"))
        .await;
    assert_eq!(status, StatusCode::OK, "恢复后又该能收信");
}

// ---- 聊天室 ----

/// 房间是本机协作面，**没有**「贴进文章里的裸链接」那种用法，所以写和读都要
/// Bearer。这条钉住的是「不会有人以为它像 `/c/{token}` 一样公开」。
#[tokio::test]
async fn chat_requires_the_admin_token() {
    let harness = Harness::new("chat-auth", Limits::default());
    let (status, body) = harness
        .call(harness.request(
            "POST",
            "/v1/chat/rooms/dev/messages",
            Some(json!({ "author": "claude", "text": "hi" })),
            false,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["error"], "unauthorized");

    let (status, _) = harness
        .call(harness.request("GET", "/v1/chat/rooms/dev/messages", None, false, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = harness
        .call(harness.request("GET", "/v1/chat/rooms", None, false, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn chat_messages_can_be_revoked_only_by_their_author() {
    let harness = Harness::new("chat-revoke", Limits::default());
    let post = |author: &str, text: &str| {
        harness.request(
            "POST",
            "/v1/chat/rooms/dev/messages",
            Some(json!({ "author": author, "text": text })),
            true,
            "10.0.0.1",
        )
    };
    let (status, body) = harness.call(post("you", "说错话了")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mine = body["seq"].as_u64().unwrap();
    let (status, body) = harness.call(post("claude", "回一句")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let theirs = body["seq"].as_u64().unwrap();

    // 撤回别人的：403，正文还在
    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/chat/rooms/dev/messages/{theirs}/revoke"),
            Some(json!({ "author": "you" })),
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], "forbidden");

    // 不存在的 seq：404；不能缺令牌
    let (status, body) = harness
        .call(harness.request(
            "POST",
            "/v1/chat/rooms/dev/messages/999/revoke",
            Some(json!({ "author": "you" })),
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"], "not_found");
    let (status, _) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/chat/rooms/dev/messages/{mine}/revoke"),
            Some(json!({ "author": "you" })),
            false,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 撤回自己的：200，再拉线程看到占位标记和空正文，顺序 / seq 不变
    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/chat/rooms/dev/messages/{mine}/revoke"),
            Some(json!({ "author": "you" })),
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["seq"], mine);
    let (status, body) = harness
        .call(harness.request(
            "GET",
            "/v1/chat/rooms/dev/messages?after=0",
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["seq"], mine);
    assert_eq!(messages[0]["revoked"], true);
    assert_eq!(messages[0]["text"], "");
    assert_eq!(messages[1]["seq"], theirs);
    assert_eq!(messages[1]["revoked"], false);
    assert_eq!(messages[1]["text"], "回一句");
}

#[tokio::test]
async fn chat_messages_round_trip() {
    let harness = Harness::new("chat-round", Limits::default());
    let post = |author: &str, text: &str, room: &str| {
        harness.request(
            "POST",
            &format!("/v1/chat/rooms/{room}/messages"),
            Some(json!({ "author": author, "text": text })),
            true,
            "10.0.0.1",
        )
    };

    let (status, body) = harness.call(post("claude", "接口改完了", "dev")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let first = body["seq"].as_u64().unwrap();
    let (status, _) = harness.call(post("codex", "补测试", "dev")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = harness.call(post("human", "别动设计稿", "design")).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = harness
        .call(harness.request(
            "GET",
            "/v1/chat/rooms/dev/messages?after=0",
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2, "只拿这个房间的");
    assert_eq!(messages[0]["author"], "claude");
    assert_eq!(messages[0]["seq"], first);
    assert_eq!(messages[1]["author"], "codex");

    // 游标之后只有一条
    let (_, body) = harness
        .call(harness.request(
            "GET",
            &format!("/v1/chat/rooms/dev/messages?after={first}"),
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(body["messages"].as_array().unwrap().len(), 1);
    assert_eq!(body["next_after"], body["messages"][0]["seq"]);
}

#[tokio::test]
async fn room_messages_supports_before_paging_and_rejects_both_cursors() {
    let harness = Harness::new("chat-before", Limits::default());
    for i in 0..5 {
        let (status, body) = harness
            .call(harness.request(
                "POST",
                "/v1/chat/rooms/dev/messages",
                Some(json!({ "author": "claude", "text": format!("第 {i} 句") })),
                true,
                "10.0.0.1",
            ))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    // 不带游标：最近一页（最新的在后面）
    let (status, body) = harness
        .call(harness.request(
            "GET",
            "/v1/chat/rooms/dev/messages?limit=2",
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let latest = body["messages"].as_array().unwrap();
    assert_eq!(latest.len(), 2);
    assert_eq!(latest[0]["text"], "第 3 句");
    assert_eq!(latest[1]["text"], "第 4 句");
    let cursor = latest[0]["seq"].as_u64().unwrap();

    // before = 最新一页最旧那条：拿到紧挨着它前面的老历史，仍是升序
    let (status, body) = harness
        .call(harness.request(
            "GET",
            &format!("/v1/chat/rooms/dev/messages?limit=2&before={cursor}"),
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let older = body["messages"].as_array().unwrap();
    assert_eq!(older.len(), 2);
    assert_eq!(older[0]["text"], "第 1 句");
    assert_eq!(older[1]["text"], "第 2 句");
    assert!(older[1]["seq"].as_u64().unwrap() < cursor);

    // 两个方向同时给：明确 400，不当成其中一个空操作
    let (status, body) = harness
        .call(harness.request(
            "GET",
            &format!("/v1/chat/rooms/dev/messages?after=0&before={cursor}"),
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "bad_request");
    assert!(body["message"].as_str().unwrap().contains("before"));
}

#[tokio::test]
async fn chat_input_errors_are_json() {
    let harness = Harness::new("chat-bad", Limits::default());
    let post = |body: Value| {
        harness.request("POST", "/v1/chat/rooms/dev/messages", Some(body), true, "10.0.0.1")
    };

    // 缺作者：多人对话里「谁说的」和内容一样重要
    let (status, body) = harness.call(post(json!({ "text": "hi" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "bad_request");
    assert!(body["message"].as_str().unwrap().contains("author"));

    let (status, body) = harness.call(post(json!({ "author": "claude", "text": "  " }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "bad_request");

    // 正文字符上限和留言共用同一档
    let long = "字".repeat(4_001);
    let (status, body) = harness
        .call(post(json!({ "author": "claude", "text": long })))
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body["error"], "too_long");
}

#[tokio::test]
async fn chat_rooms_list_shows_activity() {
    let harness = Harness::new("chat-rooms", Limits::default());
    for (room, author, text) in [("a", "claude", "一"), ("b", "codex", "二"), ("b", "human", "三")] {
        let (status, _) = harness
            .call(harness.request(
                "POST",
                &format!("/v1/chat/rooms/{room}/messages"),
                Some(json!({ "author": author, "text": text })),
                true,
                "10.0.0.1",
            ))
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, body) = harness
        .call(harness.request("GET", "/v1/chat/rooms", None, true, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rooms = body["rooms"].as_array().unwrap();
    assert_eq!(rooms.len(), 2);
    assert_eq!(rooms[0]["room"], "b", "最近有人说话的排前面");
    assert_eq!(rooms[0]["total"], 2);
    assert_eq!(rooms[0]["authors"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn chat_is_rate_limited_per_room() {
    let harness = Harness::new(
        "chat-rate",
        Limits {
            room_hourly: 1,
            ..Limits::default()
        },
    );
    let post = |room: &str| {
        harness.request(
            "POST",
            &format!("/v1/chat/rooms/{room}/messages"),
            Some(json!({ "author": "claude", "text": "hi" })),
            true,
            "10.0.0.1",
        )
    };
    let (status, _) = harness.call(post("dev")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = harness.call(post("dev")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["error"], "rate_limited");
    assert!(body["retry_after_secs"].as_u64().unwrap() > 0);
    // 另一间不受影响：限速按房间算
    let (status, _) = harness.call(post("design")).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn chat_messages_endpoint_returns_all_rooms_after_the_cursor() {
    let harness = Harness::new("chat-all", Limits::default());
    // 没有 Bearer 一律 401：这是本机协作面，不是贴进文章的公开链接
    let (status, body) = harness
        .call(harness.request("GET", "/v1/chat/messages", None, false, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "unauthorized");

    for (room, author, text) in [("dev", "claude", "一"), ("design", "human", "二"), ("dev", "codex", "三")] {
        let (status, _) = harness
            .call(harness.request(
                "POST",
                &format!("/v1/chat/rooms/{room}/messages"),
                Some(json!({ "author": author, "text": text })),
                true,
                "10.0.0.1",
            ))
            .await;
        assert_eq!(status, StatusCode::OK);
    }

    let (status, body) = harness
        .call(harness.request("GET", "/v1/chat/messages", None, true, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3, "三个房间的发言都在一页里");
    assert_eq!(messages[0]["room"], "dev");
    assert_eq!(messages[1]["room"], "design");
    let first = messages[0]["seq"].as_u64().unwrap();
    let last = messages.last().unwrap()["seq"].as_u64().unwrap();
    assert_eq!(body["next_after"], last);

    // 游标之后只有比它新的
    let (status, body) = harness
        .call(harness.request(
            "GET",
            &format!("/v1/chat/messages?after={first}"),
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["messages"].as_array().unwrap().len(), 2);
    assert_eq!(body["messages"][0]["room"], "design");
}

#[tokio::test]
async fn a_message_can_be_deleted_and_stays_gone_after_restart() {
    let harness = Harness::new("msg-delete", Limits::default());
    let (_id, token) = harness.create_link("文章").await;
    let link = format!("/c/{token}");
    for text in ["第一条", "第二条"] {
        let (status, _) = harness
            .call(harness.request(
                "POST",
                &link,
                Some(json!({ "text": text })),
                false,
                "10.0.0.2",
            ))
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, body) = harness
        .call(harness.request("GET", "/v1/callme/messages", None, true, "10.0.0.1"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let first = body["messages"][0]["seq"].as_u64().unwrap();

    // 匿名不能删
    let (status, _) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/callme/messages/{first}/delete"),
            None,
            false,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 删掉第一条：只少这一条
    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/callme/messages/{first}/delete"),
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["deleted"], true);
    let (_, body) = harness
        .call(harness.request("GET", "/v1/callme/messages", None, true, "10.0.0.1"))
        .await;
    let left = body["messages"].as_array().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["text"], "第二条");

    // 幂等：再删同一条成功但 deleted=false
    let (status, body) = harness
        .call(harness.request(
            "POST",
            &format!("/v1/callme/messages/{first}/delete"),
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["deleted"], false);

    // 重启（重新打开 store）后它也不会回来 —— 盘上的 messages.jsonl 已重写
    let reopened = Store::open(&harness.dir, Limits::default()).expect("重新打开 store");
    assert_eq!(reopened.message_count(), 1);
    let (page, _) = reopened.messages_after(None, 10, None);
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].text, "第二条");
}

#[tokio::test]
async fn clearing_a_room_deletes_only_that_room_and_survives_restart() {
    let harness = Harness::new("room-clear", Limits::default());
    for (room, author, text) in [
        ("dev", "claude", "一"),
        ("dev", "codex", "二"),
        ("design", "human", "设计稿"),
    ] {
        let (status, body) = harness
            .call(harness.request(
                "POST",
                &format!("/v1/chat/rooms/{room}/messages"),
                Some(json!({ "author": author, "text": text })),
                true,
                "10.0.0.1",
            ))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    // 匿名不能清空
    let (status, _) = harness
        .call(harness.request(
            "POST",
            "/v1/chat/rooms/dev/clear",
            None,
            false,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, body) = harness
        .call(harness.request(
            "POST",
            "/v1/chat/rooms/dev/clear",
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["removed"], 2);

    // 只剩 design，dev 的线程空了
    let (_, body) = harness
        .call(harness.request("GET", "/v1/chat/rooms", None, true, "10.0.0.1"))
        .await;
    let rooms = body["rooms"].as_array().unwrap();
    assert_eq!(rooms.len(), 1);
    assert_eq!(rooms[0]["room"], "design");
    let (_, body) = harness
        .call(harness.request(
            "GET",
            "/v1/chat/rooms/dev/messages",
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert!(body["messages"].as_array().unwrap().is_empty());

    // 幂等 + 非法房间名拒绝
    let (status, body) = harness
        .call(harness.request(
            "POST",
            "/v1/chat/rooms/dev/clear",
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["removed"], 0);
    let (status, body) = harness
        .call(harness.request(
            "POST",
            "/v1/chat/rooms/bad%20name/clear",
            None,
            true,
            "10.0.0.1",
        ))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "bad_request");

    // 重启后 dev 不会回来
    let reopened = Store::open(&harness.dir, Limits::default()).expect("重新打开 store");
    assert_eq!(reopened.room_count(), 1);
    let views = reopened.rooms_view();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].room, "design");
}
