//! The proxy Windows' settings name for a URL (ResolveGitProxy.swift):
//! an automatic script's answer, or the manual proxy and its exceptions.
//! Variables like `https_proxy` win over it, as git and curl read them.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use url::Url;

/// Windows' proxy settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct Settings {
    detects: bool,
    script: Option<String>,
    /// `host:port`, or `http=host:port;https=host:port;socks=host:port`.
    proxy: Option<String>,
    /// Hosts reached directly, separated by semicolons.
    bypass: Option<String>,
}

/// The variable git reads for `url`'s proxy, and the proxy, when the
/// environment names none and Windows' settings do.
pub fn variable_for(url: &str) -> Option<(String, String)> {
    let scheme = Url::parse(url).ok()?.scheme().to_string();
    Some((format!("{scheme}_proxy"), proxy_for(url)?))
}

/// The proxy for an `http` or `https` URL, as a URL.
pub fn proxy_for(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    if is_set_in_environment(url.scheme(), |name| std::env::var_os(name).is_some()) {
        return None;
    }
    resolve(&url, &system::settings()?, system::automatic)
}

/// Whether Windows' settings may name a proxy, without looking for one.
pub fn may_apply() -> bool {
    system::settings().is_some_and(|s| s != Settings::default())
}

fn is_set_in_environment(scheme: &str, is_set: impl Fn(&str) -> bool) -> bool {
    is_set("ALL_PROXY") || is_set("all_proxy") || is_set(&format!("{scheme}_proxy")) || (scheme == "https" && is_set("HTTPS_PROXY"))
}

/// An automatic setting's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Automatic {
    /// Nothing was found to ask, so the manual proxy applies.
    Unavailable,
    Direct,
    Proxies(String),
}

fn resolve(url: &Url, settings: &Settings, automatic: impl Fn(&str, &Settings) -> Automatic) -> Option<String> {
    let host = url.host_str().filter(|_| matches!(url.scheme(), "http" | "https"))?;
    if is_loopback(url) {
        return None;
    }
    if settings.detects || settings.script.is_some() {
        // A script needs no path, which can hold what's private.
        let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
        match automatic(&format!("{}://{host}{port}/", url.scheme()), settings) {
            Automatic::Unavailable => {}
            Automatic::Direct => return None,
            Automatic::Proxies(list) => return listed_proxy(&list, url.scheme()),
        }
    }
    let list = settings.proxy.as_deref()?;
    if settings.bypass.as_deref().is_some_and(|b| is_bypassed(url, b)) {
        return None;
    }
    listed_proxy(list, url.scheme())
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => name == "localhost" || name.ends_with(".localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// The first proxy of a list for `scheme`; a SOCKS proxy stands in for the
/// schemes without one.
fn listed_proxy(list: &str, scheme: &str) -> Option<String> {
    let mut socks = None;
    for entry in list.split(|c: char| c == ';' || c.is_whitespace()).filter(|e| !e.is_empty()) {
        match entry.split_once('=') {
            None => return proxy_url(entry, "http"),
            Some((name, server)) if name.eq_ignore_ascii_case(scheme) => return proxy_url(server, "http"),
            Some((name, server)) if name.eq_ignore_ascii_case("socks") => socks = socks.or_else(|| proxy_url(server, "socks4")),
            Some(_) => {}
        }
    }
    socks
}

fn proxy_url(server: &str, scheme: &str) -> Option<String> {
    let (scheme, address) = match server.split_once("://") {
        Some((named, address)) if named.eq_ignore_ascii_case("socks") => ("socks4".to_string(), address),
        Some((named, address)) => (named.to_ascii_lowercase(), address),
        None => (scheme.to_string(), server),
    };
    let address = address.trim_end_matches('/');
    let is_known = matches!(scheme.as_str(), "http" | "https" | "socks4" | "socks5");
    let url = format!("{scheme}://{address}");
    (is_known && !address.is_empty() && Url::parse(&url).is_ok_and(|u| u.has_host())).then_some(url)
}

/// Whether the exceptions name `url`: `*.example.com`, `10.*`, either with a
/// scheme or a port, and `<local>` for names without a dot.
fn is_bypassed(url: &Url, bypass: &str) -> bool {
    let Some(host) = url.host_str() else { return false };
    let host = host.to_ascii_lowercase();
    bypass.split(|c: char| c == ';' || c == ',' || c.is_whitespace()).filter(|p| !p.is_empty()).any(|pattern| {
        let pattern = pattern.to_ascii_lowercase();
        if pattern == "<local>" {
            return matches!(url.host(), Some(url::Host::Domain(name)) if !name.contains('.'));
        }
        let pattern = match pattern.split_once("://") {
            Some((scheme, rest)) if scheme == url.scheme() => rest,
            Some(_) => return false,
            None => pattern.as_str(),
        };
        let (name, port) = match pattern.rsplit_once(':') {
            Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && (!name.contains(':') || name.ends_with(']')) => (name, Some(port)),
            _ => (pattern, None),
        };
        port.is_none_or(|p| p.parse().ok() == url.port_or_known_default()) && matches_pattern(name.as_bytes(), host.as_bytes())
    })
}

/// Whether a pattern with `*` for any run of characters is the whole text.
fn matches_pattern(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if pattern.get(p) == Some(&b'*') {
            star = Some((p, t));
            p += 1;
        } else if pattern.get(p) == Some(&text[t]) {
            p += 1;
            t += 1;
        } else if let Some((at, from)) = star {
            star = Some((at, from + 1));
            (p, t) = (at + 1, from + 1);
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|b| *b == b'*')
}

/// Answers of automatic settings, which can take seconds to find.
type Answers = Mutex<Option<HashMap<(String, Settings), (Automatic, Instant)>>>;
static ANSWERS: Answers = Mutex::new(None);
const ANSWER_LASTS: Duration = Duration::from_secs(300);

fn remembered(url: &str, settings: &Settings, ask: impl FnOnce() -> Automatic) -> Automatic {
    let key = (url.to_string(), settings.clone());
    let known = |answers: &Option<HashMap<_, (Automatic, Instant)>>| answers.as_ref()?.get(&key).filter(|(_, at)| at.elapsed() < ANSWER_LASTS).map(|(a, _)| a.clone());
    if let Some(answer) = known(&ANSWERS.lock().unwrap_or_else(PoisonError::into_inner)) {
        return answer;
    }
    let answer = ask();
    ANSWERS.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default().insert(key, (answer.clone(), Instant::now()));
    answer
}

#[cfg(not(windows))]
mod system {
    use super::{Automatic, Settings};

    pub fn settings() -> Option<Settings> {
        None
    }

    pub fn automatic(_: &str, _: &Settings) -> Automatic {
        Automatic::Unavailable
    }
}

#[cfg(windows)]
mod system {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{GetLastError, GlobalFree};
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpGetIEProxyConfigForCurrentUser, WinHttpGetProxyForUrl, WinHttpOpen, ERROR_WINHTTP_LOGIN_FAILURE,
        WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_AUTOPROXY_AUTO_DETECT, WINHTTP_AUTOPROXY_CONFIG_URL,
        WINHTTP_AUTOPROXY_OPTIONS, WINHTTP_AUTO_DETECT_TYPE_DHCP, WINHTTP_AUTO_DETECT_TYPE_DNS_A, WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WINHTTP_PROXY_INFO,
    };

    use super::{remembered, Automatic, Settings};

    /// A string WinHTTP allocated, which this frees.
    fn taken(text: *mut u16) -> Option<String> {
        if text.is_null() {
            return None;
        }
        // SAFETY: WinHTTP's strings end in a zero and are the caller's to
        // free with GlobalFree.
        let owned = unsafe {
            let length = (0..).take_while(|i| *text.add(*i) != 0).count();
            let owned = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
            GlobalFree(text.cast());
            owned
        };
        Some(owned.trim().to_string()).filter(|s| !s.is_empty())
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn settings() -> Option<Settings> {
        // SAFETY: the structure is plain data WinHTTP fills in.
        let mut config: WINHTTP_CURRENT_USER_IE_PROXY_CONFIG = unsafe { std::mem::zeroed() };
        if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut config) } == 0 {
            return None;
        }
        Some(Settings {
            detects: config.fAutoDetect != 0,
            script: taken(config.lpszAutoConfigUrl),
            proxy: taken(config.lpszProxy),
            bypass: taken(config.lpszProxyBypass),
        })
    }

    /// A script's answer: the one the network offers, then the one named.
    pub fn automatic(url: &str, settings: &Settings) -> Automatic {
        remembered(url, settings, || {
            let detected = if settings.detects { ask(url, None) } else { Automatic::Unavailable };
            match (&settings.script, detected) {
                (Some(script), Automatic::Unavailable) => ask(url, Some(script)),
                (_, answer) => answer,
            }
        })
    }

    fn ask(url: &str, script: Option<&str>) -> Automatic {
        let (agent, url, script) = (wide("Espalier"), wide(url), script.map(wide));
        // SAFETY: the strings end in a zero and outlive the calls, the
        // structures are plain data, and the session is closed once.
        unsafe {
            let session = WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_NO_PROXY, null(), null(), 0);
            if session.is_null() {
                return Automatic::Unavailable;
            }
            let mut options: WINHTTP_AUTOPROXY_OPTIONS = std::mem::zeroed();
            match &script {
                Some(script) => {
                    options.dwFlags = WINHTTP_AUTOPROXY_CONFIG_URL;
                    options.lpszAutoConfigUrl = script.as_ptr();
                }
                None => {
                    options.dwFlags = WINHTTP_AUTOPROXY_AUTO_DETECT;
                    options.dwAutoDetectFlags = WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A;
                }
            }
            let mut info: WINHTTP_PROXY_INFO = std::mem::zeroed();
            info.lpszProxy = null_mut();
            let mut found = WinHttpGetProxyForUrl(session, url.as_ptr(), &mut options, &mut info) != 0;
            if !found && GetLastError() == ERROR_WINHTTP_LOGIN_FAILURE {
                options.fAutoLogonIfChallenged = 1;
                found = WinHttpGetProxyForUrl(session, url.as_ptr(), &mut options, &mut info) != 0;
            }
            if !found {
                log::info!("no automatic proxy settings: error {}", GetLastError());
            }
            WinHttpCloseHandle(session);
            if !found {
                return Automatic::Unavailable;
            }
            let proxies = taken(info.lpszProxy);
            taken(info.lpszProxyBypass);
            match proxies.filter(|_| info.dwAccessType == WINHTTP_ACCESS_TYPE_NAMED_PROXY) {
                Some(list) => Automatic::Proxies(list),
                None => Automatic::Direct,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(url: &str, settings: &Settings, answer: Automatic) -> Option<String> {
        resolve(&Url::parse(url).unwrap(), settings, |_, _| answer.clone())
    }

    #[test]
    fn manual_proxies_apply_by_scheme_and_skip_exceptions() {
        let by_scheme = "http=web:80;https=secure:8443;socks=tunnel:1080";
        let cases: &[(&str, &str, &str, Option<&str>)] = &[
            ("https://github.com/a/b", "proxy.corp:8080", "", Some("http://proxy.corp:8080")),
            ("https://github.com", by_scheme, "", Some("http://secure:8443")),
            ("http://github.com", by_scheme, "", Some("http://web:80")),
            ("https://github.com", "http=web:80;socks=tunnel:1080", "", Some("socks4://tunnel:1080")),
            ("https://github.com", "http=web:80", "", None),
            ("https://github.com", "https=socks5://tunnel:1080", "", Some("socks5://tunnel:1080")),
            ("https://github.com", "ftp://proxy:21", "", None),
            ("ssh://git@github.com/a", "proxy:8080", "", None),
            ("http://localhost:3000", "proxy:8080", "", None),
            ("http://127.0.0.1:3000", "proxy:8080", "", None),
            ("https://git.corp.example", "proxy:8080", "*.corp.example", None),
            ("https://corp.example", "proxy:8080", "*.corp.example", Some("http://proxy:8080")),
            ("https://10.1.2.3", "proxy:8080", "192.168.*;10.*", None),
            ("https://intranet", "proxy:8080", "<local>", None),
            ("https://git.example", "proxy:8080", "<local>", Some("http://proxy:8080")),
            ("https://git.example", "proxy:8080", "http://git.example", Some("http://proxy:8080")),
            ("https://git.example", "proxy:8080", "GIT.example:443", None),
            ("https://git.example:8443", "proxy:8080", "git.example:443", Some("http://proxy:8080")),
        ];
        for (url, proxy, bypass, expected) in cases {
            let settings = Settings { proxy: Some(proxy.to_string()), bypass: Some(bypass.to_string()), ..Default::default() };
            assert_eq!(resolved(url, &settings, Automatic::Unavailable).as_deref(), *expected, "{url} through {proxy} except {bypass}");
        }
    }

    #[test]
    fn an_automatic_answer_comes_before_the_manual_proxy() {
        let settings = Settings { detects: true, proxy: Some("manual:80".into()), ..Default::default() };
        let answer = |a| resolved("https://github.com", &settings, a);
        assert_eq!(answer(Automatic::Proxies("first:1;second:2".into())).as_deref(), Some("http://first:1"));
        assert_eq!(answer(Automatic::Direct), None);
        assert_eq!(answer(Automatic::Unavailable).as_deref(), Some("http://manual:80"));
    }

    #[test]
    fn a_script_never_sees_the_path_or_the_sign_in() {
        let settings = Settings { script: Some("http://wpad/proxy.pac".into()), ..Default::default() };
        let asked = std::cell::RefCell::new(String::new());
        resolve(&Url::parse("https://me:secret@git.example:8443/private/repo?token=1").unwrap(), &settings, |url, _| {
            asked.replace(url.into());
            Automatic::Direct
        });
        assert_eq!(*asked.borrow(), "https://git.example:8443/");
    }

    #[test]
    fn variables_the_user_set_win() {
        let set = |names: &'static [&str]| move |name: &str| names.contains(&name);
        assert!(is_set_in_environment("https", set(&["HTTPS_PROXY"])));
        assert!(is_set_in_environment("http", set(&["all_proxy"])));
        assert!(!is_set_in_environment("http", set(&["HTTP_PROXY"])));
        assert!(!is_set_in_environment("https", set(&["http_proxy"])));
    }
}
