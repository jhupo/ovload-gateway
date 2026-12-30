// Modified for Ovload on 2026-10-27: workspace integration.

//! 验证真实响应头只写回一次，流内失败不重复处理 Cookie

use super::*;

#[tokio::test]
async fn models_and_usage_persist_only_allowed_oauth_cookies_at_the_response_path() {
    use provider_openai::credential::{CodexCredentialRepository, ResponsesTransport};

    let server = MockServer::start().await;
    let store = Arc::new(MemoryAccountStore::default());
    create_account(&store, "acct_oauth").await;
    store
        .seed_api_key("acct_api", server.uri(), ResponsesTransport::Http)
        .await;
    let oauth = store.account("acct_oauth").unwrap();
    let api = store.account("acct_api").unwrap();
    let repository = CodexCredentialRepository::new(
        store.clone(),
        CodexCookiePolicy::new(["__cf_bm"], ["127.0.0.1"]).unwrap(),
    );
    for (endpoint, body) in [
        (
            "/codex/models",
            json!({"models": [{"slug": "test", "display_name": "Test"}]}),
        ),
        ("/v1/models", json!({"data": [{"id": "test"}]})),
        (
            "/api/codex/usage",
            json!({"rate_limit": {"allowed": true, "primary_window": {"used_percent": 10}}}),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(endpoint))
            .respond_with(
                ResponseTemplate::new(200)
                    .append_header("set-cookie", "__cf_bm=fixture")
                    .append_header("set-cookie", "__oailb=ignored")
                    .set_body_json(body),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let catalog = CodexCredentialCatalogService::new(
        repository.clone(),
        wire_profile(),
        http.clone(),
        server.uri(),
        catalog_cache(),
    );
    catalog.refresh_account_catalog(oauth.id()).await.unwrap();
    catalog.refresh_account_catalog(api.id()).await.unwrap();
    let quota = CodexCredentialQuotaService::new(
        repository.clone(),
        wire_profile(),
        http,
        server.uri(),
        Arc::new(MemoryCooldownPort::new()),
        Arc::new(TestLeaseCoordinator::default()),
        crate::support::runtime_policy(),
    );
    let reads = store.account_reads();
    let snapshot = quota.refresh_account(oauth.id()).await.unwrap();
    assert_eq!(store.account_reads(), reads + 1);
    let current = store.account("acct_oauth").unwrap();
    assert_eq!(snapshot.credential_revision(), current.revision());
    let data = repository.load_complete_data(&current).await.unwrap();
    assert_eq!(data.cookies().len(), 2);
    assert!(data.cookies().iter().all(|cookie| cookie.name == "__cf_bm"));
    assert_eq!(data.cookies()[0].path, "/codex");
    assert_eq!(data.cookies()[1].path, "/api/codex");
    assert!(quota.refresh_account(api.id()).await.is_err());
    assert_eq!(store.account("acct_api").unwrap().revision(), api.revision());
}

#[tokio::test]
async fn usage_cookie_retry_cannot_apply_stale_quota_or_failure_after_rotation() {
    use ovload_core::account::CredentialState;
    use provider_openai::credential::{CodexCredentialQuotaError, CodexCredentialRepository};

    for (status, body, deactivated) in [
        (
            200,
            json!({"rate_limit": {"allowed": true, "primary_window": {"used_percent": 10}}}),
            false,
        ),
        (402, json!({}), false),
        (
            402,
            json!({"detail": {"code": "deactivated_workspace"}}),
            true,
        ),
    ] {
        let store = Arc::new(MemoryAccountStore::default());
        create_account(&store, "acct_oauth").await;
        let account = store.account("acct_oauth").unwrap();
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/codex/usage"))
            .respond_with(
                ResponseTemplate::new(status)
                    .insert_header("set-cookie", "__cf_bm=fixture")
                    .set_body_json(body),
            )
            .expect(1)
            .mount(&server)
            .await;
        let repository = CodexCredentialRepository::new(
            store.clone(),
            CodexCookiePolicy::new(["__cf_bm"], ["127.0.0.1"]).unwrap(),
        );
        let quota = CodexCredentialQuotaService::new(
            repository.clone(),
            wire_profile(),
            reqwest::Client::builder().no_proxy().build().unwrap(),
            server.uri(),
            Arc::new(MemoryCooldownPort::new()),
            Arc::new(TestLeaseCoordinator::default()),
            crate::support::runtime_policy(),
        );
        let writer = repository.clone();
        let original = account.clone();
        store.before_next_credential_cas(Box::pin(async move {
            writer
                .rotate_refreshed_oauth_secret(
                    &original,
                    secret("at-rotated"),
                    original.access_token_expires_at(),
                    original.next_refresh_at(),
                )
                .await
                .unwrap();
        }));

        let result = quota.refresh_account(account.id()).await;
        if deactivated {
            assert!(matches!(
                result,
                Err(CodexCredentialQuotaError::Upstream { status: Some(402), .. })
            ));
        } else {
            assert!(matches!(
                result,
                Err(CodexCredentialQuotaError::RevisionConflict)
            ));
        }
        let current = store.account("acct_oauth").unwrap();
        assert_eq!(current.revision().get(), account.revision().get() + 2);
        assert_eq!(current.credential_state(), CredentialState::Ready);
        assert_eq!(current.quota(), account.quota());
        assert!(!store.has_quota("acct_oauth"));
        let data = repository.load_complete_data(&current).await.unwrap();
        assert_eq!(data.cookies()[0].name, "__cf_bm");
    }
}

#[tokio::test]
async fn catalog_succeeds_when_cookie_capture_exhausts_its_single_retry() {
    use ovload_core::error::{StoreError, StoreErrorKind};
    use provider_openai::credential::CodexCredentialRepository;

    let store = Arc::new(MemoryAccountStore::default());
    create_account(&store, "acct_oauth").await;
    let account = store.account("acct_oauth").unwrap();
    store.on_credential_load(Arc::new(|_, _, count| {
        Box::pin(async move {
            if count == 1 {
                Ok(())
            } else {
                Err(StoreError::new(StoreErrorKind::Conflict))
            }
        })
    }));
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/codex/models"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("set-cookie", "__cf_bm=fixture")
                .set_body_json(json!({"models": [{"slug": "test", "display_name": "Test"}]})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let catalog = CodexCredentialCatalogService::new(
        CodexCredentialRepository::new(
            store.clone(),
            CodexCookiePolicy::new(["__cf_bm"], ["127.0.0.1"]).unwrap(),
        ),
        wire_profile(),
        reqwest::Client::builder().no_proxy().build().unwrap(),
        server.uri(),
        catalog_cache(),
    );
    let (models, _) = catalog.account_catalog_documents(&account).await.unwrap();
    assert_eq!(models[0].request_model().as_str(), "test");
    assert_eq!(store.credential_loads(), 3);
    assert_eq!(store.account("acct_oauth").unwrap().revision(), account.revision());
}

fn cookie_provider(store: &Arc<MemoryAccountStore>, base_url: String) -> Arc<CodexProvider> {
    let profile = wire_profile();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let leases = Arc::new(TestLeaseCoordinator::default());
    let repository = provider_openai::credential::CodexCredentialRepository::new(
        store.clone(),
        CodexCookiePolicy::new(["cf_clearance"], ["127.0.0.1"]).unwrap(),
    );
    let catalog = Arc::new(CodexCredentialCatalogService::new(
        repository.clone(),
        profile.clone(),
        http.clone(),
        base_url.clone(),
        crate::support::unavailable_catalog_cache(),
    ));
    let quota = Arc::new(CodexCredentialQuotaService::new(
        repository.clone(),
        profile.clone(),
        http.clone(),
        base_url.clone(),
        Arc::new(MemoryCooldownPort::new()),
        Arc::clone(&leases) as Arc<dyn ProviderLeasePort>,
        crate::support::runtime_policy(),
    ));
    let feedback = Arc::new(AccountFeedbackStats::default());
    let selector = Arc::new(CodexCredentialSelector::new(
        ProviderKind::new("openai").unwrap(),
        repository,
        leases,
        Arc::new(MemorySessionAffinity::default()),
        Arc::new(MemorySessionExclusions::default()),
        Arc::clone(&quota),
        Arc::clone(&feedback),
    ));
    Arc::new(
        CodexProvider::new(
            selector,
            catalog,
            quota,
            feedback,
            http,
            profile,
            base_url,
            Arc::new(CodexWebSocketPool::default()),
            0,
        )
        .unwrap(),
    )
}

#[tokio::test]
async fn outbound_redirected_response_cookies_keep_the_actual_origin_on_success_and_failure() {
    for status in [200, 400] {
        let store = Arc::new(MemoryAccountStore::default());
        create_account(&store, "acct_provider_contract").await;
        let original = store.account("acct_provider_contract").unwrap();
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(status)
                    .insert_header("content-type", "text/event-stream")
                    .insert_header("set-cookie", "cf_clearance=foreign; Path=/; Max-Age=3600")
                    .set_body_string(if status == 200 {
                        CAPTURE_COMPLETED_SSE
                    } else {
                        r#"{"error":{"message":"invalid","type":"invalid_request_error"}}"#
                    }),
            )
            .expect(1)
            .mount(&server)
            .await;
        let target = format!(
            "{}/plugin-target",
            server.uri().replace("127.0.0.1", "localhost")
        );
        let mut stream = cookie_provider(&store, server.uri())
            .account_scheduler()
            .prepare_attempt(
                planned_request("openai", http_generate_operation()),
                outbound_context("req_outbound_cookie_origin", move |request| {
                    let ovload_core::engine::middleware::outbound::Target::Http { uri, .. } =
                        &mut request.target
                    else {
                        panic!("HTTP target")
                    };
                    *uri = target.parse().unwrap();
                    Ok(())
                }),
            )
            .await
            .unwrap();
        let mut failed = false;
        while let Some(event) = stream.next().await {
            if event.is_err() {
                failed = true;
                break;
            }
        }
        assert_eq!(failed, status != 200);
        let current = store.account("acct_provider_contract").unwrap();
        assert_eq!(
            current.revision(),
            original.revision(),
            "localhost response must not be attributed to the allowed 127.0.0.1 origin"
        );
        assert!(
            store
                .repository()
                .load_complete_data(&current)
                .await
                .unwrap()
                .cookies()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn outbound_websocket_cookies_keep_the_actual_opening_origin_on_success_and_failure() {
    for rejected in [false, true] {
        let store = Arc::new(MemoryAccountStore::default());
        create_account(&store, "acct_provider_contract").await;
        let original = store.account("acct_provider_contract").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (release_server, finish) = oneshot::channel();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            // 错误分支需要真实 HTTP 拒绝头；回调类型由 tungstenite 固定
            #[allow(clippy::result_large_err)]
            let result = tokio_tungstenite::accept_hdr_async_with_config(
                stream,
                |_request: &tungstenite::handshake::server::Request,
                 mut response: tungstenite::handshake::server::Response| {
                    if rejected {
                        return Err(tungstenite::http::Response::builder()
                            .status(400)
                            .header("set-cookie", "cf_clearance=foreign; Path=/; Max-Age=3600")
                            .body(Some(
                                r#"{"error":{"message":"invalid","type":"invalid_request_error"}}"#
                                    .to_owned(),
                            ))
                            .unwrap());
                    }
                    response.headers_mut().insert(
                        "set-cookie",
                        "cf_clearance=foreign; Path=/; Max-Age=3600"
                            .parse()
                            .unwrap(),
                    );
                    Ok(response)
                },
                Some(crate::transport::websocket_accept_config()),
            )
            .await;
            if rejected {
                assert!(result.is_err());
                return;
            }
            let mut socket = result.unwrap();
            assert!(matches!(
                socket.next().await.unwrap().unwrap(),
                Message::Text(_)
            ));
            socket.send(Message::Text(json!({"type":"response.completed", "response":{"id":"resp_foreign_origin","model":"gpt-5.4","status":"completed","output":[]}}).to_string().into())).await.unwrap();
            let _ = finish.await;
        });
        let target = format!("ws://localhost:{}/plugin-target", address.port());
        let operation = Operation::Generate(
            GenerateRequest::from_protocol_payload(
                ProtocolPayload::json_object(
                    "openai",
                    json!({"model":"gpt-5.4", "input":"hello"})
                        .as_object()
                        .unwrap()
                        .clone(),
                )
                .unwrap()
                .with_context(Map::from_iter([
                    ("use_websocket".into(), json!(true)),
                    (
                        "downstream_websocket_connection_id".into(),
                        json!("outbound-cookie-origin"),
                    ),
                ])),
            )
            .with_provider_session_state(
                ProviderSessionState::new(
                    "openai",
                    json!({
                        "account_id":"acct_provider_contract",
                        "conversation_id":"outbound-cookie-origin",
                        "continuation_scope":"connection_local"
                    })
                    .as_object()
                    .unwrap()
                    .clone(),
                )
                .unwrap(),
            ),
        );
        let mut stream = cookie_provider(&store, format!("http://{address}"))
            .account_scheduler()
            .prepare_attempt(
                planned_request("openai", operation),
                outbound_context("req_outbound_ws_cookie_origin", move |request| {
                    let ovload_core::engine::middleware::outbound::Target::WebSocket { uri } =
                        &mut request.target
                    else {
                        panic!("WebSocket target")
                    };
                    *uri = target.parse().unwrap();
                    Ok(())
                }),
            )
            .await
            .unwrap();
        let mut failure = None;
        timeout(Duration::from_secs(5), async {
            while let Some(event) = stream.next().await {
                if let Err(error) = event {
                    failure = Some(error);
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(failure.is_some(), rejected, "{failure:?}");
        let current = store.account("acct_provider_contract").unwrap();
        assert_eq!(current.revision(), original.revision());
        assert!(
            store
                .repository()
                .load_complete_data(&current)
                .await
                .unwrap()
                .cookies()
                .is_empty()
        );
        let _ = release_server.send(());
        server.await.unwrap();
    }
}

#[tokio::test]
async fn response_cookies_are_saved_once_for_stream_and_opening_failures() {
    for streaming in [true, false] {
        let store = Arc::new(MemoryAccountStore::default());
        create_account(&store, "acct_provider_contract").await;
        let original = store.account("acct_provider_contract").unwrap();
        let server = MockServer::start().await;
        let failure = json!({"type":"error", "error":{"type":"server_error", "code":"server_error", "message":"backend unavailable"}});
        let response = if streaming {
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(format!("event: error\ndata: {failure}\n\n"))
        } else {
            ResponseTemplate::new(503).set_body_json(&failure)
        }
        .insert_header("set-cookie", "cf_clearance=current; Path=/; Max-Age=3600");
        Mock::given(method("POST"))
            .and(path("/codex/responses"))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        let mut stream = cookie_provider(&store, server.uri())
            .account_scheduler()
            .prepare_attempt(
                planned_request("openai", http_generate_operation()),
                context("req_cookie_failure", CancellationToken::new()),
            )
            .await
            .unwrap();
        let mut failure = None;
        while let Some(event) = stream.next().await {
            if let Err(error) = event {
                failure = Some(error);
                break;
            }
        }
        assert!(failure.is_some(), "simulated upstream must fail");
        let current = store.account("acct_provider_contract").unwrap();
        assert_eq!(
            current.revision().get(),
            original.revision().get() + 1,
            "streaming={streaming}"
        );
        let data = store
            .repository()
            .load_complete_data(&current)
            .await
            .unwrap();
        assert_eq!(data.cookies()[0].value, "current");
        server.verify().await;
    }
}
