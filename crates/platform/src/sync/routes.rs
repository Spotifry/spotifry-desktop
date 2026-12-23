use std::sync::Arc;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body, Bytes, Incoming};
use hyper::header::{CONNECTION, CONTENT_TYPE, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Method, Request, Response, StatusCode};
use serde_json::{Value, json};
use tokio::sync::OwnedMutexGuard;
use tokio::task::spawn_blocking;

use super::KeyId;
use super::desk::{Desk, Outcome};
use super::server::{SyncHost, SyncRefused};
use super::timing::{Clock, Phase};
use super::turns::Ticket;

const SMALL: usize = 4 * 1024;
const PICTURE: usize = 4 * 1024 * 1024;
const SYNC: usize = 32 * 1024 * 1024;

pub(super) type Answer = Response<Full<Bytes>>;

/// What a request can reach.
pub(super) struct Reach {
    pub name: String,
    pub host: Arc<dyn SyncHost>,
    pub desk: Desk,
}

impl Reach {
    /// Whether the handshake lets this key in at all.
    pub fn trusts(&self, phone: &KeyId) -> bool {
        self.host.is_paired(phone) || self.desk.admits(phone)
    }

    pub async fn answer(&self, phone: KeyId, request: Request<Incoming>, clock: &Clock) -> Answer {
        clock.enter(Phase::Working);
        let (head, body) = request.into_parts();
        let result = if head.uri.path() == "/v1/pair" {
            self.pair(phone, &head, body, clock).await
        } else if !self.host.is_paired(&phone) {
            Err(StatusCode::FORBIDDEN)
        } else {
            let result = self.library(phone, &head, body, clock).await;
            // the phone can have been removed while this ran
            result.and_then(|answer| self.still_paired(&phone).map(|()| answer))
        };
        clock.enter(Phase::Answered);
        result.unwrap_or_else(refusal)
    }

    fn still_paired(&self, phone: &KeyId) -> Result<(), StatusCode> {
        self.host.is_paired(phone).then_some(()).ok_or(StatusCode::FORBIDDEN)
    }

    async fn pair(&self, phone: KeyId, head: &Parts, body: Incoming, clock: &Clock) -> Result<Answer, StatusCode> {
        if !self.trusts(&phone) {
            return Err(StatusCode::FORBIDDEN);
        }
        match head.method {
            Method::GET => {
                let state = match self.desk.outcome(&phone).ok_or(StatusCode::FORBIDDEN)? {
                    Outcome::Waiting => "waiting",
                    // never "paired" to a phone the host doesn't know
                    Outcome::Paired if self.host.is_paired(&phone) => "paired",
                    Outcome::Paired | Outcome::Refused => "refused",
                };
                Ok(json_answer(&json!({"state": state})))
            }
            Method::POST => {
                let message = message(&read(body, SMALL, clock).await?)?;
                right_version(&message)?;
                let (secret, name) = (text(&message, "secret")?, text(&message, "name")?);
                if !is_name(name) {
                    return Err(StatusCode::BAD_REQUEST);
                }
                let secret = URL_SAFE_NO_PAD.decode(secret).unwrap_or_default();
                if !self.desk.try_secret(phone, name, &secret) {
                    return Err(StatusCode::FORBIDDEN);
                }
                Ok(json_answer(&json!({"name": self.name})))
            }
            _ => Err(StatusCode::METHOD_NOT_ALLOWED),
        }
    }

    async fn library(&self, phone: KeyId, head: &Parts, body: Incoming, clock: &Clock) -> Result<Answer, StatusCode> {
        let path = head.uri.path();
        let host = self.host.clone();
        match (path, &head.method) {
            ("/v1/hello", &Method::GET) => Ok(json_answer(&call(async move { host.hello(phone).await }).await?)),
            ("/v1/sync", &Method::POST) => {
                let ticket = Ticket::take(phone);
                let body = read(body, SYNC, clock).await?;
                let (message, turn) = self.in_turn(&ticket, &phone, body).await?;
                right_version(&message)?;
                let sync = async move {
                    let _turn = turn;
                    host.sync(phone, message).await
                };
                match call(sync).await? {
                    Ok(answer) => Ok(json_answer(&answer)),
                    Err(SyncRefused::BadMessage) => Err(StatusCode::BAD_REQUEST),
                    Err(SyncRefused::Failed) => Err(StatusCode::INTERNAL_SERVER_ERROR),
                }
            }
            ("/v1/done", &Method::POST) => {
                let ticket = Ticket::take(phone);
                let body = read(body, SMALL, clock).await?;
                let (message, turn) = self.in_turn(&ticket, &phone, body).await?;
                let sync_id = text(&message, "syncId")?.to_owned();
                let done = async move {
                    let _turn = turn;
                    host.done(phone, sync_id).await
                };
                succeeded(call(done).await?)
            }
            ("/v1/hello" | "/v1/sync" | "/v1/done", _) => Err(StatusCode::METHOD_NOT_ALLOWED),
            _ => {
                let hash = path.strip_prefix("/v1/picture/").ok_or(StatusCode::NOT_FOUND)?;
                if !is_hash(hash) {
                    return Err(StatusCode::BAD_REQUEST);
                }
                let hash = hash.to_owned();
                match head.method {
                    Method::GET => {
                        let picture = call(async move { host.picture(hash).await }).await?;
                        // one over the limit counts as missing, which doesn't stop the sync
                        let picture = picture.filter(|p| p.len() <= PICTURE).ok_or(StatusCode::NOT_FOUND)?;
                        Ok(Response::new(picture.into()))
                    }
                    Method::PUT => {
                        let bytes = read(body, PICTURE, clock).await?.into();
                        self.still_paired(&phone)?;
                        succeeded(call(async move { host.keep_picture(hash, bytes).await }).await?)
                    }
                    _ => Err(StatusCode::METHOD_NOT_ALLOWED),
                }
            }
        }
    }

    /// Waits for the phone's turn and only then parses the body. The turn is free again when it is dropped.
    async fn in_turn(
        &self,
        ticket: &Ticket,
        phone: &KeyId,
        body: Bytes,
    ) -> Result<(Value, OwnedMutexGuard<()>), StatusCode> {
        let turn = ticket.turn().await.ok_or(StatusCode::CONFLICT)?;
        // off the async threads because it can be 32 MB; the turn goes along, so a dropped connection can't free it early
        let (message, turn) = spawn_blocking(move || (message(&body), turn))
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if ticket.is_overtaken() {
            return Err(StatusCode::CONFLICT);
        }
        self.still_paired(phone)?;
        Ok((message?, turn))
    }
}

/// Runs a host call to its end even if the connection drops. A panic in it is a failure.
async fn call<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> Result<T, StatusCode> {
    tokio::spawn(work).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// The whole body, unless it is over `limit` by its header or by its real size.
async fn read(body: Incoming, limit: usize, clock: &Clock) -> Result<Bytes, StatusCode> {
    if body.size_hint().lower() > limit as u64 {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    clock.enter(Phase::Body);
    let read = Limited::new(body, limit).collect().await;
    clock.enter(Phase::Working);
    match read {
        Ok(body) => Ok(body.to_bytes()),
        Err(e) if e.is::<LengthLimitError>() => Err(StatusCode::PAYLOAD_TOO_LARGE),
        Err(_) => Err(StatusCode::BAD_REQUEST),
    }
}

fn message(body: &[u8]) -> Result<Value, StatusCode> {
    let message = serde_json::from_slice(body).ok();
    message.filter(Value::is_object).ok_or(StatusCode::BAD_REQUEST)
}

fn right_version(message: &Value) -> Result<(), StatusCode> {
    (message["v"] == 1).then_some(()).ok_or(StatusCode::UPGRADE_REQUIRED)
}

fn text<'a>(message: &'a Value, field: &str) -> Result<&'a str, StatusCode> {
    message[field].as_str().ok_or(StatusCode::BAD_REQUEST)
}

/// Whether both apps accept this as a device's name.
pub(super) fn is_name(name: &str) -> bool {
    (1..=200).contains(&name.len()) && !name.chars().any(char::is_control)
}

fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn json_answer(value: &Value) -> Answer {
    let mut answer = Response::new(value.to_string().into());
    let json = HeaderValue::from_static("application/json");
    answer.headers_mut().insert(CONTENT_TYPE, json);
    answer
}

fn succeeded(yes: bool) -> Result<Answer, StatusCode> {
    yes.then(Answer::default).ok_or(StatusCode::INTERNAL_SERVER_ERROR)
}

fn refusal(status: StatusCode) -> Answer {
    let mut answer = match status {
        StatusCode::UPGRADE_REQUIRED => json_answer(&json!({"v": 1})),
        _ => Answer::default(),
    };
    *answer.status_mut() = status;
    if matches!(status, StatusCode::FORBIDDEN | StatusCode::PAYLOAD_TOO_LARGE) {
        answer
            .headers_mut()
            .insert(CONNECTION, HeaderValue::from_static("close"));
    }
    answer
}
