//! Branding asset tests for the embedded web dashboard.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use crc_backend::{build_local_router, build_remote_router, new_state};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

async fn get(router: &axum::Router, uri: &str) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let response = router
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, headers, bytes)
}

fn png_dimensions(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&bytes[12..16], b"IHDR");
    (
        u32::from_be_bytes(bytes[16..20].try_into().unwrap()),
        u32::from_be_bytes(bytes[20..24].try_into().unwrap()),
    )
}

#[tokio::test]
async fn brand_assets_are_served_publicly_on_both_listeners() {
    let (state, _rx) = new_state();
    let local = build_local_router(state.clone());
    let remote = build_remote_router(state);

    for (name, router) in [("local", &local), ("remote", &remote)] {
        let (status, headers, body) = get(router, "/favicon.ico").await;
        assert_eq!(status, StatusCode::OK, "{name} favicon.ico");
        assert_eq!(headers["content-type"], "image/x-icon");
        assert_eq!(headers["cache-control"], "public, max-age=86400");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(&body[..4], &[0, 0, 1, 0]);
        let count = u16::from_le_bytes(body[4..6].try_into().unwrap()) as usize;
        let mut sizes = Vec::new();
        for index in 0..count {
            let offset = 6 + index * 16;
            sizes.push(if body[offset] == 0 {
                256
            } else {
                body[offset] as u32
            });
        }
        assert!(sizes.contains(&16) && sizes.contains(&32) && sizes.contains(&48));

        let (status, headers, body) = get(router, "/favicon.svg").await;
        assert_eq!(status, StatusCode::OK, "{name} favicon.svg");
        assert_eq!(headers["content-type"], "image/svg+xml");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        let svg = String::from_utf8(body).unwrap();
        assert!(svg.contains("<svg"));
        assert!(svg.contains("viewBox=\"0 0 1024 1024\""));
        assert!(!svg.contains("<script"));
        assert!(!svg.contains("href=\"http"));

        for (path, expected) in [
            ("/apple-touch-icon.png", 180),
            ("/icons/icon-192.png", 192),
            ("/icons/icon-512.png", 512),
            ("/icons/icon-maskable-512.png", 512),
        ] {
            let (status, headers, body) = get(router, path).await;
            assert_eq!(status, StatusCode::OK, "{name} {path}");
            assert_eq!(headers["content-type"], "image/png");
            assert_eq!(headers["x-content-type-options"], "nosniff");
            assert_eq!(png_dimensions(&body), (expected, expected), "{name} {path}");
        }

        let (status, headers, body) = get(router, "/manifest.webmanifest").await;
        assert_eq!(status, StatusCode::OK, "{name} manifest");
        assert_eq!(headers["content-type"], "application/manifest+json");
        let manifest: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(manifest["name"], "Claude Remote Control");
        assert_eq!(manifest["start_url"], "/");
        assert_eq!(manifest["display"], "standalone");
        let icons = manifest["icons"].as_array().unwrap();
        assert!(icons.iter().any(|icon| icon["sizes"] == "192x192"));
        assert!(icons
            .iter()
            .any(|icon| icon["sizes"] == "512x512" && icon["purpose"] == "any"));
        assert!(icons
            .iter()
            .any(|icon| icon["purpose"] == "maskable" && icon["sizes"] == "512x512"));

        let (status, _headers, _body) = get(router, "/icons/icon-256.png").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name} unknown icon");
    }
}

#[tokio::test]
async fn dashboard_html_references_brand_assets() {
    let (state, _rx) = new_state();
    let router = build_local_router(state);
    let (status, headers, body) = get(&router, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/html"));
    let html = String::from_utf8(body).unwrap();
    for expected in [
        "rel=\"icon\" href=\"/favicon.ico\"",
        "rel=\"icon\" href=\"/favicon.svg\"",
        "rel=\"apple-touch-icon\" href=\"/apple-touch-icon.png\"",
        "rel=\"manifest\" href=\"/manifest.webmanifest\"",
        "class=\"brand-logo\"",
        "src=\"/favicon.svg\"",
        "theme-color",
    ] {
        assert!(html.contains(expected), "dashboard missing {expected}");
    }
    assert!(!html.contains("dot-logo"));
}

#[tokio::test]
async fn dashboard_session_zone_matches_mobile_parity_contract() {
    let (state, _rx) = new_state();
    let router = build_local_router(state);
    let (status, _headers, body) = get(&router, "/").await;
    assert_eq!(status, StatusCode::OK);
    let html = String::from_utf8(body).unwrap();
    for expected in [
        "--page: #ffffff",
        "--page: #191919",
        "--bubble: #252525",
        "--fill-primary: #191919",
        "--fill-primary: #efefef",
        "id=\"dashboard-view\"",
        "id=\"session-view\"",
        "id=\"session-header\"",
        "id=\"conversation-messages\"",
        "id=\"session-composer\"",
        "id=\"session-filters\"",
        "id=\"toggle-collapse-all\"",
        "function updateCollapseAllButton()",
        "id=\"sessions-list\"",
        "id=\"attachment-input\"",
        "id=\"sheet-layer\"",
        "id=\"lightbox\"",
        "New session",
        "Search sessions",
        "Send a prompt to this session…",
        "Prompt queued for delivery",
        "Delivery is uncertain. Check the session before resending.",
        "/api/v1/projects",
        "/api/v1/sessions/",
        "/conversation?limit=50",
        "/attachments?filename=",
        "/notifications/settings",
        "/interactions/",
        "\"crc_draft_\" + sessionId",
        "buildConversationEntries",
        "buildConversationNodes",
        "pendingInteractionForToolUse",
        "renderMarkdown",
        "safeUrl",
        "AskUserQuestion",
        "ExitPlanMode",
        "renderActivityNode",
        "renderQuestionFormFields",
        "data-zoom-src",
        "data-doc-preview",
    ] {
        assert!(html.contains(expected), "dashboard missing {expected}");
    }
    assert!(
        !html.contains("cdn."),
        "dashboard must be self-contained without CDNs"
    );
    assert!(
        !html.contains("<script src="),
        "dashboard must not load external scripts"
    );
    assert!(!html.contains("dot-logo"));
}
