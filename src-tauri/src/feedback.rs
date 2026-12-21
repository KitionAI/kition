//! Sends in-app feedback to the Kition portal. A signed-in report whose
//! token was rejected is retried anonymously.
//!
//! A failure starts with what happened, so the dialog can say it in plain words:
//! `timeout: …` (no answer within 15 s), `network: …` (the service could not be
//! reached) or `status <code>: <the service's reason>`.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use url::Url;

use crate::request::Request;

const MIN_LENGTH: usize = 10;
const MAX_LENGTH: usize = 500;
const CONTACT_EMAIL_MAX_LENGTH: usize = 254;
const TIMEOUT: Duration = Duration::from_secs(15);
/// The latest time the renderer's `Date` holds (8.64e15 ms after 1970): a later `accepted_at` is
/// no time.
const LATEST_MILLIS: u64 = 8_640_000_000_000_000;

fn normalize_portal_url(value: &str) -> Result<String, String> {
    let url = Url::parse(value.trim()).map_err(|error| error.to_string())?;
    let loopback = matches!(
        url.host_str(),
        Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
    );
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        return Err("feedback service URL must use HTTPS".into());
    }
    Ok(url.to_string().trim_end_matches('/').to_owned())
}

/// `time` as Unix milliseconds, the feedback service's `timestamp` (0 before 1970: "missing").
fn unix_millis(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map(|since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// The report payload, or the validation error the form shows. Its members and their types are the
/// feedback service's (`submitRequest` of kition-console's `internal/issuereports`): strings,
/// `schema_version` a number and `timestamp` Unix milliseconds, which it reads as an int64 and
/// answers "invalid JSON body" to anything else.
pub fn build_payload(request: &Request, now: SystemTime) -> Result<(String, Value), String> {
    let description = request.trimmed("description");
    let length = description.chars().count();
    if !(MIN_LENGTH..=MAX_LENGTH).contains(&length) {
        return Err(format!(
            "feedback must be {MIN_LENGTH}-{MAX_LENGTH} characters"
        ));
    }
    let contact_email = request.trimmed("contact_email");
    if contact_email.chars().count() > CONTACT_EMAIL_MAX_LENGTH {
        return Err("contact email is too long".into());
    }
    Ok((
        request.trimmed("access_token"),
        json!({
            "schema_version": 1,
            "requestId": "",
            "taskId": "",
            "runtimeMode": "hosted",
            "errorCode": "",
            "errorMessage": "",
            "description": description,
            "contactEmail": contact_email,
            "timestamp": unix_millis(now),
            "via": "desktop",
        }),
    ))
}

async fn post(
    client: &reqwest::Client,
    base_url: &str,
    payload: &Value,
    token: &str,
) -> Result<(reqwest::StatusCode, Value), String> {
    let path = if token.is_empty() {
        "/api/issue-reports/anonymous"
    } else {
        "/api/issue-reports"
    };
    let mut builder = client
        .post(format!("{base_url}{path}"))
        .timeout(TIMEOUT)
        .json(payload);
    if !token.is_empty() {
        builder = builder.bearer_auth(token);
    }
    let response = builder.send().await.map_err(failed)?;
    let status = response.status();
    // The body may still time out or break off after the headers came: that is no answer, not an
    // invalid one.
    let bytes = response.bytes().await.map_err(failed)?;
    let body = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    Ok((status, body))
}

/// A send that got no whole answer: `timeout: …` when the service took too long, else `network: …`.
fn failed(error: reqwest::Error) -> String {
    if error.is_timeout() {
        format!("timeout: {error}")
    } else {
        format!("network: {error}")
    }
}

pub async fn submit(
    client: &reqwest::Client,
    portal_base_url: &str,
    request: &Request,
) -> Result<Value, String> {
    let base_url = normalize_portal_url(portal_base_url)?;
    let (token, payload) = build_payload(request, SystemTime::now())?;
    let mut result = post(client, &base_url, &payload, &token).await?;
    if !token.is_empty() && result.0 == reqwest::StatusCode::UNAUTHORIZED {
        result = post(client, &base_url, &payload, "").await?;
    }
    let (status, body) = result;
    read_answer(status, body)
}

/// A successful answer without a ticket. It starts with `invalid:`, as the renderer names it.
const INVALID_ANSWER: &str = "invalid: the feedback service answered without a ticket";

/// The ticket of the service's answer, or why there is none.
fn read_answer(status: reqwest::StatusCode, body: Value) -> Result<Value, String> {
    if !status.is_success() {
        let reason = body
            .get("error")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        return Err(format!("status {}: {reason}", status.as_u16()));
    }
    let data = match body.get("data") {
        Some(data) if data.is_object() => data.clone(),
        _ => body,
    };
    let ticket = data
        .get("ticketId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if ticket.is_empty() {
        return Err(INVALID_ANSWER.into());
    }
    Ok(json!({ "ticket_id": ticket, "accepted_at": accepted_time(data.get("accepted_at")) }))
}

/// The service's `accepted_at`, whole Unix milliseconds, as the ISO time the renderer takes; ''
/// when it is missing, not such a number, or out of the range of a time.
fn accepted_time(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_u64)
        .filter(|millis| (1..=LATEST_MILLIS).contains(millis))
        .and_then(|millis| i64::try_from(millis).ok())
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
        .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_reports() {
        let short = Request::new(Some(json!({ "description": "too short" })));
        assert_eq!(
            build_payload(&short, SystemTime::now()).err().as_deref(),
            Some("feedback must be 10-500 characters")
        );
        let ok = Request::new(Some(json!({
            "description": "  The export button does nothing.  ",
            "contact_email": "a@b.c",
            "access_token": " t ",
        })));
        let (token, payload) =
            build_payload(&ok, SystemTime::now()).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(token, "t");
        assert_eq!(
            payload["description"],
            json!("The export button does nothing.")
        );
        assert_eq!(payload["via"], json!("desktop"));
    }

    #[test]
    fn sends_the_members_and_types_the_feedback_service_reads() {
        let now = UNIX_EPOCH + Duration::from_millis(1_766_225_000_123);
        let request = Request::new(Some(json!({
            "description": "The export button does nothing.",
            "contact_email": "a@b.c",
        })));
        let (_, payload) = build_payload(&request, now).unwrap_or_else(|err| panic!("{err}"));
        // `timestamp` is Unix milliseconds as a JSON integer (the service's int64), not a string.
        assert_eq!(payload["timestamp"], json!(1_766_225_000_123_i64));
        assert!(payload["timestamp"].is_i64());
        // Every member of the service's `submitRequest`, each of its type, and no other.
        let Some(members) = payload.as_object() else {
            panic!("the payload is not an object");
        };
        let mut names: Vec<_> = members.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "contactEmail",
                "description",
                "errorCode",
                "errorMessage",
                "requestId",
                "runtimeMode",
                "schema_version",
                "taskId",
                "timestamp",
                "via",
            ]
        );
        for (name, value) in members {
            match name.as_str() {
                "schema_version" | "timestamp" => assert!(value.is_i64(), "{name} is {value}"),
                _ => assert!(value.is_string(), "{name} is {value}"),
            }
        }
        assert_eq!(payload["schema_version"], json!(1));
    }

    #[test]
    fn a_clock_before_1970_sends_no_timestamp() {
        assert_eq!(unix_millis(UNIX_EPOCH - Duration::from_secs(1)), 0);
    }

    #[test]
    fn reads_the_ticket_and_the_time_the_service_accepted_it() {
        let answer = read_answer(
            reqwest::StatusCode::OK,
            json!({ "data": { "ticketId": " T-1 ", "schema_version": 1, "accepted_at": 1_766_225_000_123_u64 } }),
        );
        assert_eq!(
            answer,
            Ok(json!({ "ticket_id": "T-1", "accepted_at": "2025-12-20T10:03:20.123Z" }))
        );
        assert_eq!(
            read_answer(
                reqwest::StatusCode::BAD_REQUEST,
                json!({ "error": "invalid JSON body" })
            ),
            Err("status 400: invalid JSON body".to_owned())
        );
        assert_eq!(
            read_answer(reqwest::StatusCode::BAD_GATEWAY, json!({})),
            Err("status 502: ".to_owned())
        );
        assert_eq!(
            read_answer(reqwest::StatusCode::OK, json!({ "data": {} })),
            Err(INVALID_ANSWER.to_owned())
        );
        assert!(INVALID_ANSWER.starts_with("invalid: "));
    }

    #[tokio::test]
    async fn an_answer_broken_off_after_its_headers_is_no_answer_not_an_invalid_one() {
        let listener =
            std::net::TcpListener::bind("127.0.0.1:0").unwrap_or_else(|err| panic!("{err}"));
        let address = listener.local_addr().unwrap_or_else(|err| panic!("{err}"));
        let service = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut stream, _) = listener.accept().unwrap_or_else(|err| panic!("{err}"));
            let mut request = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !request.ends_with(b"\r\n\r\n{}") {
                let read = stream
                    .read(&mut chunk)
                    .unwrap_or_else(|err| panic!("{err}"));
                assert!(read > 0, "the request ended early");
                request.extend_from_slice(&chunk[..read]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 100\r\n\r\n{\"data\":")
                .unwrap_or_else(|err| panic!("{err}"));
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap_or_else(|err| panic!("{err}"));
        let error = post(&client, &format!("http://{address}"), &json!({}), "")
            .await
            .err()
            .unwrap_or_default();
        service
            .join()
            .unwrap_or_else(|_| panic!("the service failed"));
        assert!(error.starts_with("network: "), "{error}");
    }

    #[test]
    fn reads_only_a_time_in_whole_milliseconds() {
        assert_eq!(
            accepted_time(Some(&json!(1_766_225_000_123_u64))),
            "2025-12-20T10:03:20.123Z"
        );
        assert_eq!(
            accepted_time(Some(&json!(4_102_444_800_000_u64))),
            "2100-01-01T00:00:00.000Z"
        );
        for value in [
            json!(u64::MAX),
            json!(LATEST_MILLIS + 1),
            json!(0),
            json!(-1),
            json!(1.5e12),
            json!(f64::MAX),
            json!("2025-12-20T10:03:20.123Z"),
            json!(null),
        ] {
            assert_eq!(accepted_time(Some(&value)), "", "{value}");
        }
        assert_eq!(accepted_time(None), "");
        assert_eq!(
            read_answer(
                reqwest::StatusCode::OK,
                json!({ "data": { "ticketId": "T-2", "accepted_at": u64::MAX } }),
            ),
            Ok(json!({ "ticket_id": "T-2", "accepted_at": "" }))
        );
    }

    #[test]
    fn requires_https_outside_loopback() {
        assert!(normalize_portal_url("http://example.com").is_err());
        assert_eq!(
            normalize_portal_url("http://127.0.0.1:9000/")
                .ok()
                .as_deref(),
            Some("http://127.0.0.1:9000")
        );
        assert_eq!(
            normalize_portal_url("https://kition.ai").ok().as_deref(),
            Some("https://kition.ai")
        );
    }
}
