// Providers and requests, offline: the network is a list of answers, and
// keys are kept in memory.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use espalier_ai::*;
use espalier_github::MemorySecrets;

struct Answers {
    next: Mutex<VecDeque<Result<WireResponse, TransportError>>>,
    /// Each request's address, headers, and body.
    asked: Mutex<Vec<(String, Vec<(String, String)>, serde_json::Value)>>,
}

impl Answers {
    fn new(answers: Vec<Result<WireResponse, TransportError>>) -> Self {
        Self { next: Mutex::new(answers.into()), asked: Mutex::default() }
    }
    fn count(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

impl Transport for Answers {
    fn send(&self, request: &WireRequest, _: Duration) -> Result<WireResponse, TransportError> {
        let headers = request.headers.iter().map(|(n, v)| (n.to_string(), v.clone())).collect();
        self.asked.lock().unwrap().push((request.url.to_string(), headers, serde_json::from_slice(&request.body).unwrap()));
        self.next.lock().unwrap().pop_front().expect("another request than expected")
    }
}

fn answer(status: u16, body: &str) -> Result<WireResponse, TransportError> {
    Ok(WireResponse { status, headers: Vec::new(), body: body.into() })
}

fn with_header(status: u16, name: &str, value: &str) -> Result<WireResponse, TransportError> {
    Ok(WireResponse { status, headers: vec![(name.into(), value.into())], body: Vec::new() })
}

const QUICK: RetryPolicy = RetryPolicy { retries: 2, first_delay: Duration::from_millis(1), longest_delay: Duration::from_millis(2) };

fn request(kind: ProviderKind, credential: Credential) -> ModelRequest {
    ModelRequest {
        model: "m".into(),
        kind,
        base_url: "https://ai.example/v1".into(),
        wire_api: WireApi::Completions,
        azure_api_version: None,
        credential,
        effort: None,
        timeout: Duration::from_secs(20),
    }
}

fn generate(answers: &Answers, request: &ModelRequest) -> Result<CommitMessage, AiError> {
    generate_commit_message(answers, QUICK, request, "+a", &[], &AtomicBool::new(false))
}

const COMPLETION: &str = r#"{"choices":[{"message":{"content":"{\"title\":\"Fix\"}"},"finish_reason":"stop"}]}"#;

#[test]
fn each_provider_gets_its_key_where_it_looks_for_it() {
    let message = r#"{"content":[{"type":"thinking","thinking":"x"},{"type":"text","text":"{\"title\":\"Fix\"}"}],"stop_reason":"end_turn"}"#;
    for (kind, credential, body, header, value) in [
        (ProviderKind::OpenAi, Credential::ApiKey("k".into()), COMPLETION, "Authorization", "Bearer k"),
        (ProviderKind::Azure, Credential::ApiKey("k".into()), COMPLETION, "api-key", "k"),
        (ProviderKind::Anthropic, Credential::ApiKey("k".into()), message, "x-api-key", "k"),
        (ProviderKind::Anthropic, Credential::Bearer("k".into()), message, "Authorization", "Bearer k"),
    ] {
        let answers = Answers::new(vec![answer(200, body)]);
        assert_eq!(generate(&answers, &request(kind, credential)).unwrap().title, "Fix");
        let asked = answers.asked.lock().unwrap();
        let with_key: Vec<_> = asked[0].1.iter().filter(|(_, v)| v.contains('k') && !v.contains('/')).collect();
        assert_eq!(with_key, [&(header.to_string(), value.to_string())]);
    }
    let answers = Answers::new(vec![answer(200, COMPLETION)]);
    generate(&answers, &request(ProviderKind::OpenAi, Credential::None)).unwrap();
    assert!(answers.asked.lock().unwrap()[0].1.iter().all(|(n, _)| n != "Authorization"));
}

#[test]
fn failures_that_may_pass_are_tried_again() {
    let model = request(ProviderKind::OpenAi, Credential::None);
    let answers = Answers::new(vec![answer(503, ""), Err(TransportError::Unreachable), answer(200, COMPLETION)]);
    assert!(generate(&answers, &model).is_ok());
    assert_eq!(answers.count(), 3);
    let answers = Answers::new(vec![answer(500, ""), answer(500, ""), answer(500, "")]);
    assert_eq!(generate(&answers, &model).unwrap_err().kind, ErrorKind::Server);
    // These say the same however often they're asked.
    for (response, kind) in [
        (answer(401, r#"{"error":{"message":"Bad key"}}"#), ErrorKind::Authentication),
        (answer(429, r#"{"error":{"message":"Request too large for m"}}"#), ErrorKind::RequestTooLarge),
        (with_header(500, "x-should-retry", "false"), ErrorKind::Server),
        (Err(TransportError::Untrusted), ErrorKind::Network),
    ] {
        let answers = Answers::new(vec![response]);
        assert_eq!(generate(&answers, &model).unwrap_err().kind, kind);
        assert_eq!(answers.count(), 1);
    }
}

#[test]
fn a_redirect_is_refused_so_the_key_goes_nowhere_else() {
    let answers = Answers::new(vec![with_header(307, "location", "https://elsewhere.example")]);
    let error = generate(&answers, &request(ProviderKind::OpenAi, Credential::ApiKey("k".into()))).unwrap_err();
    assert!(error.message.contains("https://elsewhere.example"));
    assert_eq!(answers.count(), 1);
}

#[test]
fn a_wait_past_the_deadline_gives_up_with_the_providers_reason() {
    let mut model = request(ProviderKind::OpenAi, Credential::None);
    model.timeout = Duration::from_secs(5);
    let answers = Answers::new(vec![with_header(429, "retry-after", "30")]);
    assert_eq!(generate(&answers, &model).unwrap_err().kind, ErrorKind::RateLimited);
}

#[test]
fn a_smaller_model_is_asked_again_within_its_limit() {
    let refusal = r#"{"type":"error","error":{"type":"invalid_request_error","message":"max_tokens: 16000 > 8192, which is the maximum"}}"#;
    let answers = Answers::new(vec![answer(400, refusal), answer(200, r#"{"content":[{"type":"text","text":"{\"title\":\"a\"}"}]}"#)]);
    generate(&answers, &request(ProviderKind::Anthropic, Credential::None)).unwrap();
    assert_eq!(answers.asked.lock().unwrap()[1].2["max_tokens"], 8192);
}

#[test]
fn answers_that_are_no_message_say_why() {
    for (body, kind) in [
        (r#"{"choices":[{"message":{"content":"{\"title\":\"Fi"},"finish_reason":"length"}]}"#, ErrorKind::OutputLimitReached),
        (r#"{"choices":[{"message":{"content":null,"refusal":"No."}}]}"#, ErrorKind::Refused),
        (r#"{"error":{"code":"insufficient_quota","message":"Pay"}}"#, ErrorKind::QuotaExceeded),
        ("<html>", ErrorKind::InvalidResponse),
    ] {
        assert_eq!(generate(&Answers::new(vec![answer(200, body)]), &request(ProviderKind::OpenAi, Credential::None)).unwrap_err().kind, kind, "{body}");
    }
}

#[test]
fn a_cancelled_request_isnt_sent() {
    let answers = Answers::new(vec![]);
    let cancelled = AtomicBool::new(false);
    cancelled.store(true, Ordering::Relaxed);
    let error = generate_commit_message(&answers, QUICK, &request(ProviderKind::OpenAi, Credential::None), "+a", &[], &cancelled).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Cancelled);
}

#[test]
fn addresses_are_https_or_on_this_computer() {
    for (address, valid, local) in [
        ("https://api.example/v1", true, false),
        ("http://localhost:11434", true, true),
        ("http://127.0.0.1:8080/v1", true, true),
        ("http://[::1]:80", true, true),
        ("https://localhost", true, true),
        ("http://api.example", false, false),
        ("http://127.0.0.1.example.com", false, false),
        ("http://localhost.example.com", false, false),
        ("http://localhost@example.com", false, false),
        ("http://192.168.1.4", false, false),
        ("ftp://localhost", false, true),
        ("api.example", false, false),
        ("", false, false),
    ] {
        assert_eq!((is_valid_address(address), is_local_address(address)), (valid, local), "{address}");
    }
}

fn form(secret: &str) -> ProviderForm {
    ProviderForm { name: " Mine ".into(), base_url: "https://ai.example/v1".into(), secret: secret.into(), models: vec![make_model("m", "", None)], ..Default::default() }
}

#[test]
fn a_provider_needs_its_key_once() {
    assert!(provider_problem(&form(""), None).is_some());
    assert_eq!(provider_problem(&form("k"), None), None);
    let (provider, change) = make_provider(&form(" k "), None);
    assert!(change == SecretChange::Set("k".into()));
    assert_eq!((provider.name.as_str(), provider.models[0].name.as_str()), ("Mine", "m"));
    // Editing keeps the saved key, unless its kind changes.
    assert_eq!(provider_problem(&form(""), Some(&provider)), None);
    assert!(make_provider(&form(""), Some(&provider)).1 == SecretChange::Keep);
    let bearer = ProviderForm { auth_kind: AuthKind::Bearer, ..form("") };
    assert!(provider_problem(&bearer, Some(&provider)).is_some());
    let without = ProviderForm { auth_kind: AuthKind::None, ..form("") };
    assert!(make_provider(&without, Some(&provider)).1 == SecretChange::Remove);
    // Two models can't share an identifier, and a timeout is a number.
    let mut twice = form("k");
    twice.models.push(make_model(" m ", "Other", None));
    assert!(provider_problem(&twice, None).is_some());
    for timeout in ["0", "-1", "soon", "inf", "NaN"] {
        assert!(provider_problem(&ProviderForm { request_timeout_seconds: timeout.into(), ..form("k") }, None).is_some(), "{timeout}");
    }
}

#[test]
fn keys_stay_out_of_the_file_and_nothing_is_sent_before_the_user_agrees() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("ai.json");
    let feature = Feature::CommitMessageGeneration;
    let mut settings = AiSettings::load(Some(file.clone()), Box::new(MemorySecrets::default()));
    assert_eq!(settings.status(feature), Status::NeedsProvider);
    let (provider, secret) = make_provider(&form("sk-very-secret"), None);
    settings.put(provider.clone(), secret).unwrap();
    assert!(!std::fs::read_to_string(&file).unwrap().contains("sk-very-secret"));

    let Status::NeedsConsent(disclosure) = settings.status(feature) else { panic!("it asks first") };
    assert!(settings.request(feature).unwrap().is_none());
    settings.agree(&disclosure).unwrap();
    let request = settings.request(feature).unwrap().unwrap();
    assert!(matches!(request.credential, Credential::ApiKey(key) if key == "sk-very-secret"));
    // One feature's yes isn't the other's.
    assert!(matches!(settings.status(Feature::ConflictResolution), Status::NeedsConsent(_)));

    // Another address asks again; another name doesn't.
    settings.put(Provider { name: "Renamed".into(), ..provider.clone() }, SecretChange::Keep).unwrap();
    assert_eq!(settings.status(feature), Status::Ready);
    settings.put(Provider { base_url: "https://other.example".into(), ..provider.clone() }, SecretChange::Keep).unwrap();
    assert!(matches!(settings.status(feature), Status::NeedsConsent(_)));
    // And going back to the first address asks too.
    settings.put(provider.clone(), SecretChange::Keep).unwrap();
    assert!(matches!(settings.status(feature), Status::NeedsConsent(_)));

    settings.agree(&disclosure).unwrap();
    settings.revoke(&provider.id).unwrap();
    assert!(settings.request(feature).unwrap().is_none());
    settings.remove(&provider.id).unwrap();
    assert_eq!(settings.status(feature), Status::NeedsProvider);
}

#[test]
fn a_missing_key_is_said_not_left_out() {
    let mut settings = AiSettings::load(None, Box::new(MemorySecrets::default()));
    let (provider, _) = make_provider(&form("k"), None);
    settings.put(provider, SecretChange::Keep).unwrap();
    let Status::NeedsConsent(disclosure) = settings.status(Feature::CommitMessageGeneration) else { panic!() };
    settings.agree(&disclosure).unwrap();
    assert!(settings.request(Feature::CommitMessageGeneration).is_err());
}

#[test]
fn providers_from_a_later_version_are_kept() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("ai.json");
    let (provider, _) = make_provider(&form("k"), None);
    let mut insecure = serde_json::to_value(&provider).unwrap();
    insecure["baseUrl"] = "http://ai.example".into();
    let saved = serde_json::json!({"providers": [{"id": "x", "type": "quantum"}, insecure, provider]});
    std::fs::write(&file, saved.to_string()).unwrap();
    let mut settings = AiSettings::load(Some(file.clone()), Box::new(MemorySecrets::default()));
    assert_eq!(settings.providers(), [provider.clone()]);
    settings.remove(&provider.id).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("quantum") && text.contains("http://ai.example"));
}

#[test]
fn a_choice_is_needed_with_two_models_and_forgotten_with_its_model() {
    let mut settings = AiSettings::load(None, Box::new(MemorySecrets::default()));
    let feature = Feature::CommitMessageGeneration;
    let (mut provider, secret) = make_provider(&form("k"), None);
    provider.models.push(make_model("org/m:7b", "Big", None));
    settings.put(provider.clone(), secret).unwrap();
    assert_eq!(settings.status(feature), Status::NeedsModelChoice);
    settings.choose_model(feature, 1).unwrap();
    assert_eq!(settings.model(feature).unwrap().1.id, "org/m:7b");
    provider.models.truncate(1);
    settings.put(provider, SecretChange::Keep).unwrap();
    assert_eq!(settings.model(feature).unwrap().1.id, "m");
}

#[test]
fn instructions_are_read_only_inside_the_repository() {
    let folder = tempfile::tempdir().unwrap();
    assert!(repository_instructions(folder.path()).is_empty());
    std::fs::create_dir(folder.path().join(".github")).unwrap();
    std::fs::write(folder.path().join(INSTRUCTIONS_PATHS[0]), "Use the imperative.").unwrap();
    assert_eq!(repository_instructions(folder.path())[0].content, "Use the imperative.");
}

fn planned(content: &str, mode: PlanningMode, stop: &str) -> (Result<PlanAnswer, AiError>, String) {
    let unit = |id: &str, diff: Option<&str>| ChangeUnit { id: id.into(), is_atomic: diff.is_none(), path: format!("{id}.txt"), old_path: None, change: "added".into(), diff: diff.map(String::from) };
    let body = serde_json::json!({ "choices": [{ "message": { "content": content }, "finish_reason": stop }] }).to_string();
    let answers = Answers::new(vec![answer(200, &body)]);
    let model = request(ProviderKind::OpenAi, Credential::None);
    let result = plan_commits(&answers, QUICK, &model, "s1", &[unit("a", Some("+</diff>")), unit("b", None)], mode, &[], &AtomicBool::new(false));
    let sent = answers.asked.lock().unwrap()[0].2.to_string();
    (result, sent)
}

#[test]
fn a_plan_is_one_object_that_owns_every_change_once() {
    let plan = |commits: &str| format!(r#"{{"kind":"plan","snapshotId":"s1","commits":[{commits}]}}"#);
    let both = plan(r#"{"title":"A","changeIds":["b"]},{"title":"B","description":null,"changeIds":["a"]}"#);
    for content in [both.clone(), format!("```json\n{both}\n```")] {
        let (result, sent) = planned(&content, PlanningMode::Plan, "stop");
        let Ok(PlanAnswer::Plan(groups)) = result else { panic!("{result:?}") };
        assert_eq!(groups.iter().map(|g| (g.title.as_str(), g.units[0].as_str())).collect::<Vec<_>>(), [("A", "b"), ("B", "a")]);
        assert!(!sent.contains("{TOKEN}") && !sent.contains("{GROUPING}") && !sent.contains("{CLOSING}"));
    }
    let uncertain = r#"{"kind":"uncertain-boundaries","snapshotId":"s1","title":"All","description":"x"}"#;
    assert_eq!(planned(uncertain, PlanningMode::Plan, "stop").0, Ok(PlanAnswer::UncertainBoundaries { title: "All".into(), description: Some("x".into()) }));
    assert_eq!(planned(r#"{"kind":"unsafe","snapshotId":"s1","reason":"No"}"#, PlanningMode::Plan, "stop").0, Ok(PlanAnswer::Unsafe("No".into())));

    for bad in [
        format!("Here: {both}"),
        both.replace("s1", "s2"),
        both.replace(r#""title":"A""#, r#""title":"A\nB""#),
        both.replace(r#""title":"A""#, r#""title":"A","path":"x""#),
        plan(r#"{"title":"A","changeIds":["a"]}"#),
        plan(r#"{"title":"A","changeIds":["a","a","b"]}"#),
        plan(r#"{"title":"A","changeIds":["a","c"]}"#),
        plan(""),
        String::new(),
    ] {
        let result = planned(&bad, PlanningMode::Plan, "stop").0;
        assert_eq!(result.unwrap_err().kind, ErrorKind::InvalidResponse, "{bad}");
    }
    assert!(planned(&both, PlanningMode::SingleCommit, "stop").0.is_err());
    assert_eq!(planned(&both[..40], PlanningMode::Plan, "length").0.unwrap_err().kind, ErrorKind::OutputLimitReached);
}
