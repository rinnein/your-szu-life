use std::{
    collections::HashSet,
    net::Ipv4Addr,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

use axum::{
    body::Bytes,
    extract::State,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand::Rng;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::Manager;

use super::{
    api::{self, ApiState, TOKEN_HEADER},
    identity::MeshIdentity,
    node::Node,
    MeshStore,
};
use szu_core::storage::{CredentialStore, PlatformCredentialStore};
use szu_enrollment::enrollment::peers::{FetchPeers, PeerOffer, PeerSessions, SessionOffer};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_PEER_CONCURRENCY: usize = 4;
const MAX_OFFER_BODY_BYTES: usize = 1024 * 1024;
const OFFER_PATH: &str = "/v1/enrollment/offer";
const REQUEST_AAD: &[u8] = b"your-szu-life:enrollment-peer-offer:request:v1:";
const RESPONSE_AAD: &[u8] = b"your-szu-life:enrollment-peer-offer:response:v1:";

fn peer_sync_enabled() -> Result<bool, ()> {
    resolve_peer_sync_enabled(
        szu_core::preferences::load::<bool>(szu_core::preferences::SYNC_ENABLED).map_err(|_| ()),
    )
}

fn resolve_peer_sync_enabled(setting: Result<Option<bool>, ()>) -> Result<bool, ()> {
    setting.map(|enabled| enabled.unwrap_or(false))
}

#[derive(Serialize, Deserialize)]
struct EncryptedEnvelope {
    request_nonce: [u8; 16],
    nonce: [u8; 24],
    ciphertext: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct OfferRequest {
    student: String,
}

#[derive(Serialize, Deserialize)]
struct OfferPayload {
    device_id: String,
    sync_enabled: bool,
    offer: Option<SessionOffer>,
}

enum PeerFetch {
    Offer(PeerOffer),
    NotParticipating,
    Incomplete,
}

#[derive(Debug, PartialEq, Eq)]
enum OfferFailure {
    NoResponse,
    Unverified,
}

pub(super) fn register(app: &tauri::AppHandle) {
    let fetch_app = app.clone();
    let fetch: FetchPeers = Arc::new(move |student| {
        tauri::async_runtime::block_on(fetch_peer_sessions(&fetch_app, student))
    });
    szu_enrollment::enrollment::peers::register(app, fetch);
}

pub(super) fn derive_key(network_secret: &str) -> [u8; 32] {
    let mut material = b"your-szu-life:enrollment-peer-offer:key:v1:".to_vec();
    material.extend_from_slice(network_secret.as_bytes());
    Sha256::digest(material).into()
}

pub(super) fn matches_identity(
    current: &MeshIdentity,
    expected_student: &str,
    expected_network: &str,
    expected_key: &[u8; 32],
) -> bool {
    current.student_id == expected_student
        && current.network_name == expected_network
        && derive_key(&current.network_secret) == *expected_key
}

pub(super) async fn offer(
    State(state): State<ApiState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !api::authorized(&headers, &state.token) {
        return (StatusCode::UNAUTHORIZED, "invalid mesh token").into_response();
    }
    if body.len() > MAX_OFFER_BODY_BYTES {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let Ok(envelope) = serde_json::from_slice::<EncryptedEnvelope>(&body) else {
        return (StatusCode::BAD_REQUEST, "invalid enrollment request").into_response();
    };
    let request_nonce = envelope.request_nonce;
    let Ok(request) = open::<OfferRequest>(
        state.enrollment_key.as_ref(),
        envelope,
        &request_nonce,
        REQUEST_AAD,
    ) else {
        return (StatusCode::UNAUTHORIZED, "invalid enrollment request").into_response();
    };
    let Some(store) = state.app.try_state::<Arc<MeshStore>>() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "mesh unavailable").into_response();
    };
    let mesh = store.inner();
    let Ok(Some(current_student)) = tokio::task::spawn_blocking(move || {
        PlatformCredentialStore
            .load_profile()
            .ok()
            .flatten()
            .map(|profile| profile.student_id)
    })
    .await
    else {
        return (StatusCode::FORBIDDEN, "account identity unavailable").into_response();
    };
    if current_student != state.student_id.as_ref()
        || request.student != current_student
        || !mesh.enrollment_identity_active(
            &state.student_id,
            &state.network_name,
            state.enrollment_key.as_ref(),
        )
    {
        return (StatusCode::FORBIDDEN, "account identity mismatch").into_response();
    }

    let sync_enabled = match peer_sync_enabled() {
        Ok(sync_enabled) => sync_enabled,
        Err(()) => {
            return (StatusCode::SERVICE_UNAVAILABLE, "sync state unavailable").into_response()
        }
    };
    let offer = if sync_enabled {
        let app = state.app.clone();
        let student = request.student.clone();
        match tokio::task::spawn_blocking(move || {
            szu_enrollment::enrollment::peers::local_offer(&app, &student)
        })
        .await
        {
            Ok(Some(offer)) => Some(offer),
            _ => {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "enrollment offer unavailable",
                )
                    .into_response();
            }
        }
    } else {
        None
    };
    let Ok(Ok(Some(current_student))) = tokio::task::spawn_blocking(|| {
        PlatformCredentialStore
            .load_profile()
            .map(|profile| profile.map(|profile| profile.student_id))
    })
    .await
    else {
        return (StatusCode::FORBIDDEN, "account identity unavailable").into_response();
    };
    if current_student != state.student_id.as_ref()
        || !mesh.enrollment_identity_active(
            &state.student_id,
            &state.network_name,
            state.enrollment_key.as_ref(),
        )
    {
        return (StatusCode::FORBIDDEN, "account identity mismatch").into_response();
    }
    let sync_enabled = match peer_sync_enabled() {
        Ok(sync_enabled) => sync_enabled,
        Err(()) => {
            return (StatusCode::SERVICE_UNAVAILABLE, "sync state unavailable").into_response()
        }
    };
    let response = OfferPayload {
        device_id: state.device_id.to_string(),
        sync_enabled,
        offer: sync_enabled.then_some(offer).flatten(),
    };
    let Ok(envelope) = seal(
        state.enrollment_key.as_ref(),
        request_nonce,
        RESPONSE_AAD,
        &response,
    ) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(encoded) = serde_json::to_vec(&envelope) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if encoded.len() > MAX_OFFER_BODY_BYTES {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let mut response = Response::new(axum::body::Body::from(encoded));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

async fn fetch_peer_sessions(app: &tauri::AppHandle, student: &str) -> Option<PeerSessions> {
    let sync_enabled = match peer_sync_enabled() {
        Ok(sync_enabled) => sync_enabled,
        Err(()) => {
            if let Some(store) = app.try_state::<Arc<MeshStore>>() {
                store.inner().reset_enrollment_discovery();
            }
            return Some(PeerSessions {
                device_id: String::new(),
                peers: Vec::new(),
                complete: false,
            });
        }
    };
    if !sync_enabled {
        return None;
    }
    let Some(store) = app.try_state::<Arc<MeshStore>>() else {
        return Some(PeerSessions {
            device_id: String::new(),
            peers: Vec::new(),
            complete: false,
        });
    };
    let store = store.inner().clone();
    let current_student = tokio::task::spawn_blocking(|| {
        PlatformCredentialStore
            .load_profile()
            .map(|profile| profile.map(|profile| profile.student_id))
    })
    .await;
    let current_student = match current_student {
        Ok(Ok(Some(current_student))) => current_student,
        _ => return Some(incomplete_sessions(&store)),
    };
    if current_student != student {
        return Some(incomplete_sessions(&store));
    }
    let Some(key) = store.enrollment_key_for(student) else {
        return Some(unavailable_sessions(&store, student));
    };
    let Some(node) = store.node() else {
        return Some(unavailable_sessions(&store, student));
    };
    let Some(token) = store.token() else {
        return Some(unavailable_sessions(&store, student));
    };
    let Ok(device_id) = store.device_id() else {
        return Some(incomplete_sessions(&store));
    };
    let Ok(client) = szu_core::netproxy::overlay_client_builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
    else {
        return Some(incomplete_sessions(&store));
    };
    let Ok(Some(self_info)) = tokio::time::timeout(REQUEST_TIMEOUT, node.self_info()).await else {
        return Some(unavailable_sessions(&store, student));
    };
    let Ok(routes) = tokio::time::timeout(REQUEST_TIMEOUT, node.peers()).await else {
        return Some(unavailable_sessions(&store, student));
    };
    store.reset_enrollment_discovery();
    let mut seen = HashSet::new();
    let peer_ips: Vec<_> = routes
        .into_iter()
        .filter(|peer| peer.peer_id != self_info.peer_id)
        .filter_map(|peer| peer.ipv4)
        .filter(|ip| Some(*ip) != self_info.ipv4 && seen.insert(*ip))
        .collect();
    let mut peers = Vec::new();
    let mut complete = true;

    for batch in peer_ips.chunks(MAX_PEER_CONCURRENCY) {
        let mut tasks = tokio::task::JoinSet::new();
        for peer_ip in batch.iter().copied() {
            let store = store.clone();
            let node = node.clone();
            let client = client.clone();
            let token = token.clone();
            let key = key.clone();
            let student = student.to_owned();
            let local_device_id = device_id.clone();
            tasks.spawn(async move {
                fetch_peer(
                    &store,
                    &node,
                    &client,
                    peer_ip,
                    &token,
                    key.as_ref(),
                    &student,
                    &local_device_id,
                )
                .await
            });
        }
        while let Some(result) = tasks.join_next().await {
            match result {
                Ok(PeerFetch::Offer(offer)) => peers.push(offer),
                Ok(PeerFetch::NotParticipating) => {}
                Ok(PeerFetch::Incomplete) | Err(_) => complete = false,
            }
        }
    }

    let current_student = tokio::task::spawn_blocking(|| {
        PlatformCredentialStore
            .load_profile()
            .map(|profile| profile.map(|profile| profile.student_id))
    })
    .await;
    if !matches!(current_student, Ok(Ok(Some(ref current))) if current == student)
        || store.enrollment_key_for(student).as_deref() != Some(key.as_ref())
        || store.token().as_deref() != Some(token.as_ref())
    {
        return Some(incomplete_sessions(&store));
    }

    peers.sort_by(|left, right| left.device_id.cmp(&right.device_id));
    if peers
        .windows(2)
        .any(|pair| pair[0].device_id == pair[1].device_id)
    {
        complete = false;
    }
    peers.dedup_by(|left, right| left.device_id == right.device_id);
    Some(PeerSessions {
        device_id,
        peers,
        complete,
    })
}

const DISCOVERY_SETTLE: Duration = Duration::from_secs(15);

fn unavailable_sessions(store: &MeshStore, student: &str) -> PeerSessions {
    let known_peer = store
        .devices()
        .iter()
        .any(|device| !device.is_self && device.reachable && device.sync_enabled);
    let running = store.running();
    let identity_matches = store.enrollment_student_matches(student);
    let must_wait = known_peer || (running && identity_matches != Some(true));
    let generation = store.identity_generation.load(Ordering::Acquire);
    let complete = if must_wait {
        let _ = store.enrollment_discovery_settled(generation, true, DISCOVERY_SETTLE);
        false
    } else {
        store.enrollment_discovery_settled(generation, false, DISCOVERY_SETTLE)
    };
    PeerSessions {
        device_id: store.device_id().unwrap_or_default(),
        peers: Vec::new(),
        complete,
    }
}

fn incomplete_sessions(store: &MeshStore) -> PeerSessions {
    store.reset_enrollment_discovery();
    PeerSessions {
        device_id: store.device_id().unwrap_or_default(),
        peers: Vec::new(),
        complete: false,
    }
}

async fn fetch_peer(
    store: &MeshStore,
    node: &Arc<Node>,
    client: &reqwest::Client,
    peer_ip: Ipv4Addr,
    token: &str,
    key: &[u8; 32],
    student: &str,
    local_device_id: &str,
) -> PeerFetch {
    let Some(port) = store.bridge_port(node, peer_ip) else {
        return PeerFetch::Incomplete;
    };
    classify_peer_fetch(
        fetch_offer(client, port, token, key, student).await,
        local_device_id,
    )
}

fn classify_peer_fetch(
    result: Result<OfferPayload, OfferFailure>,
    local_device_id: &str,
) -> PeerFetch {
    match result {
        Ok(payload) if !valid_peer_device_id(&payload.device_id, local_device_id) => {
            PeerFetch::Incomplete
        }
        Ok(payload) if !payload.sync_enabled => PeerFetch::NotParticipating,
        Ok(payload) => match payload.offer {
            Some(offer) => PeerFetch::Offer(PeerOffer {
                device_id: payload.device_id,
                offer,
            }),
            None => PeerFetch::Incomplete,
        },
        Err(OfferFailure::NoResponse) => PeerFetch::NotParticipating,
        Err(OfferFailure::Unverified) => PeerFetch::Incomplete,
    }
}

fn valid_peer_device_id(remote: &str, local: &str) -> bool {
    !remote.trim().is_empty() && remote.trim() == remote && remote != local
}

async fn fetch_offer(
    client: &reqwest::Client,
    port: u16,
    token: &str,
    key: &[u8; 32],
    student: &str,
) -> Result<OfferPayload, OfferFailure> {
    let mut request_nonce = [0; 16];
    rand::rng().fill_bytes(&mut request_nonce);
    let envelope = seal(
        key,
        request_nonce,
        REQUEST_AAD,
        &OfferRequest {
            student: student.to_owned(),
        },
    )
    .map_err(|_| OfferFailure::Unverified)?;
    let body = serde_json::to_vec(&envelope).map_err(|_| OfferFailure::Unverified)?;
    if body.len() > MAX_OFFER_BODY_BYTES {
        return Err(OfferFailure::Unverified);
    }
    let response = client
        .post(format!("http://127.0.0.1:{port}{OFFER_PATH}"))
        .header(TOKEN_HEADER, token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|error| {
            if error.is_connect() || error.is_timeout() || error.is_request() {
                OfferFailure::NoResponse
            } else {
                OfferFailure::Unverified
            }
        })?;
    if !response.status().is_success() {
        return Err(OfferFailure::Unverified);
    }
    let body = read_limited(response, MAX_OFFER_BODY_BYTES)
        .await
        .ok_or(OfferFailure::Unverified)?;
    let envelope =
        serde_json::from_slice::<EncryptedEnvelope>(&body).map_err(|_| OfferFailure::Unverified)?;
    open::<OfferPayload>(key, envelope, &request_nonce, RESPONSE_AAD)
        .map_err(|_| OfferFailure::Unverified)
}

async fn read_limited(mut response: reqwest::Response, limit: usize) -> Option<Bytes> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return None;
    }
    let mut body = Vec::new();
    loop {
        let Some(chunk) = response.chunk().await.ok()? else {
            break;
        };
        if body
            .len()
            .checked_add(chunk.len())
            .is_none_or(|length| length > limit)
        {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(Bytes::from(body))
}

fn seal<T: Serialize>(
    key: &[u8; 32],
    request_nonce: [u8; 16],
    domain: &[u8],
    value: &T,
) -> Result<EncryptedEnvelope, ()> {
    let plaintext = serde_json::to_vec(value).map_err(|_| ())?;
    let mut nonce = [0; 24];
    rand::rng().fill_bytes(&mut nonce);
    let ciphertext = XChaCha20Poly1305::new(key.into())
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &plaintext,
                aad: &associated_data(domain, &request_nonce),
            },
        )
        .map_err(|_| ())?;
    Ok(EncryptedEnvelope {
        request_nonce,
        nonce,
        ciphertext,
    })
}

fn open<T: DeserializeOwned>(
    key: &[u8; 32],
    envelope: EncryptedEnvelope,
    expected_request_nonce: &[u8; 16],
    domain: &[u8],
) -> Result<T, ()> {
    if &envelope.request_nonce != expected_request_nonce {
        return Err(());
    }
    let plaintext = XChaCha20Poly1305::new(key.into())
        .decrypt(
            &XNonce::from(envelope.nonce),
            Payload {
                msg: &envelope.ciphertext,
                aad: &associated_data(domain, expected_request_nonce),
            },
        )
        .map_err(|_| ())?;
    serde_json::from_slice(&plaintext).map_err(|_| ())
}

fn associated_data(domain: &[u8], request_nonce: &[u8; 16]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(domain.len() + request_nonce.len());
    aad.extend_from_slice(domain);
    aad.extend_from_slice(request_nonce);
    aad
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_disabled_is_distinct_from_a_failed_preference_read() {
        assert_eq!(resolve_peer_sync_enabled(Ok(None)), Ok(false));
        assert_eq!(resolve_peer_sync_enabled(Ok(Some(false))), Ok(false));
        assert_eq!(resolve_peer_sync_enabled(Ok(Some(true))), Ok(true));
        assert_eq!(resolve_peer_sync_enabled(Err(())), Err(()));
    }

    #[test]
    fn encrypted_messages_round_trip_and_bind_the_request_nonce() {
        let key = derive_key("network-secret");
        let request_nonce = [7; 16];
        let envelope = seal(
            &key,
            request_nonce,
            REQUEST_AAD,
            &OfferRequest {
                student: "student-a".into(),
            },
        )
        .unwrap();
        let request = open::<OfferRequest>(&key, envelope, &request_nonce, REQUEST_AAD).unwrap();
        assert_eq!(request.student, "student-a");

        let envelope = seal(&key, request_nonce, RESPONSE_AAD, &request).unwrap();
        assert!(open::<OfferRequest>(&key, envelope, &[8; 16], RESPONSE_AAD).is_err());

        let envelope = seal(&key, request_nonce, REQUEST_AAD, &request).unwrap();
        assert!(open::<OfferRequest>(&key, envelope, &request_nonce, RESPONSE_AAD).is_err());

        let mut envelope = seal(&key, request_nonce, REQUEST_AAD, &request).unwrap();
        envelope.ciphertext[0] ^= 1;
        assert!(open::<OfferRequest>(&key, envelope, &request_nonce, REQUEST_AAD).is_err());
    }

    #[test]
    fn enrollment_key_is_domain_separated_from_the_mesh_token() {
        let network_secret = "network-secret";
        let token_key: [u8; 32] =
            Sha256::digest(format!("{network_secret}:api:v1").as_bytes()).into();
        assert_ne!(derive_key(network_secret), token_key);
        assert_eq!(derive_key(network_secret), derive_key(network_secret));
        assert_ne!(derive_key(network_secret), derive_key("other-secret"));
    }

    #[test]
    fn identity_match_rejects_secret_rotation_for_the_same_student() {
        let current = MeshIdentity {
            student_id: "student-a".into(),
            network_name: "network-a".into(),
            network_secret: "secret-new".into(),
        };
        let old_key = derive_key("secret-old");
        assert!(!matches_identity(
            &current,
            "student-a",
            "network-a",
            &old_key,
        ));
        let current_key = derive_key(&current.network_secret);
        assert!(matches_identity(
            &current,
            "student-a",
            "network-a",
            &current_key,
        ));
    }

    #[test]
    fn peer_device_id_must_be_nonempty_unpadded_and_distinct() {
        assert!(valid_peer_device_id("remote", "local"));
        assert!(!valid_peer_device_id("", "local"));
        assert!(!valid_peer_device_id(" remote", "local"));
        assert!(!valid_peer_device_id("local", "local"));
    }

    #[tokio::test]
    async fn stale_route_timeout_does_not_count_as_an_online_peer() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });
        let client = szu_core::netproxy::overlay_client_builder()
            .timeout(Duration::from_millis(100))
            .build()
            .unwrap();
        let result = fetch_offer(&client, port, "test", &[1; 32], "student").await;
        task.abort();
        assert!(matches!(result, Err(OfferFailure::NoResponse)));
        assert!(matches!(
            classify_peer_fetch(result, "local"),
            PeerFetch::NotParticipating
        ));
    }

    #[tokio::test]
    async fn responding_peer_with_unverified_offer_still_blocks_login() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            let router = axum::Router::new().route(
                OFFER_PATH,
                axum::routing::post(|| async { StatusCode::SERVICE_UNAVAILABLE }),
            );
            axum::serve(listener, router).await.unwrap();
        });
        let client = szu_core::netproxy::overlay_client_builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .unwrap();
        let result = fetch_offer(&client, port, "test", &[1; 32], "student").await;
        task.abort();
        assert!(matches!(result, Err(OfferFailure::Unverified)));
        assert!(matches!(
            classify_peer_fetch(result, "local"),
            PeerFetch::Incomplete
        ));
    }
}
