//! What each kind of provider is asked and answers: OpenAI's two formats,
//! Azure's addresses for them, and Anthropic's (Providers/*.swift).

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::{json, Value};
use url::Url;

use crate::errors::{non_blank, reported_error, AiError, ErrorKind};
use crate::http::{send, Deadline, RetryPolicy, Transport, WireRequest};
use crate::providers::{is_valid_address, Effort, ProviderKind, WireApi};

/// A key. It has no `Debug`.
#[derive(Clone)]
pub enum Credential {
    ApiKey(String),
    Bearer(String),
    None,
}

/// A model and how to reach it.
#[derive(Clone)]
pub struct ModelRequest {
    pub model: String,
    pub kind: ProviderKind,
    pub base_url: String,
    pub wire_api: WireApi,
    pub azure_api_version: Option<String>,
    pub credential: Credential,
    pub effort: Option<Effort>,
    pub timeout: Duration,
}

pub struct Prompt {
    pub system: String,
    pub user: String,
    pub max_output_tokens: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub content: String,
    pub stop_reason: Option<String>,
}

impl Reply {
    pub fn reached_output_limit(&self) -> bool {
        matches!(self.stop_reason.as_deref(), Some("max_tokens" | "length" | "max_output_tokens" | "model_context_window_exceeded"))
    }
}

/// Asks the model and waits for its whole answer.
pub fn complete(transport: &dyn Transport, policy: RetryPolicy, request: &ModelRequest, prompt: &Prompt, cancelled: &AtomicBool) -> Result<Reply, AiError> {
    if !is_valid_address(&request.base_url) {
        return Err(ErrorKind::InvalidConfiguration.into());
    }
    let url = address(request)?;
    let deadline = Deadline::new(request.timeout);
    let ask = |body: Value| {
        let mut headers = vec![("Content-Type", "application/json".to_string()), ("Accept", "application/json".to_string())];
        match (&request.credential, request.kind) {
            (Credential::ApiKey(key), ProviderKind::Anthropic) => headers.push(("x-api-key", key.clone())),
            (Credential::ApiKey(key), ProviderKind::Azure) => headers.push(("api-key", key.clone())),
            (Credential::ApiKey(key) | Credential::Bearer(key), _) => headers.push(("Authorization", format!("Bearer {key}"))),
            (Credential::None, _) => {}
        }
        if request.kind == ProviderKind::Anthropic {
            headers.push(("anthropic-version", "2023-06-01".into()));
        }
        let body = serde_json::to_vec(&body).map_err(|_| AiError::from(ErrorKind::BadRequest))?;
        let answer = send(transport, policy, &WireRequest { url: url.clone(), headers, body }, &deadline, cancelled)?;
        serde_json::from_slice::<Value>(&answer).map_err(|_| AiError::from(ErrorKind::InvalidResponse))
    };
    match request.kind {
        ProviderKind::Anthropic => {
            let max_tokens = prompt.max_output_tokens;
            let answer = match ask(messages_body(request, prompt, max_tokens)) {
                // A model that answers with less says how much it can.
                Err(error) if error.kind == ErrorKind::BadRequest => match max_tokens_limit(&error.message).filter(|l| (1..max_tokens).contains(l)) {
                    Some(limit) => ask(messages_body(request, prompt, limit))?,
                    None => return Err(error),
                },
                answer => answer?,
            };
            parse_message(&answer)
        }
        _ if request.wire_api == WireApi::Responses => parse_response(&ask(responses_body(request, prompt))?),
        _ => {
            let mut reply = parse_completion(&ask(completions_body(request, prompt))?)?;
            if request.kind == ProviderKind::OpenAi {
                reply.content = without_thinking(&reply.content).to_string();
            }
            Ok(reply)
        }
    }
}

fn with_path(base: &Url, path: &str, suffix: &str) -> Url {
    let mut url = base.clone();
    url.set_path(&format!("{path}{suffix}"));
    url
}

/// The endpoint under the provider's base URL.
pub(crate) fn address(request: &ModelRequest) -> Result<Url, AiError> {
    let base = Url::parse(&request.base_url).map_err(|_| AiError::from(ErrorKind::InvalidConfiguration))?;
    let path = base.path().trim_end_matches('/').to_string();
    let responses = request.wire_api == WireApi::Responses;
    Ok(match request.kind {
        ProviderKind::Anthropic => with_path(&base, &path, if path.ends_with("/v1") { "/messages" } else { "/v1/messages" }),
        ProviderKind::OpenAi => with_path(&base, &path, if responses { "/responses" } else { "/chat/completions" }),
        ProviderKind::Azure => {
            let root = path.strip_suffix("/openai/v1").or_else(|| path.strip_suffix("/openai")).unwrap_or(&path);
            let Some(version) = request.azure_api_version.as_deref().map(str::trim).filter(|v| !v.is_empty()) else {
                return Ok(with_path(&base, root, if responses { "/openai/v1/responses" } else { "/openai/v1/chat/completions" }));
            };
            let mut url = with_path(&base, root, if responses { "/openai/responses" } else { "" });
            if !responses {
                url.path_segments_mut()
                    .map_err(|()| AiError::from(ErrorKind::InvalidConfiguration))?
                    .pop_if_empty()
                    .extend(["openai", "deployments", request.model.as_str(), "chat", "completions"]);
            }
            let kept: Vec<(String, String)> = url.query_pairs().filter(|(n, _)| n != "api-version").map(|(n, v)| (n.into(), v.into())).collect();
            url.query_pairs_mut().clear().extend_pairs(kept).append_pair("api-version", version);
            url
        }
    })
}

fn completions_body(request: &ModelRequest, prompt: &Prompt) -> Value {
    let mut body = json!({
        "model": request.model,
        "messages": [{"role": "system", "content": prompt.system}, {"role": "user", "content": prompt.user}],
    });
    if let Some(effort) = request.effort {
        body["reasoning_effort"] = effort.wire().into();
    }
    body
}

fn responses_body(request: &ModelRequest, prompt: &Prompt) -> Value {
    let mut body = json!({
        "model": request.model,
        "instructions": prompt.system,
        "input": [{"role": "user", "content": prompt.user}],
        "store": false,
    });
    if let Some(effort) = request.effort {
        body["reasoning"] = json!({"effort": effort.wire()});
    }
    body
}

fn messages_body(request: &ModelRequest, prompt: &Prompt, max_tokens: u32) -> Value {
    let mut body = json!({
        "model": request.model,
        "max_tokens": max_tokens,
        "system": prompt.system,
        "messages": [{"role": "user", "content": prompt.user}],
    });
    let Some(effort) = request.effort else { return body };
    match thinking_style(&request.model) {
        Thinking::Adaptive => {
            body["thinking"] = json!({"type": "adaptive", "display": "summarized"});
            body["output_config"] = json!({"effort": effort.wire()});
        }
        Thinking::AdaptiveWithoutDisplay => {
            body["thinking"] = json!({"type": "adaptive"});
            body["output_config"] = json!({"effort": if effort == Effort::XHigh { "max" } else { effort.wire() }});
        }
        Thinking::Budget => {
            let budget = match effort {
                Effort::Low => 2_048,
                Effort::Medium => 8_192,
                Effort::High => 16_384,
                Effort::XHigh => 32_768,
            };
            body["thinking"] = json!({"type": "enabled", "budget_tokens": budget.min(max_tokens / 2).max(1_024)});
        }
    }
    body
}

#[derive(Debug, PartialEq, Eq)]
enum Thinking {
    Adaptive,
    AdaptiveWithoutDisplay,
    /// A number of tokens, which older models take.
    Budget,
}

fn thinking_style(model: &str) -> Thinking {
    let id = model.to_lowercase();
    let has = |names: &[&str]| names.iter().any(|n| id.contains(n));
    let is_older = has(&[
        "claude-3", "claude-instant", "claude-2", "claude-haiku-4-5", "claude-sonnet-4-5", "claude-opus-4-5", "claude-opus-4-1", "claude-opus-4-0",
        "claude-sonnet-4-0", "claude-opus-4-2025", "claude-sonnet-4-2025", "claude-opus-4@", "claude-sonnet-4@",
    ]) || id.ends_with("claude-opus-4")
        || id.ends_with("claude-sonnet-4");
    if !id.contains("claude") || is_older {
        Thinking::Budget
    } else if has(&["claude-opus-4-6", "claude-sonnet-4-6"]) {
        Thinking::AdaptiveWithoutDisplay
    } else {
        Thinking::Adaptive
    }
}

/// The limit in "max_tokens: 16000 > 8192, which is the maximum…".
fn max_tokens_limit(message: &str) -> Option<u32> {
    let (_, rest) = message.split_once("max_tokens: ")?;
    let (asked, rest) = rest.split_once(" > ")?;
    asked.parse::<u64>().ok()?;
    rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

fn refused(message: Option<&str>) -> AiError {
    match message.filter(|m| !m.trim().is_empty()) {
        Some(message) => AiError::new(ErrorKind::Refused, message),
        None => ErrorKind::Refused.into(),
    }
}

/// The error in an answer that has one.
fn check_error(answer: &Value) -> Result<(), AiError> {
    match answer.get("error").filter(|e| !e.is_null()) {
        Some(error) => Err(reported_error(error)),
        None => Ok(()),
    }
}

fn text(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or_default()
}

fn items(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn stop(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_string)
}

fn parse_message(answer: &Value) -> Result<Reply, AiError> {
    if text(answer.get("type")) == "error" {
        return Err(reported_error(answer.get("error").unwrap_or(&Value::Null)));
    }
    let blocks = answer.get("content").and_then(Value::as_array).ok_or(ErrorKind::InvalidResponse)?;
    let stop_reason = stop(answer.get("stop_reason"));
    if stop_reason.as_deref() == Some("refusal") {
        return Err(refused(None));
    }
    let content = blocks.iter().filter(|b| text(b.get("type")) == "text").map(|b| text(b.get("text"))).collect();
    Ok(Reply { content, stop_reason })
}

fn parse_completion(answer: &Value) -> Result<Reply, AiError> {
    check_error(answer)?;
    let choice = items(answer.get("choices")).first().filter(|c| c.is_object()).ok_or(ErrorKind::InvalidResponse)?;
    let message = choice.get("message");
    let content = message.and_then(|m| m.get("content"));
    let content: String = match content.and_then(Value::as_str) {
        Some(content) => content.into(),
        None => items(content).iter().map(|p| text(p.get("text"))).collect(),
    };
    let refusal = message.and_then(|m| m.get("refusal"));
    if content.is_empty() && !text(refusal).is_empty() {
        return Err(refused(non_blank(refusal)));
    }
    Ok(Reply { content, stop_reason: stop(choice.get("finish_reason")) })
}

fn parse_response(answer: &Value) -> Result<Reply, AiError> {
    check_error(answer)?;
    if !answer.is_object() {
        return Err(ErrorKind::InvalidResponse.into());
    }
    let (mut content, mut refusal) = (String::new(), String::new());
    for part in items(answer.get("output")).iter().filter(|i| text(i.get("type")) == "message").flat_map(|i| items(i.get("content"))) {
        match text(part.get("type")) {
            "output_text" => content += text(part.get("text")),
            "refusal" => refusal += text(part.get("refusal")),
            _ => {}
        }
    }
    if content.is_empty() {
        content = text(answer.get("output_text")).into();
    }
    if content.is_empty() && !refusal.is_empty() {
        return Err(refused(Some(&refusal)));
    }
    let incomplete = answer.get("incomplete_details").and_then(|d| d.get("reason"));
    Ok(Reply { content, stop_reason: stop(incomplete).or_else(|| stop(answer.get("status"))) })
}

/// Local models put their thinking before the answer, in a tag.
fn without_thinking(content: &str) -> &str {
    let Some(rest) = content.trim_start().strip_prefix("<think>") else { return content };
    rest.split_once("</think>").map_or("", |(_, answer)| answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(kind: ProviderKind, base: &str, wire_api: WireApi, version: Option<&str>, model: &str) -> ModelRequest {
        ModelRequest {
            model: model.into(),
            kind,
            base_url: base.into(),
            wire_api,
            azure_api_version: version.map(Into::into),
            credential: Credential::None,
            effort: None,
            timeout: Duration::from_secs(1),
        }
    }

    #[test]
    fn endpoints_go_under_the_base_url() {
        use ProviderKind::*;
        use WireApi::*;
        for (kind, base, wire, version, expected) in [
            (OpenAi, "https://api.openai.com/v1/", Completions, None, "https://api.openai.com/v1/chat/completions"),
            (OpenAi, "http://localhost:11434/v1", Responses, None, "http://localhost:11434/v1/responses"),
            (Anthropic, "https://api.anthropic.com", Completions, None, "https://api.anthropic.com/v1/messages"),
            (Anthropic, "https://gateway.example/v1", Completions, None, "https://gateway.example/v1/messages"),
            (Azure, "https://r.openai.azure.com/openai/v1/", Completions, None, "https://r.openai.azure.com/openai/v1/chat/completions"),
            (Azure, "https://r.openai.azure.com/", Completions, Some("2024-10-21"), "https://r.openai.azure.com/openai/deployments/a%2Fb%20c/chat/completions?api-version=2024-10-21"),
            (Azure, "https://r.openai.azure.com/openai?api-version=old&x=1", Responses, Some("new"), "https://r.openai.azure.com/openai/responses?x=1&api-version=new"),
        ] {
            assert_eq!(address(&request(kind, base, wire, version, "a/b c")).unwrap().as_str(), expected);
        }
    }

    #[test]
    fn thinking_is_asked_for_as_the_model_takes_it() {
        let mut asked = request(ProviderKind::Anthropic, "https://x", WireApi::Completions, None, "claude-opus-4-6");
        asked.effort = Some(Effort::XHigh);
        let prompt = Prompt { system: String::new(), user: String::new(), max_output_tokens: 16_000 };
        assert_eq!(messages_body(&asked, &prompt, 16_000)["output_config"]["effort"], "max");
        asked.model = "claude-sonnet-4-5".into();
        assert_eq!(messages_body(&asked, &prompt, 16_000)["thinking"]["budget_tokens"], 8_000);
        asked.model = "claude-opus-5".into();
        assert_eq!(messages_body(&asked, &prompt, 16_000)["output_config"]["effort"], "xhigh");
    }

    #[test]
    fn a_local_models_thinking_is_left_out() {
        for (content, answer) in [("<think>hm</think>{}", "{}"), ("\n<think>cut off", ""), ("a <think> in text", "a <think> in text")] {
            assert_eq!(without_thinking(content), answer);
        }
    }
}
