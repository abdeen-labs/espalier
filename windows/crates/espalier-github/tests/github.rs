//! GitHub, offline: canned answers, and a record of what was asked.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use espalier_github::*;

#[derive(Default)]
struct Mock {
    answers: Mutex<VecDeque<Result<Response, TransportError>>>,
    asked: Mutex<Vec<(String, Vec<(&'static str, String)>, String, bool)>>,
}

impl Mock {
    fn answering(answers: &[(u16, &str)]) -> Self {
        let mock = Self::default();
        for (status, body) in answers {
            mock.answers.lock().unwrap().push_back(Ok(Response { status: *status, body: body.as_bytes().to_vec(), ..Default::default() }));
        }
        mock
    }
}

impl Transport for Mock {
    fn send(&self, r: Request) -> Result<Response, TransportError> {
        self.asked.lock().unwrap().push((r.url, r.headers, String::from_utf8(r.body).unwrap(), r.follows_redirects));
        self.answers.lock().unwrap().pop_front().expect("an unexpected request")
    }
}

fn account(login: &str, endpoint: &str, token: &str) -> Account {
    Account {
        login: login.into(),
        endpoint: endpoint.into(),
        token: token.into(),
        emails: vec![],
        shows_email: false,
        avatar_url: String::new(),
        id: 1,
        name: String::new(),
        client_id: None,
        token_expires_at: None,
        plan: None,
    }
}

const CODE: &str = r#"{"device_code":"dev","user_code":"WDJB-MJHT","verification_uri":"https://github.com/login/device","expires_in":900,"interval":5}"#;

#[test]
fn an_enterprise_address_needs_https_and_a_client_id() {
    assert_eq!(Endpoint::enterprise("ghe.example.com", "id").unwrap().api, "https://ghe.example.com/api/v3");
    assert_eq!(Endpoint::enterprise(" https://acme.ghe.com/ ", "id").unwrap().api, "https://api.acme.ghe.com");
    assert_eq!(html_url("https://api.acme.ghe.com"), "https://acme.ghe.com");
    assert_eq!(Endpoint::enterprise("github.com", "").unwrap(), Endpoint::dot_com());
    assert!(Endpoint::enterprise("github.com.evil.example", "id").unwrap().api.contains("evil.example"));
    assert_eq!(Endpoint::enterprise("http://ghe.example.com", "id"), Err(SignInError::Address(AddressError::NotHttps)));
    assert_eq!(Endpoint::enterprise("  ", "id"), Err(SignInError::Address(AddressError::Invalid)));
    assert_eq!(Endpoint::enterprise("ghe.example.com", " "), Err(SignInError::MissingClientId));
}

#[test]
fn signs_in_once_the_code_is_authorized() {
    let mock = Mock::answering(&[
        (200, CODE),
        (200, r#"{"error":"authorization_pending"}"#),
        (200, r#"{"error":"slow_down","interval":30}"#),
        (200, r#"{"access_token":"tok","token_type":"bearer","scope":"repo"}"#),
        (200, r#"{"login":"octo","id":7,"name":null,"avatar_url":"a"}"#),
        (200, r#"[{"email":"b@x.com","primary":false},{"email":"a@x.com","primary":true}]"#),
    ]);
    let flow = DeviceFlow { endpoint: Endpoint::dot_com(), transport: &mock };
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
    let code = flow.request_code(now).ok().unwrap();
    assert_eq!(code.user_code, "WDJB-MJHT");
    let mut poller = Poller::new(&code);
    assert!(!poller.is_expired(now + Duration::from_secs(899)) && poller.is_expired(now + Duration::from_secs(900)));
    assert!(matches!(flow.poll(&code, now), Ok(Poll::Pending)));
    let Ok(Poll::SlowDown(interval)) = flow.poll(&code, now) else { panic!("slow down") };
    poller.slow_down(interval);
    assert_eq!(poller.wait(), Duration::from_secs(30));
    poller.slow_down(None);
    assert_eq!(poller.wait(), Duration::from_secs(35));
    let Ok(Poll::Token(token)) = flow.poll(&code, now) else { panic!("a token") };
    let account = flow.account(token).ok().unwrap();
    assert_eq!((account.login.as_str(), account.name.as_str(), account.token.as_str()), ("octo", "octo", "tok"));
    assert_eq!(account.emails, ["a@x.com", "b@x.com"]);

    let asked = mock.asked.lock().unwrap();
    // The device code goes to the server's own page and isn't redirected.
    assert_eq!(asked[1].0, "https://github.com/login/oauth/access_token");
    assert!(asked[..4].iter().all(|a| !a.3 && a.1.iter().all(|h| h.0 != "Authorization")));
    assert!(asked[0].2.contains("scope=repo%20user%20workflow"));
    assert!(asked[4].1.contains(&("Authorization", "Bearer tok".into())));
}

#[test]
fn a_refused_or_broken_sign_in_says_why() {
    let poll = |status, body: &str| {
        let mock = Mock::answering(&[(200, CODE), (status, body)]);
        let flow = DeviceFlow { endpoint: Endpoint::dot_com(), transport: &mock };
        let code = flow.request_code(SystemTime::now()).ok().unwrap();
        flow.poll(&code, SystemTime::now()).err()
    };
    assert_eq!(poll(200, r#"{"error":"access_denied"}"#), Some(SignInError::AccessDenied));
    assert_eq!(poll(400, r#"{"error":"expired_token"}"#), Some(SignInError::ExpiredToken));
    assert_eq!(poll(200, r#"{"error":7}"#), Some(SignInError::Failed));
    assert_eq!(poll(502, "<html>"), Some(SignInError::Failed));
    for body in ["<html>", "{}", r#"{"access_token":""}"#, r#"{"access_token":"a b"}"#, r#"{"access_token":"a","token_type":"mac"}"#, r#"{"access_token":"a","expires_in":-1}"#] {
        assert_eq!(poll(200, body), Some(SignInError::InvalidToken), "{body}");
    }
    let code = |body: &str| {
        let mock = Mock::answering(&[(200, body)]);
        DeviceFlow { endpoint: Endpoint::dot_com(), transport: &mock }.request_code(SystemTime::now()).err()
    };
    assert_eq!(code(r#"{"error":"device_flow_disabled"}"#), Some(SignInError::DeviceFlowDisabled));
    // A page that isn't on the web is never opened.
    assert_eq!(code(&CODE.replace("https://github.com/login/device", "file:///c:/windows")), Some(SignInError::InvalidResponse));
    assert_eq!(code(&CODE.replace("900", "0")), Some(SignInError::InvalidResponse));
}

#[test]
fn tokens_are_kept_out_of_the_accounts_file() {
    let dir = std::env::temp_dir().join(format!("espalier-accounts-{}", std::process::id()));
    let file = dir.join("accounts.json");
    let mut store = AccountsStore::load(Some(file.clone()), Box::new(MemorySecrets::default()));
    store.add(account("corp", "https://ghe.example.com/api/v3", "t-corp")).unwrap();
    store.add(account("octo", DOT_COM_API, "t-old")).unwrap();
    store.add(account("Octo", DOT_COM_API, "t-new")).unwrap();
    let logins: Vec<_> = store.accounts().iter().map(|a| (a.login.as_str(), a.token.as_str())).collect();
    assert_eq!(logins, [("Octo", "t-new"), ("corp", "t-corp")]);
    let written = std::fs::read_to_string(&file).unwrap();
    assert!(!written.contains("t-corp") && !written.contains("t-new"));

    // Without its token an account is kept, to sign in to again.
    let reloaded = AccountsStore::load(Some(file.clone()), Box::new(MemorySecrets::default()));
    assert_eq!((reloaded.accounts().len(), reloaded.unreadable().len()), (0, 2));
    // One unreadable entry doesn't lose the others.
    std::fs::write(&file, r#"[{"login":1},{"login":"octo","endpoint":"https://api.github.com","id":1}]"#).unwrap();
    assert_eq!(AccountsStore::load(Some(file), Box::new(MemorySecrets::default())).unreadable().len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

struct Stuck;
impl SecretStore for Stuck {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Ok(Some("t".into()))
    }
    fn set(&self, _: &str, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        Err("denied".into())
    }
}

#[test]
fn an_account_stays_until_its_token_is_deleted() {
    let mut store = AccountsStore::load(None, Box::new(Stuck));
    store.add(account("octo", DOT_COM_API, "t")).unwrap();
    assert!(store.remove(&account("octo", DOT_COM_API, "").key()).is_err());
    assert_eq!(store.accounts().len(), 1);
}

#[test]
fn only_the_rejected_token_signs_an_account_out() {
    let mut store = AccountsStore::load(None, Box::new(MemorySecrets::default()));
    store.add(account("octo", DOT_COM_API, "new")).unwrap();
    assert!(store.invalidate(DOT_COM_API, "old").is_none());
    assert!(store.invalidate("https://ghe.example.com/api/v3", "new").is_none());
    let gone = store.invalidate(DOT_COM_API, "new").unwrap();
    assert!(gone.token.is_empty() && store.accounts().is_empty());
}

#[test]
fn a_repository_uses_the_named_account_or_the_only_one() {
    let mut store = AccountsStore::load(None, Box::new(MemorySecrets::default()));
    store.add(account("one", DOT_COM_API, "1")).unwrap();
    assert_eq!(store.account_for(DOT_COM_API, None).unwrap().login, "one");
    assert!(store.account_for("https://ghe.example.com/api/v3", None).is_none());
    store.add(account("two", DOT_COM_API, "2")).unwrap();
    assert!(store.account_for(DOT_COM_API, None).is_none());
    assert_eq!(store.account_for(DOT_COM_API, Some("TWO")).unwrap().login, "two");
    assert!(store.account_for(DOT_COM_API, Some("three")).is_none());
}

#[cfg(windows)]
#[test]
fn credential_manager_keeps_replaces_and_deletes_a_secret() {
    let key = format!("test-{}", std::process::id());
    let store = CredentialManager;
    assert_eq!(store.get(&key).unwrap(), None);
    store.set(&key, "octo", "first").unwrap();
    store.set(&key, "octo", "sécond").unwrap();
    let read = store.get(&key);
    store.delete(&key).unwrap();
    assert_eq!(read.unwrap().as_deref(), Some("sécond"));
    assert_eq!(store.get(&key).unwrap(), None);
    store.delete(&key).unwrap();
}

fn pull(number: u64) -> String {
    let side = |owner: &str, name: &str| {
        format!(r#"{{"ref":"{name}","sha":"abc","repo":{{"name":"app","owner":{{"login":"{owner}"}},"html_url":"h","clone_url":"c"}}}}"#)
    };
    format!(
        r#"{{"number":{number},"title":"T","created_at":"2026-01-02T03:04:05Z","user":null,"body":null,"head":{},"base":{}}}"#,
        side("fork", "topic"),
        side("octo", "main")
    )
}

#[test]
fn loads_every_page_and_sends_the_token_only_to_its_server() {
    let mock = Mock::default();
    // The next page's link names another host; only its path is used.
    let link = r#"<https://evil.example/api/v3/repositories/1/pulls?page=2>; rel="next", <https://x/y>; rel="last""#;
    let page = |body: String, link: Option<&str>| Ok(Response { status: 200, link: link.map(Into::into), body: body.into_bytes(), ..Default::default() });
    mock.answers.lock().unwrap().extend([page(format!("[{}]", pull(3)), Some(link)), page(format!("[{},{}]", pull(9), pull(3)), None)]);
    let api = Api { endpoint: "https://ghe.example.com/api/v3", token: "t", transport: &mock };
    let pulls = api.open_pull_requests("octo", "app").unwrap();
    assert_eq!(pulls.iter().map(|p| p.number).collect::<Vec<_>>(), [9, 3]);
    assert_eq!(pulls[0].head_label(), "fork:topic");
    assert_eq!(mock.asked.lock().unwrap()[1].0, "https://ghe.example.com/api/v3/repositories/1/pulls?page=2");
}

#[test]
fn an_error_says_what_github_says() {
    let mock = Mock::answering(&[(422, r#"{"message":"Validation Failed","errors":[{"message":"no commits"},"other"]}"#), (500, "oops"), (200, "oops")]);
    let api = Api { endpoint: DOT_COM_API, token: "t", transport: &mock };
    let fail = || api.repository("o", "n").unwrap_err();
    assert_eq!(fail(), ApiError::Status { status: 422, message: "Validation Failed (no commits, other)".into() });
    assert!(matches!(fail(), ApiError::Status { status: 500, .. }));
    assert_eq!(fail(), ApiError::Unreadable);
}

#[test]
fn checks_join_statuses_runs_and_their_steps() {
    let run = |id: u64, name: &str, conclusion: &str| {
        format!(r#"{{"id":{id},"name":"{name}","status":"completed","conclusion":{conclusion},"started_at":"2026-01-01T00:00:00Z","completed_at":"2026-01-01T00:01:04Z","html_url":"u","app":{{"name":"GitHub Actions"}},"check_suite":{{"id":5}}}}"#)
    };
    let runs = format!(r#"{{"check_runs":[{},{},{}]}}"#, run(1, "test", "\"failure\""), run(2, "Build", "\"success\""), run(2, "Build", "\"success\""));
    let mock = Mock::answering(&[
        (200, r#"{"statuses":[{"id":9,"state":"pending","target_url":"","context":"deploy"}]}"#),
        (200, &runs),
        (200, r#"{"workflow_runs":[{"id":11,"name":"CI","event":"pull_request"}]}"#),
        (200, r#"{"jobs":[{"id":1,"html_url":"job","steps":[{"name":"Run","number":2,"status":"completed","conclusion":"failure"}]}]}"#),
    ]);
    let api = Api { endpoint: DOT_COM_API, token: "t", transport: &mock };
    let checks = api.checks("octo", "app", "refs/pull/1/head", true).unwrap().unwrap();
    assert_eq!(checks.tone, Tone::Failure);
    assert_eq!(checks.checks.len(), 3);
    let groups = group_checks(&checks.checks);
    assert_eq!(groups.iter().map(|g| g.name.as_deref()).collect::<Vec<_>>(), [Some("CI"), Some("Other")]);
    assert_eq!(groups[0].checks.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Build", "test"]);
    assert_eq!(groups[0].checks[1].steps.as_ref().unwrap()[0].name, "Run");
    assert_eq!(groups[0].checks[0].steps, None);
    assert_eq!(duration_text(Some("2026-01-01T00:00:00Z"), Some("2026-01-01T01:00:05Z")), "1h 0m 5s");
}

#[test]
fn a_commit_without_checks_has_none() {
    let mock = Mock::answering(&[(200, r#"{"statuses":[]}"#), (200, r#"{"check_runs":[]}"#)]);
    let api = Api { endpoint: DOT_COM_API, token: "t", transport: &mock };
    assert_eq!(api.checks("octo", "app", "x", true).unwrap(), None);
}

#[test]
fn a_co_author_gets_an_email_that_credits_them() {
    let mock = Mock::answering(&[
        (200, r#"{"id":7,"login":"Octo","name":"","email":null,"type":"User"}"#),
        (200, r#"{"id":8,"login":"acme","name":null,"email":null,"type":"Organization"}"#),
        (404, "{}"),
        (200, r#"[{"login":"zed","name":"Mona","email":null},{"login":"mona","name":null,"email":"m@x.com"}]"#),
    ]);
    let ghes = Api { endpoint: "https://ghe.example.com:8443/api/v3", token: "t", transport: &mock };
    let octo = ghes.user("octo").unwrap().unwrap();
    assert_eq!((octo.name, octo.email.as_str()), (None, "7+Octo@users.noreply.ghe.example.com"));
    assert_eq!(ghes.user("acme").unwrap(), None);
    assert_eq!(ghes.user("a/b").unwrap(), None);
    assert!(mock.asked.lock().unwrap()[2].0.ends_with("/users/a%2Fb"));
    let dot_com = Api { endpoint: "https://api.github.com", token: "t", transport: &mock };
    let people = dot_com.mentionable_users("o", "r").unwrap();
    assert_eq!(people[0].email, "zed@users.noreply.github.com");
    // The earliest match first, by login or name; GitHub's agent is offered.
    assert_eq!(matching_people(&people, "MO").iter().map(|p| p.login.as_str()).collect::<Vec<_>>(), ["mona", "zed"]);
    assert_eq!(matching_people(&people, "cop").len(), 1);
}

#[test]
fn creating_a_pull_request_says_why_it_was_refused() {
    let new = NewPullRequest { title: "Tides".into(), body: "B \"q\"".into(), head: "me:tides".into(), base: "main".into(), is_draft: true };
    let create = |status, body: &str| {
        let mock = Mock::answering(&[(status, body)]);
        let result = Api { endpoint: "https://api.github.com", token: "tok", transport: &mock }.create_pull_request("octo", "harbor", &new);
        let asked = mock.asked.lock().unwrap().remove(0);
        (result, asked)
    };
    let (_, (url, _, sent, _)) = create(500, "");
    assert_eq!(url, "https://api.github.com/repos/octo/harbor/pulls");
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent, serde_json::json!({"title": "Tides", "body": "B \"q\"", "head": "me:tides", "base": "main", "draft": true}));

    let refused = |status, body: &str| create(status, body).0.unwrap_err();
    let exists = r#"{"message":"Validation Failed","errors":[{"resource":"PullRequest","code":"custom","message":"A pull request already exists for me:tides."}]}"#;
    assert_eq!(refused(422, exists), "There's already an open pull request for me:tides.");
    assert_eq!(refused(422, r#"{"message":"Validation Failed","errors":[{"message":"No commits between main and me:tides"}]}"#), "main already has every commit on me:tides.");
    assert_eq!(refused(422, r#"{"message":"Draft pull requests are not supported in this repository."}"#), "octo/harbor doesn't allow draft pull requests.");
    assert_eq!(refused(422, r#"{"message":"Validation Failed","errors":[{"field":"head","code":"invalid"}]}"#), "me:tides isn't on GitHub.");
    assert_eq!(refused(422, r#"{"message":"Validation Failed","errors":["Something else"]}"#), "Something else");
    assert_eq!(refused(404, "{}"), "GitHub can't find octo/harbor, or your account can't open pull requests in it.");
    assert_eq!(refused(200, "nonsense"), "GitHub's answer couldn't be read. The pull request may have been created.");
}

#[test]
fn asks_about_the_branches_of_many_repositories_at_once() {
    let mock = Mock::answering(&[(
        200,
        r#"{"data":{"r0":{"defaultBranchRef":{"name":"main"},
            "b0":{"nodes":[{"number":7,"title":"Tides","updatedAt":"1970-01-01T00:01:00Z","reviewDecision":"CHANGES_REQUESTED","headRefName":"tides",
                "headRepository":{"name":"harbor","owner":{"login":"octo"}},"commits":{"nodes":[{"commit":{"statusCheckRollup":{"state":"ERROR"}}}]}},
                {"number":6,"title":"From a deleted fork","headRefName":"tides","headRepository":null,"commits":{"nodes":[{"commit":{"statusCheckRollup":null}}]}}]},
            "m0":{"nodes":[{"number":5,"headRefName":"tides","headRefOid":"abc","baseRefName":"main","mergedAt":"1970-01-01T00:02:00Z","headRepository":null},{"number":4,"headRefOid":""}]},
            "p0":{"state":"MERGED"}},"r1":null},"errors":[{"type":"NOT_FOUND","message":"No"}]}"#,
    )]);
    let api = Api { endpoint: "https://ghe.example.com/api/v3", token: "tok", transport: &mock };
    let queries = [
        BranchesQuery { owner: "octo".into(), name: "harbor".into(), heads: vec!["tides\"){x}".into()], numbers: vec![5] },
        BranchesQuery { owner: "octo".into(), name: "gone".into(), ..Default::default() },
    ];
    let answers = api.branch_pull_requests(&queries).unwrap();
    let answer = answers[0].as_ref().unwrap();
    assert!(answers[1].is_none());
    assert_eq!(answer.default_branch.as_deref(), Some("main"));
    let [first, second] = &answer.open[0][..] else { panic!() };
    assert_eq!((first.number, first.updated, first.review, first.checks), (7, 60, Some(Review::ChangesRequested), Some(CheckState::Failure)));
    assert_eq!((second.head.repository.as_ref(), second.review, second.checks), (None, None, None));
    assert_eq!(answer.merged[0].iter().map(|m| (m.number, m.commit.as_str(), m.merged)).collect::<Vec<_>>(), [(5, "abc", Some(120))]);
    assert_eq!(answer.states[&5], PullRequestState::Merged);
    let (url, _, body, _) = &mock.asked.lock().unwrap()[0];
    assert_eq!(url, "https://ghe.example.com/api/graphql");
    // Names go as variables, never into the query.
    let body: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["variables"]["h0_0"], "tides\"){x}");
    assert!(!body["query"].as_str().unwrap().contains("{x}"));
}

#[test]
fn a_rate_limit_says_how_long_to_wait() {
    let minute = Some(Duration::from_secs(60));
    let mock = Mock::answering(&[(200, r#"{"errors":[{"type":"RATE_LIMITED","message":"Slow down"}]}"#), (403, r#"{"message":"No"}"#)]);
    mock.answers.lock().unwrap().push_front(Ok(Response { status: 429, rate_limit_wait: minute, ..Default::default() }));
    let api = Api { endpoint: DOT_COM_API, token: "tok", transport: &mock };
    let query = [BranchesQuery { owner: "o".into(), name: "n".into(), ..Default::default() }];
    assert_eq!(api.branch_pull_requests(&query), Err(ApiError::RateLimited(minute)));
    assert_eq!(api.branch_pull_requests(&query), Err(ApiError::RateLimited(None)));
    assert!(matches!(api.branch_pull_requests(&query), Err(ApiError::Status { status: 403, .. })));
    let minutes = |failures, asked: Option<u64>| backoff(failures, asked.map(Duration::from_secs)).as_secs() / 60;
    assert_eq!([minutes(1, None), minutes(2, None), minutes(3, None), minutes(40, None)], [2, 4, 8, 60]);
    assert_eq!([minutes(1, Some(5)), minutes(1, Some(600)), minutes(1, Some(90_000))], [1, 10, 60]);
}

#[test]
fn creates_a_repository_for_the_account_or_an_organization() {
    let new = |organization: Option<&str>| NewRepository {
        name: "harbor".into(),
        description: "Tides \"now\"".into(),
        is_private: true,
        organization: organization.map(Into::into),
    };
    let create = |status, body: &str, organization| {
        let mock = Mock::answering(&[(status, body)]);
        let result = Api { endpoint: "https://api.github.com", token: "tok", transport: &mock }.create_repository(&new(organization));
        let asked = mock.asked.lock().unwrap().remove(0);
        (result, asked)
    };
    let made = r#"{"name":"harbor","owner":{"login":"octo"},"html_url":"https://github.com/octo/harbor","clone_url":"https://github.com/octo/harbor.git"}"#;
    let (result, (url, _, sent, _)) = create(201, made, None);
    assert_eq!(result.unwrap().clone_url, "https://github.com/octo/harbor.git");
    assert_eq!(url, "https://api.github.com/user/repos");
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent, serde_json::json!({"name": "harbor", "description": "Tides \"now\"", "private": true}));
    assert_eq!(create(201, made, Some("team")).1.0, "https://api.github.com/orgs/team/repos");

    let taken = r#"{"message":"Repository creation failed.","errors":[{"message":"name already exists on this account"}]}"#;
    assert_eq!(create(422, taken, None).0.unwrap_err(), "Repository creation failed. (name already exists on this account)");
    assert!(create(422, taken, Some("team")).0.unwrap_err().starts_with("Couldn't create the repository in team. "));
    // Something was made: saying it failed would invite another try.
    assert!(create(201, "nonsense", None).0.unwrap_err().contains("may have been created"));
}

#[test]
fn a_hidden_email_is_never_the_one_to_commit_with() {
    let user = r#"{"login":"octo","id":7,"name":"Octo"}"#;
    let preferred = |emails: &str| {
        let mock = Mock::answering(&[(200, user), (200, emails)]);
        preferred_email(&Api { endpoint: DOT_COM_API, token: "t", transport: &mock }.account(&[]).ok().unwrap())
    };
    let hidden = "7+octo@users.noreply.github.com";
    assert_eq!(preferred(r#"[{"email":"b@x.com"},{"email":"a@x.com","primary":true,"verified":true,"visibility":"public"}]"#), "a@x.com");
    assert_eq!(preferred(r#"[{"email":"a@x.com","primary":true,"verified":true,"visibility":"private"}]"#), hidden);
    assert_eq!(preferred(r#"[{"email":"a@x.com","primary":true,"visibility":"private"},{"email":"octo@users.noreply.github.com"}]"#), "octo@users.noreply.github.com");
    // The main one isn't verified, and another's visibility isn't known.
    assert_eq!(preferred(r#"[{"email":"a@x.com","primary":true,"verified":false},{"email":"b@x.com","verified":true}]"#), hidden);
    // Emails that can't be read, or an account saved before this was kept.
    assert_eq!(preferred("nonsense"), hidden);
    let mut saved = account("octo", DOT_COM_API, "t");
    saved.emails = vec!["a@x.com".into()];
    assert_eq!(preferred_email(&saved), "1+octo@users.noreply.github.com");
}

#[test]
fn an_accounts_emails_are_told_from_others() {
    let mut mine = account("Octo", "https://api.github.com", "tok");
    mine.emails = vec!["octo@example.com".into()];
    for email in ["OCTO@example.com", "1+octo@users.noreply.github.com", "octo@users.noreply.github.com"] {
        assert!(espalier_github::is_email_of(&mine, email), "{email}");
    }
    assert!(!espalier_github::is_email_of(&mine, "2+octo@users.noreply.github.com"));
    assert!(!espalier_github::is_email_of(&mine, ""));
}

/// Answers by the request's path, so the order of the calls doesn't matter.
#[derive(Default)]
struct Pages(Mutex<std::collections::HashMap<String, String>>);

impl Pages {
    fn set(&self, path: &str, body: impl Into<String>) {
        self.0.lock().unwrap().insert(path.into(), body.into());
    }
}

impl Transport for Pages {
    fn send(&self, r: Request) -> Result<Response, TransportError> {
        let path = r.url.trim_start_matches("https://api.github.com/repos/o/r/").split('?').next().unwrap().to_string();
        let body = self.0.lock().unwrap().get(&path).cloned();
        Ok(Response { status: if body.is_some() { 200 } else { 500 }, body: body.unwrap_or_default().into_bytes(), ..Default::default() })
    }
}

fn watched_pull(updated: &str, state: &str) -> String {
    format!(
        r#"{{"number":5,"title":"Tides","state":"{state}","created_at":"2026-01-01T00:00:00Z","updated_at":"{updated}","user":{{"login":"Octo"}},
        "head":{{"ref":"t","sha":"abcdef0123","repo":null}},"base":{{"ref":"main","sha":"b","repo":null}}}}"#
    )
}

fn run(id: u64, suite: u64, conclusion: &str) -> String {
    let (status, conclusion) = if conclusion.is_empty() { ("in_progress", "null".into()) } else { ("completed", format!("\"{conclusion}\"")) };
    format!(r#"{{"id":{id},"name":"c{id}","status":"{status}","conclusion":{conclusion},"check_suite":{{"id":{suite}}},"app":{{"name":"CI"}},"html_url":"","output":{{"title":null}}}}"#)
}

/// One look at pull request 5 by @octo, whose email is a@x.com.
fn look(watcher: &mut Watcher, pages: &Pages, author: Option<&str>) -> Vec<Notification> {
    let mut me = account("octo", DOT_COM_API, "t");
    me.emails = vec!["A@x.com".into()];
    let api = Api { endpoint: DOT_COM_API, token: "t", transport: pages };
    let pull = serde_json::from_str(&watched_pull("", "open")).unwrap();
    watcher.look(&api, ("o", "r"), &me, &[pull], &|_| author.map(String::from))
}

fn watched_pages() -> Pages {
    let pages = Pages::default();
    pages.set("pulls/5", watched_pull("2026-01-02T00:00:00Z", "open"));
    for list in ["pulls/5/reviews", "issues/5/comments", "pulls/5/comments"] {
        pages.set(list, "[]");
    }
    let commit = "commits/refs%2Fpull%2F5%2Fhead";
    pages.set(&format!("{commit}/status"), r#"{"state":"success","total_count":0,"statuses":[]}"#);
    pages.set(&format!("{commit}/check-runs"), r#"{"total_count":0,"check_runs":[]}"#);
    pages
}

#[test]
fn reviews_and_comments_by_others_notify_once() {
    let (pages, mut watcher) = (watched_pages(), Watcher::default());
    let review = |id: u64, login: &str, state: &str| {
        format!(r#"{{"id":{id},"user":{{"login":"{login}"}},"body":"Nice","html_url":"u","submitted_at":"2026-01-03T00:00:00Z","state":"{state}"}}"#)
    };
    let comment = |id: u64, login: &str, at: &str| format!(r#"{{"id":{id},"user":{{"login":"{login}"}},"body":"c{id}","html_url":"u","created_at":"{at}"}}"#);
    // What was there already says nothing.
    pages.set("pulls/5/reviews", format!("[{}]", review(1, "ann", "APPROVED")));
    assert_eq!(look(&mut watcher, &pages, None), []);

    // Changed, but the reviews can't be read: nothing is lost.
    pages.set("pulls/5", watched_pull("2026-01-03T00:00:00Z", "open"));
    let reviews = [review(1, "ann", "APPROVED"), review(2, "bo", "CHANGES_REQUESTED"), review(3, "octo", "COMMENTED"), review(4, "cy", "PENDING"), review(5, "cy", "DISMISSED")];
    pages.set("pulls/5/reviews", "nonsense");
    assert_eq!(look(&mut watcher, &pages, None), []);
    pages.set("pulls/5/reviews", format!("[{}]", reviews.join(",")));
    // The review's own line comment comes with it.
    pages.set("pulls/5/comments", format!("[{}]", comment(9, "bo", "2026-01-03T00:00:00Z")));
    let found = look(&mut watcher, &pages, None);
    assert_eq!(found.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["@bo requested changes on your pull request"]);
    assert_eq!(found[0].body, "Tides #5\nNice");
    assert_eq!(look(&mut watcher, &pages, None), []);

    // Several comments: the latest, and none that's only been edited.
    pages.set("pulls/5", watched_pull("2026-01-04T00:00:00Z", "open"));
    let comments = [comment(20, "ann", "2026-01-03T05:00:00Z"), comment(21, "bo", "2026-01-03T06:00:00Z"), comment(22, "OCTO", "2026-01-03T07:00:00Z"), comment(3, "ann", "2025-12-01T00:00:00Z")];
    pages.set("issues/5/comments", format!("[{}]", comments.join(",")));
    let found = look(&mut watcher, &pages, None);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].title.as_str(), found[0].event.as_ref().unwrap().body.as_str()), ("@bo commented on your pull request", "c21"));

    // One that closed says nothing more.
    pages.set("pulls/5", watched_pull("2026-01-05T00:00:00Z", "closed"));
    pages.set("issues/5/comments", format!("[{}]", comment(30, "ann", "2026-01-04T05:00:00Z")));
    assert_eq!(look(&mut watcher, &pages, None), []);
}

#[test]
fn failed_checks_notify_when_a_suite_of_the_users_commit_finishes() {
    let pages = watched_pages();
    let set = |runs: &[String]| pages.set("commits/refs%2Fpull%2F5%2Fhead/check-runs", format!(r#"{{"total_count":{},"check_runs":[{}]}}"#, runs.len(), runs.join(",")));
    let mine = Some("a@X.com");
    set(&[run(1, 1, "failure")]);
    let mut watcher = Watcher::default();
    assert_eq!(look(&mut watcher, &pages, mine), []);
    // A failure in a suite that's still running waits for the rest.
    set(&[run(1, 1, "failure"), run(2, 2, "failure"), run(3, 2, "")]);
    assert_eq!(look(&mut watcher, &pages, mine), []);
    set(&[run(1, 1, "failure"), run(2, 2, "failure"), run(3, 2, "success")]);
    let found = look(&mut watcher, &pages, mine);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].body, "Tides #5 (abcdef0)\n2 checks failed.");
    assert_eq!(look(&mut watcher, &pages, mine), []);

    // Someone else's commit, or one that isn't here.
    for author in [Some("b@x.com"), None] {
        let mut watcher = Watcher::default();
        set(&[run(1, 1, "success")]);
        look(&mut watcher, &pages, author);
        set(&[run(2, 2, "failure")]);
        assert_eq!(look(&mut watcher, &pages, author), []);
    }
}

fn rule(kind: &str, ruleset: u64, operator: &str, pattern: &str, negate: bool) -> RawRule {
    let parameters = serde_json::json!({ "operator": operator, "pattern": pattern, "negate": negate });
    serde_json::from_value(serde_json::json!({ "type": kind, "ruleset_id": ruleset, "parameters": parameters })).unwrap()
}

fn protection(rules: &[RawRule]) -> Protection {
    // Ruleset 1 is enforced, 2 can be bypassed, and others aren't known.
    Protection { is_protected: false, rules: Some(BranchRules::new(rules, &[(1, false), (2, true)].into(), false)) }
}

#[test]
fn text_rules_match_as_github_does() {
    let breaks = |operator: &str, pattern: &str, negate: bool, text: &str| {
        BranchRules::new(&[rule("commit_message_pattern", 1, operator, pattern, negate)], &[(1, false)].into(), false).message_failures(text).count() == 1
    };
    assert!(!breaks("starts_with", "a.b", false, "a.b c"));
    assert!(breaks("starts_with", "a.b", false, "axb"));
    assert!(breaks("starts_with", "fix", false, "one\nfix"));
    assert!(breaks("ends_with", "x", false, "x\n"));
    assert!(breaks("contains", "WIP", true, "still WIP"));
    assert!(!breaks("regex", r"^\d+$", false, "12"));
    // RE2's classes are ASCII, and have no set operators.
    assert!(breaks("regex", r"^\d+$", false, "١٢"));
    assert!(!breaks("regex", r"^[\w&&]+$", false, "a&b"));
    assert!(!breaks("regex", r"^[][:digit:]]+$", false, "1]2"));
    assert!(!breaks("regex", r"\Qa.b\E$", false, "a.b"));
    // One that can't be read, or isn't known, stops nothing.
    assert!(!breaks("regex", "(", false, "x"));
    assert!(!breaks("sounds_like", "x", false, "y"));
}

#[test]
fn enforced_rules_come_before_ones_to_bypass() {
    let plain = |kind: &str, ruleset| rule(kind, ruleset, "", "", false);
    let p = protection(&[plain("creation", 2), plain("pull_request", 1), plain("pull_request", 2)]);
    assert_eq!(p.warning("topic", false, false), Some(CommitWarning::Pushing { can_bypass: false }));
    let p = protection(&[plain("creation", 2), plain("update", 2), plain("required_signatures", 9)]);
    assert_eq!(p.warning("topic", false, false), Some(CommitWarning::Publishing { can_bypass: true }));
    assert_eq!(p.warning("topic", true, false), Some(CommitWarning::Pushing { can_bypass: true }));
    assert_eq!(p.refusal("topic", false, "m", None), None);
    let protected = Protection { is_protected: true, ..p };
    assert_eq!(protected.warning("main", true, true), Some(CommitWarning::Protected));
}

#[test]
fn a_commit_the_rules_forbid_is_refused() {
    let p = protection(&[
        rule("commit_message_pattern", 1, "starts_with", "HAR-", false),
        rule("commit_author_email_pattern", 1, "ends_with", "@harbor.example", false),
        rule("branch_name_pattern", 1, "contains", "/", false),
        rule("commit_message_pattern", 2, "contains", "!", false),
    ]);
    let refusal = |published, message, email| p.refusal("topic", published, message, Some(email));
    assert_eq!(refusal(true, "tide", "a@harbor.example").unwrap(), "This commit message fails 2 rules.");
    assert_eq!(refusal(true, "HAR-1", "a@x.com").unwrap(), "Your commit email, a@x.com, fails 1 rule.");
    assert!(refusal(false, "HAR-1", "a@harbor.example").unwrap().contains("publishing topic"));
    assert_eq!(refusal(true, "HAR-1", "a@harbor.example"), None);
}

#[test]
fn push_control_and_rulesets_are_read() {
    let mock = Mock::answering(&[
        (200, r#"{"allow_actor":true,"required_status_checks":[],"required_approving_review_count":1}"#),
        (404, "{}"),
        (200, r#"[{"type":"creation","ruleset_id":5},{"type":"creation","ruleset_id":5},{"type":"update","ruleset_id":6}]"#),
        (200, r#"{"id":5,"current_user_can_bypass":"always"}"#),
        (500, "{}"),
    ]);
    let api = Api { endpoint: DOT_COM_API, token: "t", transport: &mock };
    assert!(api.is_branch_protected("o", "r", "a/b"));
    assert!(!api.is_branch_protected("o", "r", "a/b"));
    let rules = api.branch_rules("o", "r", "a/b");
    let mut known = std::collections::HashMap::new();
    api.read_rulesets("o", "r", &rules, &mut known);
    assert_eq!(known, [(5, true)].into());
    assert!(mock.asked.lock().unwrap()[0].0.ends_with("repos/o/r/branches/a%2Fb/push_control"));
}

#[test]
fn open_issues_are_kept_and_closed_ones_dropped() {
    let issue = |number: i64, title: &str, state: &str, updated: &str| format!(r#"{{"number":{number},"title":"{title}","state":"{state}","updated_at":"{updated}"}}"#);
    let first = format!("[{},{}]", issue(3, "Tides drift", "open", "2026-12-01T00:00:00Z"), issue(12, "Add tides", "open", "2026-12-02T00:00:00Z"));
    let later = format!("[{},{}]", issue(3, "Tides drift", "closed", "2026-12-04T00:00:00Z"), issue(31, "Winds", "open", "2026-12-03T00:00:00Z"));
    let mock = Mock::answering(&[(200, &first), (200, &later)]);
    let api = Api { endpoint: DOT_COM_API, token: "t", transport: &mock };
    let mut open = OpenIssues::default();
    open.update(api.issues("o", "r", open.latest()).unwrap());
    let numbers = |list: Vec<&Issue>| list.iter().map(|i| i.number).collect::<Vec<_>>();
    assert_eq!(numbers(open.matching("tides")), [3, 12], "the earlier match comes first");
    open.update(api.issues("o", "r", open.latest()).unwrap());
    assert!(mock.asked.lock().unwrap()[1].0.contains("state=all&since=2026-12-02T00%3A00%3A00Z"));
    assert_eq!(numbers(open.matching("")), [31, 12]);
    assert_eq!(numbers(open.matching("3")), [31]);
}

fn repository_json(owner: &str, name: &str) -> String {
    format!(
        r#"{{"name":"{name}","owner":{{"login":"{owner}","avatar_url":""}},"html_url":"https://github.com/{owner}/{name}","clone_url":"https://github.com/{owner}/{name}.git","ssh_url":"git@github.com:{owner}/{name}.git","default_branch":"trunk","private":false,"fork":true,"archived":true}}"#
    )
}

fn listed(mock: &Mock) -> (Vec<String>, bool) {
    let mut names = Vec::new();
    let api = Api { endpoint: DOT_COM_API, token: "tok", transport: mock };
    let is_all = api.repositories(&mut |page| names.extend(page.into_iter().map(|r| r.name))).is_ok();
    (names, is_all)
}

#[test]
fn an_accounts_repositories_are_listed_whole_or_said_not_to_be() {
    // A deleted user's repository has no owner.
    let page = format!(r#"[{},{{"name":"ghost","owner":null}}]"#, repository_json("octo", "one"));
    assert_eq!(listed(&Mock::answering(&[(200, &page)])), (vec!["one".into()], true));

    let more = |name: &str, next: &str| Ok(Response { status: 200, body: format!("[{}]", repository_json("octo", name)).into_bytes(), link: Some(format!("<{next}>; rel=\"next\"")), ..Default::default() });
    let last = |name: &str| Ok(Response { status: 200, body: format!("[{}]", repository_json("octo", name)).into_bytes(), ..Default::default() });
    let mock = Mock::default();
    // The collaborator's list fails; the member's still comes.
    let failed = Ok(Response { status: 500, ..Default::default() });
    mock.answers.lock().unwrap().extend([more("one", "https://api.github.com/user/repos?page=2"), more("one", "https://api.github.com/user/repos?affiliation=owner&page=2"), last("two"), failed, last("three")]);
    assert_eq!(listed(&mock), (["one", "one", "two", "three"].map(String::from).to_vec(), false));
    let asked: Vec<String> = mock.asked.lock().unwrap().iter().map(|a| a.0.clone()).collect();
    assert_eq!(asked[2], "https://api.github.com/user/repos?affiliation=owner&page=2");
    assert_eq!(listed(&Mock::answering(&[(401, "{}")])), (vec![], false));
}

#[test]
fn what_to_clone_is_looked_up_with_whoever_can_see_it() {
    let accounts = [account("work", "https://ghe.example.com/api/v3", "ent"), account("octo", DOT_COM_API, "tok"), account("other", DOT_COM_API, "tok2")];
    let found = repository_json("octo", "new-name");
    let typed = "https://github.com/octo/old.git";
    let (missing, down) = ((404, "{}"), (500, "{}"));
    let url = Named { host: Some("github.com"), owner: "octo", name: "old", is_ssh: false };
    let ssh = Named { is_ssh: true, ..url };
    let name = Named { host: None, ..url };
    let elsewhere = Named { host: Some("gitlab.com"), ..url };
    let https = Ok("https://github.com/octo/new-name.git");
    let cases: Vec<(&str, Option<Named>, Vec<(u16, &str)>, Result<&str, bool>)> = vec![
        ("the second account sees it", Some(url), vec![missing, (200, &found)], https),
        ("nobody signed in does", Some(url), vec![missing, missing, (200, &found)], https),
        ("one couldn't be asked", Some(url), vec![down, missing, missing], Ok(typed)),
        ("nobody can see it", Some(url), vec![missing, missing, missing], Err(false)),
        ("SSH keys may have access", Some(ssh), vec![missing, missing, missing], Ok(typed)),
        ("SSH stays SSH", Some(ssh), vec![(200, &found)], Ok("git@github.com:octo/new-name.git")),
        ("another server", Some(elsewhere), vec![], Ok(typed)),
        ("a folder", None, vec![], Ok(typed)),
        ("a name on an Enterprise server", Some(name), vec![missing, missing, (200, &found)], https),
        ("a name nobody has", Some(name), vec![missing, missing, missing, missing], Err(false)),
        ("a name while GitHub is down", Some(name), vec![down, down, missing, down], Err(true)),
        ("a name, with only the signed-out limit reached", Some(name), vec![missing, missing, missing, down], Err(false)),
    ];
    for (what, named, answers, expected) in cases {
        let mock = Mock::answering(&answers);
        let result = resolve_clone(&mock, &accounts, None, typed, named).map(|i| i.url);
        match expected {
            Ok(url) => assert_eq!(result.as_deref(), Ok(url), "{what}"),
            Err(names_it) => assert_eq!(result.unwrap_err().contains("octo/old"), names_it, "{what}"),
        }
        assert!(mock.answers.lock().unwrap().is_empty(), "{what}");
    }
    // One picked from an account's list asks no other.
    let info = resolve_clone(&Mock::answering(&[missing]), &accounts, Some(&accounts[1]), typed, Some(url)).unwrap();
    assert_eq!((info.url.as_str(), info.default_branch), (typed, None));
    let wiki = "https://github.com/octo/old.wiki.git";
    assert_eq!(resolve_clone(&Mock::default(), &accounts, None, wiki, Some(url)).unwrap().url, wiki);
}

#[test]
fn repositories_are_grouped_with_the_accounts_own_first() {
    let all: Vec<Repository> = [("zeta", "b"), ("Acme", "Beta"), ("OCTO", "y"), ("Acme", "alpha")].map(|(o, n)| serde_json::from_str(&repository_json(o, n)).unwrap()).into();
    let names = |filter: &str| -> Vec<(String, Vec<String>)> {
        group_by_owner(&all, "octo", filter).into_iter().map(|g| (g.owner.login, g.repositories.into_iter().map(|r| r.name).collect())).collect()
    };
    let group = |owner: &str, names: &[&str]| (owner.to_string(), names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
    assert_eq!(names(""), [group("OCTO", &["y"]), group("Acme", &["alpha", "Beta"]), group("zeta", &["b"])]);
    assert_eq!(names("acme/B"), [group("Acme", &["Beta"])]);
}

#[test]
fn an_avatar_s_token_goes_only_to_its_own_server() {
    let server = "https://git.example.com/api/v3";
    let accounts = [account("amal", DOT_COM_API, "dotcom"), account("amal", server, "own")];
    let by = |url: Option<&str>, endpoint: &str| AvatarUser { name: "Amal".into(), email: "a@b.c".into(), url: url.map(Into::into), endpoint: Some(endpoint.into()) };
    let picture = || Ok(Response { status: 200, body: b"picture".to_vec(), ..Default::default() });
    let cases = [
        ("its avatars", by(None, server), Some("token own")),
        ("GitHub.com's need none", by(None, DOT_COM_API), None),
        ("an address that only looks like one", by(Some("https://evil.example/api/v3/enterprise/avatars/u/1"), DOT_COM_API), None),
        ("a server nobody signed in to", by(None, "https://other.example.com/api/v3"), None),
    ];
    for (name, user, expected) in cases {
        let mock = Mock::default();
        mock.answers.lock().unwrap().push_back(picture());
        assert_eq!(load_avatar(&mock, &accounts, &user, 36), Avatar::Picture(b"picture".to_vec()), "{name}");
        let asked = mock.asked.lock().unwrap();
        let token = asked[0].1.iter().find(|(key, _)| *key == "Authorization").map(|(_, value)| value.as_str());
        assert_eq!(token, expected, "{name}");
        // Nor is a request with one sent on elsewhere.
        assert_eq!(asked[0].3, expected.is_none(), "{name}");
    }
}

#[test]
fn an_avatar_that_failed_differs_from_none() {
    let user = AvatarUser { email: "a@b.c".into(), url: Some("https://avatars.example/1".into()), ..Default::default() };
    let status = |status: u16| Ok(Response { status, body: b"x".to_vec(), ..Default::default() });
    let cases = [
        ("the second address has it", vec![status(404), status(200)], Avatar::Picture(b"x".to_vec())),
        ("neither has", vec![status(404), status(500)], Avatar::Failed),
        ("no connection", vec![Err(TransportError::Unreachable), Err(TransportError::TimedOut)], Avatar::Failed),
    ];
    for (name, answers, expected) in cases {
        let mock = Mock::default();
        mock.answers.lock().unwrap().extend(answers);
        assert_eq!(load_avatar(&mock, &[], &user, 36), expected, "{name}");
    }
    assert_eq!(load_avatar(&Mock::default(), &[], &AvatarUser::default(), 36), Avatar::None);
}
